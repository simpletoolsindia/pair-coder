//! LLM query tools for the project index.
//!
//! These are the tools the LLM uses to understand a codebase.

use crate::store::IndexStore;
use crate::symbols::{Symbol, SymbolKind};
use anyhow::Result;
use itertools::Itertools;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Query types the LLM can make against the project index.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum IndexQuery {
    /// Get the full project map (types + functions, condensed)
    ProjectMap {
        /// Include test functions (default: false)
        include_tests: Option<bool>,
    },
    /// Get all symbols in a specific file
    FileSymbols {
        /// Relative path from project root
        file: String,
    },
    /// Search for symbols by name
    FindSymbol {
        /// Symbol name to search for
        name: String,
    },
    /// Get all functions that call a specific symbol
    Callers {
        /// Symbol name or qualified name
        symbol: String,
    },
    /// Get all functions called by a specific symbol
    Callees {
        /// Symbol ID (e.g., "src/main.rs::main")
        symbol_id: String,
    },
    /// Get file structure
    FileTree {
        /// Max depth (default: 3)
        max_depth: Option<usize>,
    },
    /// Get all test functions
    AllTests {},
    /// Get imports for a file
    FileImports {
        /// Relative path from project root
        file: String,
    },
    /// Natural language search across the codebase
    Search {
        /// Search query
        query: String,
        /// Max results (default: 20)
        max_results: Option<usize>,
    },
    /// Get type definitions
    TypeDefinitions {},
    /// Get project statistics
    Stats {},
    /// Ask a question about the project
    AskAbout {
        /// Question in natural language
        question: String,
    },
}

/// Response from an index query.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryResponse {
    /// Human-readable summary of the results
    pub summary: String,
    /// Raw data
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    /// Files referenced
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files_referenced: Vec<String>,
    /// Whether results were truncated
    pub truncated: bool,
}

impl QueryResponse {
    pub fn empty(msg: &str) -> Self {
        Self {
            summary: msg.to_string(),
            data: None,
            files_referenced: Vec::new(),
            truncated: false,
        }
    }
    pub fn ok(summary: String, data: serde_json::Value) -> Self {
        Self {
            summary,
            data: Some(data),
            files_referenced: Vec::new(),
            truncated: false,
        }
    }
    pub fn with_files(mut self, files: Vec<String>) -> Self {
        self.files_referenced = files;
        self
    }
}

/// Execute an index query against the store.
pub fn execute_query(store: &IndexStore, query: IndexQuery) -> Result<QueryResponse> {
    match query {
        IndexQuery::ProjectMap { include_tests } => project_map(store, include_tests.unwrap_or(false)),
        IndexQuery::FileSymbols { file } => file_symbols(store, &file),
        IndexQuery::FindSymbol { name } => find_symbol(store, &name),
        IndexQuery::Callers { symbol } => callers(store, &symbol),
        IndexQuery::Callees { symbol_id } => callees(store, &symbol_id),
        IndexQuery::FileTree { max_depth } => file_tree(store, max_depth.unwrap_or(3)),
        IndexQuery::AllTests {} => all_tests(store),
        IndexQuery::FileImports { file } => file_imports(store, &file),
        IndexQuery::Search { query, max_results } => search(store, &query, max_results.unwrap_or(20)),
        IndexQuery::TypeDefinitions {} => type_definitions(store),
        IndexQuery::Stats {} => stats(store),
        IndexQuery::AskAbout { question } => ask_about(store, &question),
    }
}

// ─── Query Implementations ──────────────────────────────────────────────────

fn project_map(store: &IndexStore, include_tests: bool) -> Result<QueryResponse> {
    let types = store.all_types()?;
    let mut funcs = store.all_functions()?;

    if !include_tests {
        funcs.retain(|f| !f.is_test);
    }

    // Group by file
    let mut by_file: HashMap<String, Vec<&Symbol>> = HashMap::new();
    for sym in types.iter().chain(funcs.iter()) {
        by_file.entry(sym.file.clone()).or_default().push(sym);
    }

    let mut summary_lines = Vec::new();
    let mut all_files = Vec::new();

    for (file, syms) in by_file.iter().sorted_by_key(|(f, _)| *f) {
        all_files.push(file.clone());
        let sym_summaries: Vec<String> = syms
            .iter()
            .map(|s| {
                if s.kind == SymbolKind::Struct || s.kind == SymbolKind::Class {
                    let methods: Vec<&str> = funcs
                        .iter()
                        .filter(|f| f.parent_id.as_ref() == Some(&s.id))
                        .map(|f| f.name.as_str())
                        .collect();
                    if methods.is_empty() {
                        format!("{} [{}]", s.qualified_name, s.kind.name())
                    } else {
                        format!("{} [{}] methods: {}", s.qualified_name, s.kind.name(), methods.join(", "))
                    }
                } else {
                    s.to_summary()
                }
            })
            .collect();
        summary_lines.push(format!("{}:\n  {}", file, sym_summaries.join("\n  ")));
    }

    let data = serde_json::json!({
        "files": by_file.keys().sorted().collect::<Vec<_>>(),
        "types_count": types.len(),
        "functions_count": funcs.len(),
    });

    Ok(QueryResponse::ok(
        format!(
            "Project map: {} types, {} functions across {} files\n\n{}",
            types.len(),
            funcs.len(),
            by_file.len(),
            summary_lines.join("\n\n")
        ),
        data,
    ).with_files(all_files))
}

fn file_symbols(store: &IndexStore, file: &str) -> Result<QueryResponse> {
    let symbols = store.symbols_by_file(file)?;
    if symbols.is_empty() {
        return Ok(QueryResponse::empty(&format!("No symbols found in {}", file)));
    }

    let summary = symbols
        .iter()
        .map(|s| format!("  {} (line {}): {}", s.kind.name(), s.start_line, s.to_summary()))
        .join("\n");

    let data = serde_json::to_value(&symbols)?;
    Ok(QueryResponse::ok(
        format!("{}: {} symbols\n{}\n", file, symbols.len(), summary),
        data,
    ).with_files(vec![file.to_string()]))
}

fn find_symbol(store: &IndexStore, name: &str) -> Result<QueryResponse> {
    let symbols = store.symbols_by_name(name)?;
    if symbols.is_empty() {
        return Ok(QueryResponse::empty(&format!("No symbol found matching '{}'", name)));
    }

    let summary = symbols
        .iter()
        .map(|s| format!("  {} in {}:{}", s.qualified_name, s.file, s.start_line))
        .join("\n");

    let data = serde_json::to_value(&symbols)?;
    Ok(QueryResponse::ok(
        format!("Found {} symbols matching '{}':\n{}\n", symbols.len(), name, summary),
        data,
    ).with_files(symbols.iter().map(|s| s.file.clone()).collect()))
}

fn callers(store: &IndexStore, symbol: &str) -> Result<QueryResponse> {
    let matching = store.symbols_by_name(symbol)?;
    if matching.is_empty() {
        return Ok(QueryResponse::empty(&format!("No symbol found matching '{}'", symbol)));
    }

    let mut all_callers: Vec<(String, u32)> = Vec::new();
    for sym in &matching {
        let calls = store.calls_from(&sym.id)?;
        for rel in calls {
            if rel.to_name.contains(symbol) {
                all_callers.push((rel.from_file.clone(), rel.line));
            }
        }
    }

    all_callers.sort();
    all_callers.dedup();

    if all_callers.is_empty() {
        return Ok(QueryResponse::empty(&format!("No callers found for '{}'", symbol)));
    }

    let summary = all_callers
        .iter()
        .map(|(f, l)| format!("  {}:{}", f, l))
        .join("\n");

    let files: Vec<String> = all_callers.iter().map(|(f, _)| f.clone()).collect();
    Ok(QueryResponse::ok(
        format!("Callers of '{}':\n{}\n", symbol, summary),
        serde_json::json!({ "callers": all_callers }),
    ).with_files(files))
}

fn callees(store: &IndexStore, symbol_id: &str) -> Result<QueryResponse> {
    let calls = store.calls_from(symbol_id)?;
    if calls.is_empty() {
        return Ok(QueryResponse::empty(&format!("No callees found for '{}'", symbol_id)));
    }

    let summary = calls
        .iter()
        .map(|r| format!("  {} ({}:{})", r.to_name, r.from_file, r.line))
        .join("\n");

    let files: Vec<String> = calls.iter().map(|r| r.from_file.clone()).collect();
    Ok(QueryResponse::ok(
        format!("Functions called by '{}':\n{}\n", symbol_id, summary),
        serde_json::to_value(&calls)?,
    ).with_files(files))
}

fn file_tree(store: &IndexStore, _max_depth: usize) -> Result<QueryResponse> {
    let stats = store.stats()?;
    let types = store.all_types()?;

    // Group types by top-level directory
    let mut tree: HashMap<String, Vec<String>> = HashMap::new();
    for t in &types {
        let parts: Vec<&str> = t.file.split('/').collect();
        let top = parts.first().copied().unwrap_or(&t.file.as_str());
        tree.entry(top.to_string())
            .or_default()
            .push(format!("{}:{} (line {})", t.kind.name(), t.qualified_name, t.start_line));
    }

    let mut summary_lines: Vec<String> = Vec::new();
    let mut entries: Vec<_> = tree.iter().collect();
    entries.sort_by_key(|(k, _)| *k);
    for (dir, items) in entries {
        summary_lines.push(format!(
            "{}/\n  {}",
            dir,
            items.iter().take(10).cloned().collect::<Vec<_>>().join("\n  ")
        ));
    }

    let data = serde_json::json!({ "stats": stats });
    Ok(QueryResponse::ok(
        format!(
            "Project structure ({} files, {} types):\n\n{}\n",
            stats.files, stats.symbols, summary_lines.join("\n\n")
        ),
        data,
    ))
}

fn all_tests(store: &IndexStore) -> Result<QueryResponse> {
    let tests = store.test_functions()?;
    if tests.is_empty() {
        return Ok(QueryResponse::empty("No test functions found"));
    }

    let mut by_file: HashMap<String, Vec<&Symbol>> = HashMap::new();
    for t in &tests {
        by_file.entry(t.file.clone()).or_default().push(t);
    }

    let mut summary_lines: Vec<String> = Vec::new();
    for (file, syms) in &by_file {
        summary_lines.push(format!(
            "{}:\n  {}",
            file,
            syms.iter().map(|s| s.name.clone()).collect::<Vec<_>>().join(", ")
        ));
    }

    let data = serde_json::to_value(&tests)?;
    let files: Vec<String> = tests.iter().map(|t| t.file.clone()).collect();
    Ok(QueryResponse::ok(
        format!("{} test functions found:\n{}\n", tests.len(), summary_lines.join("\n\n")),
        data,
    ).with_files(files))
}

fn file_imports(store: &IndexStore, file: &str) -> Result<QueryResponse> {
    let imports = store.imports_from_file(file)?;
    if imports.is_empty() {
        return Ok(QueryResponse::empty(&format!("No imports found in {}", file)));
    }

    let summary = imports
        .iter()
        .map(|r| format!("  {} (line {})", r.to_name, r.line))
        .join("\n");

    Ok(QueryResponse::ok(
        format!("Imports in {}:\n{}\n", file, summary),
        serde_json::to_value(&imports)?,
    ).with_files(vec![file.to_string()]))
}

fn search(store: &IndexStore, query: &str, max_results: usize) -> Result<QueryResponse> {
    let results = store.search(query)?;
    if results.is_empty() {
        return Ok(QueryResponse::empty(&format!("No results for '{}'", query)));
    }

    let _truncated = results.len() > max_results;
    let results: Vec<_> = results.into_iter().take(max_results).collect();

    let summary = results
        .iter()
        .map(|s| format!("  {} [{}] — {}:{}", s.qualified_name, s.kind.name(), s.file, s.start_line))
        .collect::<Vec<_>>()
        .join("\n");

    let data = serde_json::to_value(&results)?;
    let files: Vec<String> = results.iter().map(|s| s.file.clone()).collect();
    Ok(QueryResponse::ok(
        format!(
            "Found {} results for '{}' (showing {}):\n{}\n",
            results.len(), query, max_results, summary
        ),
        data,
    ).with_files(files))
}

fn type_definitions(store: &IndexStore) -> Result<QueryResponse> {
    let types = store.all_types()?;
    if types.is_empty() {
        return Ok(QueryResponse::empty("No type definitions found"));
    }

    let summary: Vec<String> = types
        .iter()
        .map(|s| format!(
            "  {} [{}] — {}:{}",
            s.qualified_name, s.kind.name(), s.file, s.start_line
        ))
        .collect();
    let summary_text = summary.join("\n");

    let data = serde_json::to_value(&types)?;
    let files: Vec<String> = types.iter().map(|t| t.file.clone()).collect();
    Ok(QueryResponse::ok(
        format!("{} type definitions:\n{}\n", types.len(), summary_text),
        data,
    ).with_files(files))
}

fn stats(store: &IndexStore) -> Result<QueryResponse> {
    let stats = store.stats()?;

    let mut kind_lines: Vec<String> = stats.by_kind.iter().map(|(k, v)| format!("    {}: {}", k, v)).collect();
    kind_lines.sort();

    let summary = format!(
        "Project Statistics:\n\
         ---------------------\n\
         Total files: {}\n\
         Total symbols: {}\n\
         Total lines: {}\n\
         Relationships: {}\n\
         \n\
         By kind:\n{}\n",
        stats.files, stats.symbols, stats.total_lines, stats.relationships,
        kind_lines.join("\n")
    );

    let data = serde_json::to_value(&stats)?;
    Ok(QueryResponse::ok(summary, data))
}

fn ask_about(store: &IndexStore, question: &str) -> Result<QueryResponse> {
    let question_lower = question.to_lowercase();

    let response = if question_lower.contains("what") && question_lower.contains("function") {
        let funcs = store.all_functions()?;
        let by_file = count_by_file(&funcs);
        format!(
            "This project has {} functions across {} files. Top files by function count:\n  {}",
            funcs.len(),
            by_file.len(),
            top_n(&by_file, 5)
                .iter()
                .map(|(f, cnt)| format!("{}: {} functions", f, cnt))
                .join("\n  ")
        )
    } else if question_lower.contains("what")
        && (question_lower.contains("type") || question_lower.contains("class")
            || question_lower.contains("struct"))
    {
        let types = store.all_types()?;
        format!(
            "This project has {} type definitions:\n  {}",
            types.len(),
            types.iter()
                .take(20)
                .map(|t| format!("{} [{}] in {}", t.qualified_name, t.kind.name(), t.file))
                .collect::<Vec<_>>()
                .join("\n  ")
        )
    } else if question_lower.contains("test") {
        let tests = store.test_functions()?;
        let by_file = count_by_file(&tests);
        format!(
            "Found {} test functions. Grouped by file:\n  {}",
            tests.len(),
            top_n(&by_file, 5)
                .iter()
                .map(|(f, cnt)| format!("{}: {} tests", f, cnt))
                .join("\n  ")
        )
    } else if question_lower.contains("import") || question_lower.contains("depend") {
        "Use FileImports query on specific files to see dependencies. Try: FileImports { file: \"src/main.rs\" }".to_string()
    } else {
        format!(
            "Query '{}' received. Available queries: project_map, find_symbol, all_tests, type_definitions, search, file_symbols, callers, callees, stats.",
            question
        )
    };

    Ok(QueryResponse::empty(&response))
}

fn count_by_file(symbols: &[Symbol]) -> HashMap<String, usize> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for s in symbols {
        *counts.entry(s.file.clone()).or_default() += 1;
    }
    counts
}

fn top_n(counts: &HashMap<String, usize>, n: usize) -> Vec<(String, usize)> {
    let mut entries: Vec<_> = counts.iter().map(|(k, v)| (k.clone(), *v)).collect();
    entries.sort_by_key(|(_, v)| *v);
    entries.into_iter().rev().take(n).collect()
}
