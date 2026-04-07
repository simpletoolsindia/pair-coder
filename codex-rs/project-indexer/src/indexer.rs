//! PairCoder Project Indexer — main entry point.
//!
//! Walks a project, parses source files, extracts symbols, stores in SQLite,
//! and provides LLM-facing query tools.

use crate::language::Language;
use crate::parser::parse_file;
use crate::query::{execute_query, IndexQuery, QueryResponse};
use crate::store::{IndexStore, IndexStats};
use crate::symbols::{infer_file_purpose, Relationship, Symbol};
use anyhow::{Context, Result};
use itertools::Itertools;
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tracing::{info, warn, instrument};
use walkdir::WalkDir;

/// File extensions to index per language.
const SUPPORTED_EXTENSIONS: &[&str] = &[
    // Rust
    "rs",
    // JavaScript / TypeScript
    "js", "mjs", "cjs", "ts", "mts", "cts", "tsx", "jsx",
    // Python
    "py", "pyi",
    // Go
    "go",
];

/// Directories to skip during indexing.
const SKIP_DIRS: &[&str] = &[
    "target", ".target", ".git", ".svn", ".hg",
    "node_modules", ".venv", "venv", ".env", "env",
    "__pycache__", ".pytest_cache", ".mypy_cache",
    ".next", ".nuxt", ".output", ".cache",
    "dist", "build", "out", ".out",
    ".idea", ".vscode", ".vs",
    "coverage", ".nyc_output", ".parcel-cache",
    ".turbo", ".swc", ".rollup.cache",
    "vendor", ".vendor", ".cocoapods",
];

/// Files to skip during indexing.
const SKIP_FILES: &[&str] = &[
    "package-lock.json", "pnpm-lock.yaml", "yarn.lock",
    "Cargo.lock", "go.sum", "go.mod",
    ".DS_Store", "Thumbs.db",
];

/// The main project indexer.
pub struct ProjectIndexer {
    project_root: PathBuf,
    store: IndexStore,
    #[allow(dead_code)]
    cache_dir: PathBuf,
}

impl ProjectIndexer {
    /// Create a new indexer for the given project root.
    pub fn new(project_root: PathBuf) -> Result<Self> {
        let cache_dir = project_root.join(".pair-coder");
        fs::create_dir_all(&cache_dir).context("Failed to create .pair-coder directory")?;

        let store_path = cache_dir.join("project_index.db");
        let store = IndexStore::open(&store_path, project_root.to_string_lossy().as_ref())?;

        Ok(Self {
            project_root,
            store,
            cache_dir,
        })
    }

    /// Index the entire project.
    #[instrument(skip_all, fields(root = %self.project_root.display()))]
    pub fn index(&self) -> Result<IndexStats> {
        let start = Instant::now();
        info!("Starting project index");

        // Clear existing index
        self.store.clear()?;

        // Find all files to index
        let files = self.find_files()?;
        let total_files = files.len();
        info!("Found {} files to index", total_files);

        // Parse files in parallel
        let errors = Arc::new(AtomicUsize::new(0));

        let results: Vec<(PathBuf, Vec<Symbol>, Vec<Relationship>, u64)> = files
            .par_iter()
            .filter_map(|path| {
                let lang = Language::from_path(path);
                if !lang.is_supported() {
                    return None;
                }

                let content = match fs::read_to_string(path) {
                    Ok(c) => c,
                    Err(e) => {
                        errors.fetch_add(1, Ordering::Relaxed);
                        warn!("Failed to read {}: {}", path.display(), e);
                        return None;
                    }
                };

                let (symbols, relationships) = parse_file(path, &content);
                let size = fs::metadata(path).ok().map(|m| m.len()).unwrap_or(0);

                Some((path.clone(), symbols, relationships, size))
            })
            .collect();

        // Store results
        let mut total_symbols = 0;
        let mut total_relationships = 0;
        let mut file_count = 0;

        for (path, symbols, relationships, size) in results {
            let file_str = path.to_string_lossy().replace(
                self.project_root.to_string_lossy().as_ref(),
                "",
            ).trim_start_matches('/').to_string();

            if !symbols.is_empty() {
                self.store.insert_symbols(&symbols)?;
                total_symbols += symbols.len();
            }

            if !relationships.is_empty() {
                self.store.insert_relationships(&relationships)?;
                total_relationships += relationships.len();
            }

            // Store file metadata
            let name = path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();

            let lines = fs::read_to_string(&path).ok()
                .map(|c| c.lines().count() as u32);

            let purpose = infer_file_purpose(&file_str, fs::read_to_string(&path).ok().as_deref());

            let lang = Language::from_path(&path);

            self.store.insert_file(
                &file_str,
                false,
                &name,
                Some(lang.name()),
                lines,
                size,
                purpose.as_deref(),
                "", // hash
            )?;

            file_count += 1;
        }

        // Update metadata
        let indexed_at = chrono_lite_timestamp();
        self.store.set_metadata("indexed_at", &indexed_at)?;
        self.store.set_metadata("total_files", &file_count.to_string())?;

        let stats = self.store.stats()?;
        let elapsed = start.elapsed();

        info!(
            "Indexed {} files, {} symbols, {} relationships in {:?}",
            file_count, total_symbols, total_relationships, elapsed
        );

        Ok(stats)
    }

    /// Find all source files to index.
    fn find_files(&self) -> Result<Vec<PathBuf>> {
        let mut files = Vec::new();

        for entry in WalkDir::new(&self.project_root)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                !SKIP_DIRS.iter().any(|s| name == *s)
            })
            .filter_map(|e| e.ok())
        {
            let path = entry.path();

            if !path.is_file() {
                continue;
            }

            // Skip files
            let file_name = path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");

            if SKIP_FILES.iter().any(|s| file_name.ends_with(s)) {
                continue;
            }

            // Check extension
            let ext = path.extension()
                .and_then(|e| e.to_str())
                .unwrap_or("");

            if SUPPORTED_EXTENSIONS.contains(&ext) {
                files.push(path.to_path_buf());
            }
        }

        Ok(files)
    }

    /// Check if reindexing is needed (based on file changes).
    pub fn needs_reindex(&self) -> Result<bool> {
        if let Ok(Some(last_indexed)) = self.store.get_metadata("indexed_at") {
            // If indexed in last hour, skip unless forced
            // For now, always return true (simple strategy)
            info!("Last indexed at: {}", last_indexed);
        }
        Ok(true) // Always reindex for now
    }

    /// Execute a query against the index.
    pub fn query(&self, q: IndexQuery) -> Result<QueryResponse> {
        execute_query(&self.store, q)
    }

    /// Generate a compact context for the LLM (condensed project summary).
    pub fn generate_llm_context(&self, max_lines: usize) -> Result<String> {
        let stats = self.store.stats()?;
        let types = self.store.all_types()?;
        let funcs = self.store.all_functions()?;
        let tests = self.store.test_functions()?;

        let mut lines = Vec::new();

        lines.push(format!(
            "# Project: {}",
            self.project_root.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(".")
        ));
        lines.push(format!(
            "Stats: {} files, {} symbols ({} types, {} fns, {} tests), {} rels, {} lines",
            stats.files,
            stats.symbols,
            types.len(),
            funcs.len(),
            tests.len(),
            stats.relationships,
            stats.total_lines
        ));

        if !types.is_empty() {
            lines.push(String::new());
            lines.push("## Type Definitions".to_string());
            for t in types.iter().take(50) {
                let _sig = t.signature.as_deref().unwrap_or("");
                lines.push(format!(
                    "  {} [{}] — {} (line {})",
                    t.qualified_name, t.kind.name(), t.file, t.start_line
                ));
            }
            if types.len() > 50 {
                lines.push(format!("  ... and {} more", types.len() - 50));
            }
        }

        if !funcs.is_empty() {
            lines.push(String::new());
            lines.push("## Top Functions".to_string());
            for f in funcs.iter().take(80) {
                if f.is_test { continue; }
                let _sig = f.signature.as_deref().unwrap_or("");
                lines.push(format!(
                    "  {} — {}:{}",
                    f.qualified_name, f.file, f.start_line
                ));
            }
        }

        if !tests.is_empty() {
            lines.push(String::new());
            lines.push(format!("## Tests ({} total)", tests.len()));
            for t in tests.iter().take(20) {
                lines.push(format!("  {} — {}:{}", t.name, t.file, t.start_line));
            }
        }

        let total: Vec<_> = lines.iter().take(max_lines).collect();
        let mut output = total.into_iter().join("\n");
        if lines.len() > max_lines {
            output.push_str(&format!("\n... ({} more lines)", lines.len() - max_lines));
        }

        Ok(output)
    }

    /// Get the index store for direct access.
    pub fn store(&self) -> &IndexStore {
        &self.store
    }

    /// Get the project root.
    pub fn project_root(&self) -> &Path {
        &self.project_root
    }
}

/// Cheap timestamp without chrono dependency.
fn chrono_lite_timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}", now.as_secs())
}

// ─── Binary Entry Point ──────────────────────────────────────────────────────

#[cfg(feature = "bin")]
pub mod bin {
    use super::*;
    use clap::{Parser, Subcommand};
    use std::path::PathBuf;

    /// PairCoder Project Indexer CLI
    #[derive(Parser, Debug)]
    #[command(name = "pair-indexer")]
    #[command(about = "PairCoder project indexer — understand codebases for LLMs")]
    struct Cli {
        #[command(subcommand)]
        command: Commands,

        /// Project root (default: current directory)
        #[arg(short, long, default_value = ".")]
        root: PathBuf,
    }

    #[derive(Subcommand, Debug)]
    enum Commands {
        /// Index the project (parse all source files)
        Index {
            /// Skip confirmation prompt
            #[arg(short, long)]
            force: bool,
        },
        /// Query the index
        Query {
            /// Query type
            #[arg(value_enum, default_value = "project-map")]
            query: QueryType,

            /// Query argument (e.g., symbol name, file path)
            arg: Option<String>,
        },
        /// Show project statistics
        Stats {},
        /// Generate LLM context (condensed summary)
        Context {
            /// Max lines of output
            #[arg(short, long, default_value = "200")]
            max_lines: usize,
        },
    }

    #[derive(clap::ValueEnum, Debug, Clone)]
    enum QueryType {
        ProjectMap,
        FileSymbols,
        FindSymbol,
        Callers,
        Callees,
        FileTree,
        AllTests,
        FileImports,
        Search,
        TypeDefinitions,
        Stats,
    }

    pub fn run() -> Result<()> {
        let cli = Cli::parse();

        let root = if cli.root == PathBuf::from(".") {
            std::env::current_dir()?
        } else {
            cli.root
        };

        let indexer = ProjectIndexer::new(root)?;

        match cli.command {
            Commands::Index { force } => {
                println!("Indexing {}...", indexer.project_root().display());
                let stats = indexer.index()?;
                println!();
                println!("✓ Indexed successfully!");
                println!();
                println!("  Files:        {}", stats.files);
                println!("  Symbols:      {}", stats.symbols);
                println!("  Relationships: {}", stats.relationships);
                println!("  Lines:        {}", stats.total_lines);
                println!();
                println!("  By kind:");
                let mut kinds: Vec<_> = stats.by_kind.iter().collect();
                kinds.sort_by_key(|(k, _)| *k);
                for (kind, count) in kinds {
                    println!("    {}: {}", kind, count);
                }
            }
            Commands::Query { query, arg } => {
                let q = match query {
                    QueryType::ProjectMap => IndexQuery::ProjectMap { include_tests: Some(false) },
                    QueryType::FileSymbols => IndexQuery::FileSymbols { file: arg.unwrap_or_default() },
                    QueryType::FindSymbol => IndexQuery::FindSymbol { name: arg.unwrap_or_default() },
                    QueryType::Callers => IndexQuery::Callers { symbol: arg.unwrap_or_default() },
                    QueryType::Callees => IndexQuery::Callees { symbol_id: arg.unwrap_or_default() },
                    QueryType::FileTree => IndexQuery::FileTree { max_depth: Some(3) },
                    QueryType::AllTests => IndexQuery::AllTests {},
                    QueryType::FileImports => IndexQuery::FileImports { file: arg.unwrap_or_default() },
                    QueryType::Search => IndexQuery::Search { query: arg.unwrap_or_default(), max_results: Some(20) },
                    QueryType::TypeDefinitions => IndexQuery::TypeDefinitions {},
                    QueryType::Stats => IndexQuery::Stats {},
                };

                let response = indexer.query(q)?;
                println!("{}", response.summary);
                if response.truncated {
                    println!("\n(truncated)");
                }
            }
            Commands::Stats {} => {
                let stats = indexer.store().stats()?;
                println!("Project Statistics:");
                println!("  Files:         {}", stats.files);
                println!("  Symbols:        {}", stats.symbols);
                println!("  Relationships:  {}", stats.relationships);
                println!("  Lines:          {}", stats.total_lines);
            }
            Commands::Context { max_lines } => {
                let context = indexer.generate_llm_context(max_lines)?;
                println!("{}", context);
            }
        }

        Ok(())
    }
}
