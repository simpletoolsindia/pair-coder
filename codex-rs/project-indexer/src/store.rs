//! SQLite-backed index store for fast retrieval.
//!
//! Stores symbols, relationships, and file metadata. Designed for
//! fast queries by the LLM tool layer.

use crate::symbols::{Relationship, RelationshipKind, Symbol, SymbolKind};
use anyhow::Result;
use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::path::Path;

/// The index store backed by SQLite.
pub struct IndexStore {
    conn: Connection,
    project_root: String,
}

impl IndexStore {
    /// Open or create an index store at the given path.
    pub fn open(path: &Path, project_root: &str) -> Result<Self> {
        let conn = Connection::open(path)?;
        let store = Self {
            conn,
            project_root: project_root.to_string(),
        };
        store.init_schema()?;
        Ok(store)
    }

    /// Initialize the SQLite schema.
    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS metadata (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS symbols (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                kind TEXT NOT NULL,
                file TEXT NOT NULL,
                start_line INTEGER NOT NULL,
                end_line INTEGER NOT NULL,
                start_col INTEGER NOT NULL,
                end_col INTEGER NOT NULL,
                signature TEXT,
                doc TEXT,
                language TEXT NOT NULL,
                qualified_name TEXT NOT NULL,
                parent_id TEXT,
                visibility TEXT NOT NULL DEFAULT 'public',
                is_test INTEGER NOT NULL DEFAULT 0,
                is_async INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS relationships (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                from_id TEXT NOT NULL,
                from_file TEXT NOT NULL,
                to_id TEXT,
                to_name TEXT NOT NULL,
                kind TEXT NOT NULL,
                line INTEGER NOT NULL,
                col INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS files (
                path TEXT PRIMARY KEY,
                is_dir INTEGER NOT NULL,
                name TEXT NOT NULL,
                language TEXT,
                lines INTEGER,
                size_bytes INTEGER NOT NULL,
                purpose TEXT,
                hash TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_symbols_file ON symbols(file);
            CREATE INDEX IF NOT EXISTS idx_symbols_kind ON symbols(kind);
            CREATE INDEX IF NOT EXISTS idx_symbols_name ON symbols(name);
            CREATE INDEX IF NOT EXISTS idx_symbols_qualified ON symbols(qualified_name);
            CREATE INDEX IF NOT EXISTS idx_rels_from ON relationships(from_id);
            CREATE INDEX IF NOT EXISTS idx_rels_to ON relationships(to_name);
            CREATE INDEX IF NOT EXISTS idx_rels_kind ON relationships(kind);
            "#,
        )?;
        Ok(())
    }

    /// Clear all data for a fresh reindex.
    pub fn clear(&self) -> Result<()> {
        self.conn.execute("DELETE FROM relationships", [])?;
        self.conn.execute("DELETE FROM symbols", [])?;
        self.conn.execute("DELETE FROM files", [])?;
        Ok(())
    }

    /// Store a batch of symbols.
    pub fn insert_symbols(&self, symbols: &[Symbol]) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "INSERT OR REPLACE INTO symbols
             (id, name, kind, file, start_line, end_line, start_col, end_col,
              signature, doc, language, qualified_name, parent_id, visibility, is_test, is_async)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        )?;

        for sym in symbols {
            stmt.execute(params![
                sym.id,
                sym.name,
                sym.kind.name(),
                sym.file,
                sym.start_line,
                sym.end_line,
                sym.start_col,
                sym.end_col,
                sym.signature,
                sym.doc,
                sym.language,
                sym.qualified_name,
                sym.parent_id,
                sym.visibility,
                sym.is_test as i32,
                sym.is_async as i32,
            ])?;
        }
        Ok(())
    }

    /// Store a batch of relationships.
    pub fn insert_relationships(&self, rels: &[Relationship]) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "INSERT INTO relationships
             (from_id, from_file, to_id, to_name, kind, line, col)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;

        for rel in rels {
            stmt.execute(params![
                rel.from_id,
                rel.from_file,
                rel.to_id,
                rel.to_name,
                rel.kind.name(),
                rel.line,
                rel.col,
            ])?;
        }
        Ok(())
    }

    /// Store file metadata.
    pub fn insert_file(&self, path: &str, is_dir: bool, name: &str, language: Option<&str>, lines: Option<u32>, size: u64, purpose: Option<&str>, hash: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO files (path, is_dir, name, language, lines, size_bytes, purpose, hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![path, is_dir as i32, name, language, lines, size as i64, purpose, hash],
        )?;
        Ok(())
    }

    /// Set metadata.
    pub fn set_metadata(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    /// Get metadata.
    pub fn get_metadata(&self, key: &str) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare("SELECT value FROM metadata WHERE key = ?1")?;
        let result: rusqlite::Result<String> = stmt.query_row(params![key], |row| row.get(0));
        Ok(result.ok())
    }

    /// Query symbols by kind.
    pub fn symbols_by_kind(&self, kind: SymbolKind) -> Result<Vec<Symbol>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, file, start_line, end_line, start_col, end_col,
                    signature, doc, language, qualified_name, parent_id, visibility, is_test, is_async
             FROM symbols WHERE kind = ?1 ORDER BY file, start_line",
        )?;
        let rows = stmt.query_map(params![kind.name()], |row| row_to_symbol(row))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Query symbols by file.
    pub fn symbols_by_file(&self, file: &str) -> Result<Vec<Symbol>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, file, start_line, end_line, start_col, end_col,
                    signature, doc, language, qualified_name, parent_id, visibility, is_test, is_async
             FROM symbols WHERE file = ?1 ORDER BY start_line",
        )?;
        let rows = stmt.query_map(params![file], |row| row_to_symbol(row))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Query symbols by name (partial match).
    pub fn symbols_by_name(&self, name: &str) -> Result<Vec<Symbol>> {
        let pattern = format!("%{}%", name);
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, file, start_line, end_line, start_col, end_col,
                    signature, doc, language, qualified_name, parent_id, visibility, is_test, is_async
             FROM symbols WHERE name LIKE ?1 ORDER BY file, start_line",
        )?;
        let rows = stmt.query_map(params![pattern], |row| row_to_symbol(row))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Get all functions and methods (useful for understanding code structure).
    pub fn all_functions(&self) -> Result<Vec<Symbol>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, file, start_line, end_line, start_col, end_col,
                    signature, doc, language, qualified_name, parent_id, visibility, is_test, is_async
             FROM symbols WHERE kind IN ('function', 'method') ORDER BY file, start_line",
        )?;
        let rows = stmt.query_map([], |row| row_to_symbol(row))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Get all types (classes, structs, enums, traits, interfaces).
    pub fn all_types(&self) -> Result<Vec<Symbol>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, file, start_line, end_line, start_col, end_col,
                    signature, doc, language, qualified_name, parent_id, visibility, is_test, is_async
             FROM symbols WHERE kind IN ('class', 'struct', 'enum', 'trait', 'interface')
             ORDER BY file, start_line",
        )?;
        let rows = stmt.query_map([], |row| row_to_symbol(row))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Get call graph for a symbol.
    pub fn calls_from(&self, symbol_id: &str) -> Result<Vec<Relationship>> {
        let mut stmt = self.conn.prepare(
            "SELECT from_id, from_file, to_id, to_name, kind, line, col
             FROM relationships WHERE from_id = ?1 AND kind = 'call'",
        )?;
        let rows = stmt.query_map(params![symbol_id], |row| row_to_rel(row))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Get all call relationships from a file.
    pub fn calls_from_file(&self, file: &str) -> Result<Vec<Relationship>> {
        let mut stmt = self.conn.prepare(
            "SELECT from_id, from_file, to_id, to_name, kind, line, col
             FROM relationships WHERE from_file = ?1 AND kind = 'call'",
        )?;
        let rows = stmt.query_map(params![file], |row| row_to_rel(row))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Get imports from a file.
    pub fn imports_from_file(&self, file: &str) -> Result<Vec<Relationship>> {
        let mut stmt = self.conn.prepare(
            "SELECT from_id, from_file, to_id, to_name, kind, line, col
             FROM relationships WHERE from_file = ?1 AND kind = 'import'",
        )?;
        let rows = stmt.query_map(params![file], |row| row_to_rel(row))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Get test functions.
    pub fn test_functions(&self) -> Result<Vec<Symbol>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, file, start_line, end_line, start_col, end_col,
                    signature, doc, language, qualified_name, parent_id, visibility, is_test, is_async
             FROM symbols WHERE is_test = 1 ORDER BY file, start_line",
        )?;
        let rows = stmt.query_map([], |row| row_to_symbol(row))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Get statistics about the indexed project.
    pub fn stats(&self) -> Result<IndexStats> {
        let symbol_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM symbols", [], |r| r.get(0)
        )?;
        let rel_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM relationships", [], |r| r.get(0)
        )?;
        let file_count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM files WHERE is_dir = 0", [], |r| r.get(0)
        )?;
        let lines_total: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(lines), 0) FROM files WHERE is_dir = 0", [], |r| r.get(0)
        )?;

        let kind_counts: HashMap<String, i64> = {
            let mut stmt = self.conn.prepare(
                "SELECT kind, COUNT(*) FROM symbols GROUP BY kind"
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            rows.collect::<Result<HashMap<_, _>, _>>()?
        };

        Ok(IndexStats {
            symbols: symbol_count,
            relationships: rel_count,
            files: file_count,
            total_lines: lines_total,
            by_kind: kind_counts,
        })
    }

    /// Search symbols by query string (searches name, signature, doc).
    pub fn search(&self, query: &str) -> Result<Vec<Symbol>> {
        let pattern = format!("%{}%", query);
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, file, start_line, end_line, start_col, end_col,
                    signature, doc, language, qualified_name, parent_id, visibility, is_test, is_async
             FROM symbols
             WHERE name LIKE ?1 OR signature LIKE ?1 OR doc LIKE ?1
             ORDER BY
                CASE WHEN name LIKE ?2 THEN 0 ELSE 1 END,
                file, start_line",
        )?;
        let starts_with = format!("{}%", query);
        let rows = stmt.query_map(params![pattern, starts_with], |row| row_to_symbol(row))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Serialize the full index to JSON for LLM context.
    pub fn to_json_summary(&self) -> Result<String> {
        let stats = self.stats()?;
        let types = self.all_types()?;
        let funcs = self.all_functions()?;

        let summary = serde_json::json!({
            "project_root": self.project_root,
            "stats": stats,
            "types": types,
            "functions": funcs,
        });

        Ok(serde_json::to_string_pretty(&summary)?)
    }
}

fn row_to_symbol(row: &rusqlite::Row) -> rusqlite::Result<Symbol> {
    let kind_str: String = row.get(2)?;
    let kind = match kind_str.as_str() {
        "function" => SymbolKind::Function,
        "method" => SymbolKind::Method,
        "class" => SymbolKind::Class,
        "struct" => SymbolKind::Struct,
        "enum" => SymbolKind::Enum,
        "trait" => SymbolKind::Trait,
        "interface" => SymbolKind::Interface,
        "module" => SymbolKind::Module,
        "constant" => SymbolKind::Constant,
        "variable" => SymbolKind::Variable,
        "type_alias" => SymbolKind::TypeAlias,
        _ => SymbolKind::Function,
    };

    Ok(Symbol {
        id: row.get(0)?,
        name: row.get(1)?,
        kind,
        file: row.get(3)?,
        start_line: row.get(4)?,
        end_line: row.get(5)?,
        start_col: row.get(6)?,
        end_col: row.get(7)?,
        signature: row.get(8)?,
        doc: row.get(9)?,
        language: row.get(10)?,
        qualified_name: row.get(11)?,
        parent_id: row.get(12)?,
        visibility: row.get::<_, String>(13).unwrap_or_else(|_| "public".to_string()),
        is_test: row.get::<_, i32>(14)? != 0,
        is_async: row.get::<_, i32>(15)? != 0,
    })
}

fn row_to_rel(row: &rusqlite::Row) -> rusqlite::Result<Relationship> {
    let kind_str: String = row.get(4)?;
    let kind = match kind_str.as_str() {
        "call" => RelationshipKind::Call,
        "has_type" => RelationshipKind::HasType,
        "import" => RelationshipKind::Import,
        "extends" => RelationshipKind::Extends,
        "implements" => RelationshipKind::Implements,
        "uses" => RelationshipKind::Uses,
        "returns" => RelationshipKind::Returns,
        "parameter" => RelationshipKind::Parameter,
        "raises" => RelationshipKind::Raises,
        _ => RelationshipKind::Uses,
    };

    Ok(Relationship {
        from_id: row.get(0)?,
        from_file: row.get(1)?,
        to_id: row.get(2)?,
        to_name: row.get(3)?,
        kind,
        line: row.get(5)?,
        col: row.get(6)?,
    })
}

/// Statistics about an indexed project.
#[derive(Debug, Clone, serde::Serialize)]
pub struct IndexStats {
    pub symbols: i64,
    pub relationships: i64,
    pub files: i64,
    pub total_lines: i64,
    pub by_kind: std::collections::HashMap<String, i64>,
}
