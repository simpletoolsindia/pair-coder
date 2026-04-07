//! PairCoder Project Indexer
//!
//! Builds a semantic understanding of a codebase so the LLM has deep context
//! when working on tasks. Inspired by Aider's repo map but extended for
//! multi-language support, call graphs, and LLM-native query tools.

pub mod indexer;
pub mod parser;
pub mod query;
pub mod store;
pub mod symbols;
pub mod language;

pub use indexer::ProjectIndexer;
pub use query::{execute_query, IndexQuery, QueryResponse};
pub use store::{IndexStore, IndexStats};
pub use symbols::{infer_file_purpose, Relationship, RelationshipKind, Symbol, SymbolKind};
pub use language::Language;
