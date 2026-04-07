//! Language detection and tree-sitter parser selection.
//!
//! PairCoder supports multiple languages natively via tree-sitter grammars.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

/// Supported languages with their file extensions and tree-sitter configurations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    Rust,
    JavaScript,
    TypeScript,
    Python,
    Go,
    Unknown,
}

impl Language {
    /// Detect language from a file path.
    pub fn from_path(path: &Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        match ext.as_str() {
            "rs" => Language::Rust,
            "js" | "mjs" | "cjs" => Language::JavaScript,
            "ts" | "mts" | "cts" => Language::TypeScript,
            "jsx" | "tsx" => Language::TypeScript, // TSX also uses TypeScript parser
            "py" | "pyi" => Language::Python,
            "go" => Language::Go,
            _ => Language::Unknown,
        }
    }

    /// Human-readable name.
    pub fn name(&self) -> &'static str {
        match self {
            Language::Rust => "Rust",
            Language::JavaScript => "JavaScript",
            Language::TypeScript => "TypeScript",
            Language::Python => "Python",
            Language::Go => "Go",
            Language::Unknown => "Unknown",
        }
    }

    /// Whether this language is supported for parsing.
    pub fn is_supported(&self) -> bool {
        !matches!(self, Language::Unknown)
    }

    /// File extensions associated with this language.
    pub fn extensions(&self) -> &'static [&'static str] {
        match self {
            Language::Rust => &["rs"],
            Language::JavaScript => &["js", "mjs", "cjs"],
            Language::TypeScript => &["ts", "mts", "cts", "tsx", "jsx"],
            Language::Python => &["py", "pyi"],
            Language::Go => &["go"],
            Language::Unknown => &[],
        }
    }
}

impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name())
    }
}

/// Tree-sitter language parser configurations.
pub static LANGUAGE_PARSERS: LazyLock<HashMap<Language, &'static str>> =
    LazyLock::new(|| {
        let mut m = HashMap::new();
        m.insert(Language::Rust, "rust");
        m.insert(Language::JavaScript, "javascript");
        m.insert(Language::TypeScript, "typescript");
        m.insert(Language::Python, "python");
        m.insert(Language::Go, "go");
        m
    });
