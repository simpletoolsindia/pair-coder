//! PairCoder Project Indexer CLI binary.
#![allow(unused)]

fn main() {
    // Simple CLI — the library is the main product.
    // For full CLI with subcommands, use the parent codebase's CLI.
    println!("PairCoder Project Indexer");
    println!("");
    println!("Usage:");
    println!("  cargo run --example index_project -- <project_path>");
    println!("");
    println!("Or use as a library:");
    println!("  use project_indexer::{{ProjectIndexer, IndexQuery}};");
}
