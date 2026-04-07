//! Symbol extraction from parsed ASTs.
//!
//! Extracts functions, classes, structs, enums, traits, methods, and their
//! relationships from source code.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Kind of symbol extracted from source code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Function,
    Method,
    Class,
    Struct,
    Enum,
    Trait,
    Interface,
    Module,
    Constant,
    Variable,
    TypeAlias,
}

impl SymbolKind {
    pub fn name(&self) -> &'static str {
        match self {
            SymbolKind::Function => "function",
            SymbolKind::Method => "method",
            SymbolKind::Class => "class",
            SymbolKind::Struct => "struct",
            SymbolKind::Enum => "enum",
            SymbolKind::Trait => "trait",
            SymbolKind::Interface => "interface",
            SymbolKind::Module => "module",
            SymbolKind::Constant => "constant",
            SymbolKind::Variable => "variable",
            SymbolKind::TypeAlias => "type_alias",
        }
    }

    /// Whether this symbol can contain other symbols (container type).
    pub fn is_container(&self) -> bool {
        matches!(
            self,
            SymbolKind::Class
                | SymbolKind::Struct
                | SymbolKind::Enum
                | SymbolKind::Trait
                | SymbolKind::Interface
                | SymbolKind::Module
        )
    }
}

/// A single symbol extracted from source code.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Symbol {
    /// Unique identifier within the project (e.g., "src/main.rs::calculate_total")
    pub id: String,

    /// Display name (e.g., "calculate_total")
    pub name: String,

    /// Kind of symbol
    pub kind: SymbolKind,

    /// File where this symbol is defined
    pub file: String,

    /// Starting line number (1-indexed)
    pub start_line: u32,

    /// Ending line number (1-indexed)
    pub end_line: u32,

    /// Column of start
    pub start_col: u32,

    /// Column of end
    pub end_col: u32,

    /// Full signature (e.g., "fn calculate_total(items: Vec<Item>) -> Money")
    pub signature: Option<String>,

    /// First line of doc comment (if any)
    pub doc: Option<String>,

    /// Language this symbol is written in
    pub language: String,

    /// Qualified name including container (e.g., "MyStruct::my_method")
    pub qualified_name: String,

    /// Parent symbol ID if nested (e.g., class.method)
    pub parent_id: Option<String>,

    /// Visibility (public, private, etc.)
    #[serde(default)]
    pub visibility: String,

    /// Whether this is a test function
    #[serde(default)]
    pub is_test: bool,

    /// Whether this is async
    #[serde(default)]
    pub is_async: bool,
}

impl Symbol {
    /// Create a new symbol with required fields.
    pub fn new(name: String, kind: SymbolKind, file: String, start_line: u32) -> Self {
        let id = format!("{}::{}", file, name);
        Self {
            id: id.clone(),
            name: name.clone(),
            qualified_name: name,
            kind,
            file,
            start_line,
            end_line: start_line,
            start_col: 0,
            end_col: 0,
            signature: None,
            doc: None,
            language: "unknown".to_string(),
            parent_id: None,
            visibility: "public".to_string(),
            is_test: false,
            is_async: false,
        }
    }

    /// Short summary for LLM context windows.
    pub fn to_summary(&self) -> String {
        let sig = self
            .signature
            .as_ref()
            .map(|s| format!(" — {}", s))
            .unwrap_or_default();
        format!(
            "[{}] {} ({}{})",
            self.kind.name(),
            self.qualified_name,
            self.language,
            sig
        )
    }
}

/// A relationship between two symbols or a symbol and an external reference.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Relationship {
    /// ID of the source symbol (the one making the reference)
    pub from_id: String,

    /// File containing the source
    pub from_file: String,

    /// ID of the target symbol (if internal), otherwise None
    pub to_id: Option<String>,

    /// External name being referenced (e.g., "std::collections::HashMap")
    pub to_name: String,

    /// Kind of relationship
    pub kind: RelationshipKind,

    /// Line where this relationship appears
    pub line: u32,

    /// Column
    pub col: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationshipKind {
    /// Calls a function/method
    Call,
    /// Defines a field of type
    HasType,
    /// Imports a module
    Import,
    /// Extends a class/trait
    Extends,
    /// Implements an interface/trait
    Implements,
    /// Uses a value
    Uses,
    /// Returns a type
    Returns,
    /// Parameter of type
    Parameter,
    /// Throws/exits with error
    Raises,
}

impl RelationshipKind {
    pub fn name(&self) -> &'static str {
        match self {
            RelationshipKind::Call => "call",
            RelationshipKind::HasType => "has_type",
            RelationshipKind::Import => "import",
            RelationshipKind::Extends => "extends",
            RelationshipKind::Implements => "implements",
            RelationshipKind::Uses => "uses",
            RelationshipKind::Returns => "returns",
            RelationshipKind::Parameter => "parameter",
            RelationshipKind::Raises => "raises",
        }
    }
}

/// A node in the file tree (directory or file).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileNode {
    pub path: String,
    pub is_dir: bool,
    pub name: String,

    /// Programming language (if file)
    pub language: Option<String>,

    /// Number of lines of code (if file)
    pub lines: Option<u32>,

    /// Size in bytes
    pub size_bytes: u64,

    /// Purpose inferred from name/comments (e.g., "main entry point", "API router")
    pub purpose: Option<String>,

    /// Child nodes (if directory)
    #[serde(default)]
    pub children: Vec<FileNode>,
}

impl FileNode {
    /// Build a file tree from a flat list of file paths.
    pub fn build_tree(files: &[String]) -> FileNode {
        let mut root = FileNode {
            path: ".".to_string(),
            is_dir: true,
            name: ".".to_string(),
            language: None,
            lines: None,
            size_bytes: 0,
            purpose: None,
            children: Vec::new(),
        };

        let mut dirs: HashSet<String> = HashSet::new();

        // Collect all directories
        for file in files {
            let mut parts: Vec<&str> = file.split('/').collect();
            while !parts.is_empty() {
                parts.pop();
                if !parts.is_empty() {
                    dirs.insert(parts.join("/"));
                }
            }
        }

        // Build tree structure — simplified: just list files at root for now
        // A full implementation would recursively build the tree
        for file in files {
            let name = std::path::Path::new(file)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(file)
                .to_string();

            let language = Language::from_path(std::path::Path::new(file))
                .name()
                .to_string();

            root.children.push(FileNode {
                path: file.clone(),
                is_dir: false,
                name,
                language: Some(language),
                lines: None,
                size_bytes: 0,
                purpose: None,
                children: Vec::new(),
            });
        }

        root
    }
}

/// Purpose inference from file path patterns.
pub fn infer_file_purpose(path: &str, first_line: Option<&str>) -> Option<String> {
    let path_lower = path.to_lowercase();

    // Check path patterns
    let path_purposes = [
        ("main.rs", "main entry point"),
        ("lib.rs", "library root"),
        ("mod.rs", "module root"),
        ("mod_", "module"),
        ("_test.", "tests"),
        ("_tests.", "tests"),
        ("test_", "tests"),
        ("bench_", "benchmark"),
        ("config", "configuration"),
        ("settings", "configuration"),
        ("types", "type definitions"),
        ("errors", "error handling"),
        ("utils", "utilities"),
        ("helpers", "helper functions"),
        ("middleware", "middleware"),
        ("handler", "request handler"),
        ("router", "URL routing"),
        ("controller", "controller"),
        ("model", "data model"),
        ("schema", "schema/validation"),
        ("migration", "database migration"),
        ("seed", "database seed"),
        ("api", "API endpoints"),
        ("service", "business logic"),
        ("client", "client implementation"),
        ("server", "server implementation"),
        ("indexer", "search/indexing"),
    ];

    for (pattern, purpose) in &path_purposes {
        if path_lower.contains(pattern) {
            return Some(purpose.to_string());
        }
    }

    // Check first line comment
    if let Some(line) = first_line {
        let line = line.trim();
        if line.starts_with("//!") || line.starts_with("#!") || line.starts_with("\"\"\"") {
            // Extract summary from doc comment
            let cleaned = line
                .trim_start_matches(|c: char| c == '!' || c == '#' || c == '"' || c == ' ')
                .chars()
                .take(80)
                .collect::<String>();
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
    }

    None
}

use crate::language::Language;
