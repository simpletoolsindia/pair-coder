//! Tree-sitter based AST parser for symbol extraction.
//!
//! Parses source files and extracts symbols, signatures, and relationships.

use crate::language::Language;
use crate::symbols::{Relationship, RelationshipKind, Symbol, SymbolKind};
use std::collections::HashMap;
use std::path::Path;
use std::str;
use tree_sitter::Parser;
use tree_sitter::Language as TsLanguage;

unsafe extern "C" {
    fn tree_sitter_rust() -> *mut std::ffi::c_void;
    fn tree_sitter_javascript() -> *mut std::ffi::c_void;
    fn tree_sitter_typescript() -> *mut std::ffi::c_void;
    fn tree_sitter_python() -> *mut std::ffi::c_void;
    fn tree_sitter_go() -> *mut std::ffi::c_void;
}

/// Parse a source file and extract all symbols.
pub fn parse_file(path: &Path, source: &str) -> (Vec<Symbol>, Vec<Relationship>) {
    let lang = Language::from_path(path);

    let mut parser = Parser::new();
    let ts_lang: TsLanguage = match lang {
        Language::Rust => unsafe { TsLanguage::from_raw(tree_sitter_rust() as *const _) },
        Language::JavaScript => unsafe { TsLanguage::from_raw(tree_sitter_javascript() as *const _) },
        Language::TypeScript => unsafe { TsLanguage::from_raw(tree_sitter_typescript() as *const _) },
        Language::Python => unsafe { TsLanguage::from_raw(tree_sitter_python() as *const _) },
        Language::Go => unsafe { TsLanguage::from_raw(tree_sitter_go() as *const _) },
        Language::Unknown => return (Vec::new(), Vec::new()),
    };

    let _ = parser.set_language(&ts_lang);
    let tree = parser.parse(source, None);

    let Some(tree) = tree else {
        return (Vec::new(), Vec::new());
    };

    let root = tree.root_node();
    let file_str = path.to_string_lossy().to_string();

    let mut symbols = Vec::new();
    let mut relationships = Vec::new();
    let mut container_stack: Vec<String> = Vec::new();

    match lang {
        Language::Rust => extract_rust_symbols(root, source, &file_str, &mut symbols, &mut relationships, &mut container_stack),
        Language::JavaScript | Language::TypeScript => extract_js_symbols(root, source, &file_str, &mut symbols, &mut relationships, &mut container_stack),
        Language::Python => extract_python_symbols(root, source, &file_str, &mut symbols, &mut relationships, &mut container_stack),
        Language::Go => extract_go_symbols(root, source, &file_str, &mut symbols, &mut relationships, &mut container_stack),
        Language::Unknown => {}
    }

    (symbols, relationships)
}

/// Get text content of a node.
fn node_text<'a>(node: &tree_sitter::Node<'a>, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

// ─── Rust extraction ─────────────────────────────────────────────────────────

fn extract_rust_symbols(
    node: tree_sitter::Node,
    source: &str,
    file: &str,
    symbols: &mut Vec<Symbol>,
    relationships: &mut Vec<Relationship>,
    container_stack: &mut Vec<String>,
) {
    let kind = node.kind();

    match kind {
        "function_item" | "function_declaration" | "function_definition" => {
            if let Some((name, sig)) = extract_rust_fn_details(&node, source) {
                let range = node.range();
                let qualified = qualify_name(&name, container_stack);
                let id = format!("{}::{}", file, qualified);
                let text = node_text(&node, source);
                let is_test = text.contains("#[test]");
                let is_async = text.contains("async fn");
                let visibility = extract_visibility(text);

                let parent_id = container_stack.last().cloned();
                symbols.push(Symbol {
                    id,
                    name: name.clone(),
                    qualified_name: qualified,
                    kind: SymbolKind::Function,
                    file: file.to_string(),
                    start_line: range.start_point.row as u32 + 1,
                    end_line: range.end_point.row as u32 + 1,
                    start_col: range.start_point.column as u32,
                    end_col: range.end_point.column as u32,
                    signature: Some(sig),
                    doc: extract_doc_comment(text),
                    language: "Rust".to_string(),
                    parent_id,
                    visibility,
                    is_test,
                    is_async,
                });
            }
        }
        "struct_item" => {
            if let Some(name) = get_field_text(&node, source, "identifier") {
                let range = node.range();
                let qualified = qualify_name(&name, container_stack);
                let id = format!("{}::{}", file, qualified);
                let text = node_text(&node, source);
                container_stack.push(id.clone());

                symbols.push(Symbol {
                    id: id.clone(),
                    name: name.clone(),
                    qualified_name: qualified.clone(),
                    kind: SymbolKind::Struct,
                    file: file.to_string(),
                    start_line: range.start_point.row as u32 + 1,
                    end_line: range.end_point.row as u32 + 1,
                    start_col: range.start_point.column as u32,
                    end_col: range.end_point.column as u32,
                    signature: Some(format!("struct {}", name)),
                    doc: extract_doc_comment(text),
                    language: "Rust".to_string(),
                    parent_id: container_stack.get(container_stack.len().saturating_sub(2)).cloned(),
                    visibility: extract_visibility(text),
                    is_test: false,
                    is_async: false,
                });

                // Recurse for methods/fields inside struct
                extract_rust_children(&node, source, file, symbols, relationships, container_stack);
                container_stack.pop();
            }
        }
        "enum_item" => {
            if let Some(name) = get_field_text(&node, source, "identifier") {
                let range = node.range();
                let qualified = qualify_name(&name, container_stack);
                let id = format!("{}::{}", file, qualified);
                let text = node_text(&node, source);
                container_stack.push(id.clone());

                symbols.push(Symbol {
                    id,
                    name: name.clone(),
                    qualified_name: qualified,
                    kind: SymbolKind::Enum,
                    file: file.to_string(),
                    start_line: range.start_point.row as u32 + 1,
                    end_line: range.end_point.row as u32 + 1,
                    start_col: range.start_point.column as u32,
                    end_col: range.end_point.column as u32,
                    signature: Some(format!("enum {}", name)),
                    doc: extract_doc_comment(text),
                    language: "Rust".to_string(),
                    parent_id: container_stack.get(container_stack.len().saturating_sub(2)).cloned(),
                    visibility: extract_visibility(text),
                    is_test: false,
                    is_async: false,
                });

                extract_rust_children(&node, source, file, symbols, relationships, container_stack);
                container_stack.pop();
            }
        }
        "trait_item" => {
            if let Some(name) = get_field_text(&node, source, "identifier") {
                let range = node.range();
                let qualified = qualify_name(&name, container_stack);
                let id = format!("{}::{}", file, qualified);
                let text = node_text(&node, source);
                container_stack.push(id.clone());

                symbols.push(Symbol {
                    id,
                    name,
                    qualified_name: qualified,
                    kind: SymbolKind::Trait,
                    file: file.to_string(),
                    start_line: range.start_point.row as u32 + 1,
                    end_line: range.end_point.row as u32 + 1,
                    start_col: range.start_point.column as u32,
                    end_col: range.end_point.column as u32,
                    signature: None,
                    doc: extract_doc_comment(text),
                    language: "Rust".to_string(),
                    parent_id: container_stack.get(container_stack.len().saturating_sub(2)).cloned(),
                    visibility: extract_visibility(text),
                    is_test: false,
                    is_async: false,
                });

                extract_rust_children(&node, source, file, symbols, relationships, container_stack);
                container_stack.pop();
            }
        }
        "use_declaration" => {
            let text = node_text(&node, source).trim().to_string();
            let range = node.range();
            let from_id = container_stack.last().cloned().unwrap_or_else(|| file.to_string());
            relationships.push(Relationship {
                from_id,
                from_file: file.to_string(),
                to_id: None,
                to_name: text,
                kind: RelationshipKind::Import,
                line: range.start_point.row as u32 + 1,
                col: range.start_point.column as u32,
            });
        }
        "call_expression" => {
            let _text = node_text(&node, source);
            // Extract the function being called
            if let Some(func_node) = node.child_by_field_name("function") {
                let from_id = container_stack.last().cloned().unwrap_or_else(|| file.to_string());
                let range = node.range();
                relationships.push(Relationship {
                    from_id,
                    from_file: file.to_string(),
                    to_id: None,
                    to_name: node_text(&func_node, source).trim().to_string(),
                    kind: RelationshipKind::Call,
                    line: range.start_point.row as u32 + 1,
                    col: range.start_point.column as u32,
                });
            }
        }
        "impl_item" => {
            // Recurse into impl block
            extract_rust_children(&node, source, file, symbols, relationships, container_stack);
        }
        _ => {
            extract_rust_children(&node, source, file, symbols, relationships, container_stack);
        }
    }
}

fn extract_rust_children(
    node: &tree_sitter::Node,
    source: &str,
    file: &str,
    symbols: &mut Vec<Symbol>,
    relationships: &mut Vec<Relationship>,
    container_stack: &mut Vec<String>,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        let kind = child.kind();
        if matches!(
            kind,
            "function_item" | "function_declaration" | "function_definition"
                | "struct_item" | "enum_item" | "trait_item"
                | "use_declaration" | "call_expression" | "impl_item"
        ) {
            // Already handled at top level or inline
        }
        // Always recurse to find nested items
        extract_rust_symbols(child, source, file, symbols, relationships, container_stack);
    }
}

fn extract_rust_fn_details(node: &tree_sitter::Node, source: &str) -> Option<(String, String)> {
    let name = get_field_text(node, source, "identifier")?;
    let text = node_text(node, source);
    let mut sig_parts: Vec<String> = Vec::new();

    if text.contains("async fn") {
        sig_parts.push("async fn".to_string());
    } else {
        sig_parts.push("fn".to_string());
    }
    sig_parts.push(name.clone());

    // Get parameters
    if let Some(params) = node.child_by_field_name("parameters") {
        sig_parts.push(node_text(&params, source).to_string());
    } else {
        sig_parts.push("()".to_string());
    }

    // Get return type
    if let Some(ret) = node.child_by_field_name("return_type") {
        sig_parts.push("->".to_string());
        sig_parts.push(node_text(&ret, source).trim().to_string());
    }

    Some((name, sig_parts.join(" ")))
}

fn get_field_text<'a>(node: &'a tree_sitter::Node, source: &'a str, field: &str) -> Option<String> {
    node.child_by_field_name(field)
        .map(|n| node_text(&n, source).to_string())
}

fn extract_visibility(text: &str) -> String {
    if text.contains("pub(crate)") {
        "pub(crate)".to_string()
    } else if text.contains("pub(") {
        "pub".to_string()
    } else if text.contains("pub ") {
        "pub".to_string()
    } else {
        "private".to_string()
    }
}

fn extract_doc_comment(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("///") || line.starts_with("//!") {
            let cleaned = line.trim_start_matches(|c| c == '/' || c == '!').trim();
            if !cleaned.is_empty() {
                return Some(cleaned.chars().take(80).collect());
            }
        }
    }
    None
}

// ─── JS/TS extraction ────────────────────────────────────────────────────────

fn extract_js_symbols(
    node: tree_sitter::Node,
    source: &str,
    file: &str,
    symbols: &mut Vec<Symbol>,
    relationships: &mut Vec<Relationship>,
    container_stack: &mut Vec<String>,
) {
    let kind = node.kind();

    match kind {
        "function_declaration" | "function" | "arrow_function" => {
            let name = get_js_fn_name(&node, source);
            let text = node_text(&node, source);
            let range = node.range();

            if let Some(name) = name {
                let qualified = qualify_name(&name, container_stack);
                let id = format!("{}::{}", file, qualified);
                let parent_id = container_stack.last().cloned();
                let is_async = text.contains("async ");
                let is_test = text.contains("test(") || text.contains("describe(")
                    || text.contains("it(") || name.starts_with("test_");

                let visibility = if text.contains("export") { "exported" } else { "private" }.to_string();

                symbols.push(Symbol {
                    id,
                    name: name.clone(),
                    qualified_name: qualified,
                    kind: if parent_id.is_some() { SymbolKind::Method } else { SymbolKind::Function },
                    file: file.to_string(),
                    start_line: range.start_point.row as u32 + 1,
                    end_line: range.end_point.row as u32 + 1,
                    start_col: range.start_point.column as u32,
                    end_col: range.end_point.column as u32,
                    signature: Some(format!("{}{}", name, extract_js_params(&node, source))),
                    doc: None,
                    language: "JavaScript".to_string(),
                    parent_id,
                    visibility,
                    is_test,
                    is_async,
                });
            }
        }
        "class_declaration" | "class" => {
            if let Some(name) = get_field_text(&node, source, "name") {
                let range = node.range();
                let qualified = qualify_name(&name, container_stack);
                let id = format!("{}::{}", file, qualified);
                let text = node_text(&node, source);
                container_stack.push(id.clone());

                symbols.push(Symbol {
                    id: id.clone(),
                    name: name.clone(),
                    qualified_name: qualified.clone(),
                    kind: SymbolKind::Class,
                    file: file.to_string(),
                    start_line: range.start_point.row as u32 + 1,
                    end_line: range.end_point.row as u32 + 1,
                    start_col: range.start_point.column as u32,
                    end_col: range.end_point.column as u32,
                    signature: Some(format!("class {}", name)),
                    doc: None,
                    language: "JavaScript".to_string(),
                    parent_id: container_stack.get(container_stack.len().saturating_sub(2)).cloned(),
                    visibility: if text.contains("export") { "exported" } else { "private" }.to_string(),
                    is_test: false,
                    is_async: false,
                });

                // Recurse into class body
                extract_js_children(&node, source, file, symbols, relationships, container_stack);
                container_stack.pop();
            }
        }
        "import_statement" | "import_clause" => {
            let text = node_text(&node, source).trim().to_string();
            let range = node.range();
            let from_id = container_stack.last().cloned().unwrap_or_else(|| file.to_string());
            relationships.push(Relationship {
                from_id,
                from_file: file.to_string(),
                to_id: None,
                to_name: text,
                kind: RelationshipKind::Import,
                line: range.start_point.row as u32 + 1,
                col: range.start_point.column as u32,
            });
        }
        "call_expression" => {
            if let Some(func) = node.child_by_field_name("function") {
                let from_id = container_stack.last().cloned().unwrap_or_else(|| file.to_string());
                let range = node.range();
                let name = node_text(&func, source).trim().to_string();
                relationships.push(Relationship {
                    from_id,
                    from_file: file.to_string(),
                    to_id: None,
                    to_name: name,
                    kind: RelationshipKind::Call,
                    line: range.start_point.row as u32 + 1,
                    col: range.start_point.column as u32,
                });
            }
        }
        _ => {
            extract_js_children(&node, source, file, symbols, relationships, container_stack);
        }
    }
}

fn extract_js_children(
    node: &tree_sitter::Node,
    source: &str,
    file: &str,
    symbols: &mut Vec<Symbol>,
    relationships: &mut Vec<Relationship>,
    container_stack: &mut Vec<String>,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        extract_js_symbols(child, source, file, symbols, relationships, container_stack);
    }
}

fn get_js_fn_name(node: &tree_sitter::Node, source: &str) -> Option<String> {
    // Try "name" field first
    if let Some(n) = node.child_by_field_name("name") {
        return Some(node_text(&n, source).to_string());
    }
    // For anonymous functions, check parent context
    let text = node_text(node, source);
    if text.starts_with("function ") {
        // Named function: "function foo()"
        text.split_whitespace().nth(1).map(|s| s.trim_matches(|c: char| c == '(' || c == ' ').to_string())
    } else {
        None
    }
}

fn extract_js_params(node: &tree_sitter::Node, source: &str) -> String {
    node.child_by_field_name("parameters")
        .map(|n| node_text(&n, source).to_string())
        .unwrap_or_else(|| "()".to_string())
}

// ─── Python extraction ───────────────────────────────────────────────────────

fn extract_python_symbols(
    node: tree_sitter::Node,
    source: &str,
    file: &str,
    symbols: &mut Vec<Symbol>,
    relationships: &mut Vec<Relationship>,
    container_stack: &mut Vec<String>,
) {
    let kind = node.kind();

    match kind {
        "function_definition" => {
            let name = get_field_text(&node, source, "name");
            let text = node_text(&node, source);
            let range = node.range();

            if let Some(name) = name {
                let qualified = qualify_name(&name, container_stack);
                let id = format!("{}::{}", file, qualified);
                let parent_id = container_stack.last().cloned();
                let is_async = text.contains("async def");
                let is_test = text.contains("@pytest") || name.starts_with("test_") || name.starts_with("Test")
                    || text.contains("def test_") || text.contains("def Test");

                symbols.push(Symbol {
                    id,
                    name: name.clone(),
                    qualified_name: qualified,
                    kind: if parent_id.is_some() { SymbolKind::Method } else { SymbolKind::Function },
                    file: file.to_string(),
                    start_line: range.start_point.row as u32 + 1,
                    end_line: range.end_point.row as u32 + 1,
                    start_col: range.start_point.column as u32,
                    end_col: range.end_point.column as u32,
                    signature: Some(format!("def {}{}", name, extract_py_params(&node, source))),
                    doc: extract_py_doc(text),
                    language: "Python".to_string(),
                    parent_id,
                    visibility: "public".to_string(),
                    is_test,
                    is_async,
                });
            }
        }
        "class_definition" => {
            let name = get_field_text(&node, source, "name");
            let text = node_text(&node, source);
            let range = node.range();

            if let Some(name) = name {
                let qualified = qualify_name(&name, container_stack);
                let id = format!("{}::{}", file, qualified);
                container_stack.push(id.clone());

                symbols.push(Symbol {
                    id: id.clone(),
                    name: name.clone(),
                    qualified_name: qualified,
                    kind: SymbolKind::Class,
                    file: file.to_string(),
                    start_line: range.start_point.row as u32 + 1,
                    end_line: range.end_point.row as u32 + 1,
                    start_col: range.start_point.column as u32,
                    end_col: range.end_point.column as u32,
                    signature: Some(format!("class {}", name)),
                    doc: extract_py_doc(text),
                    language: "Python".to_string(),
                    parent_id: container_stack.get(container_stack.len().saturating_sub(2)).cloned(),
                    visibility: "public".to_string(),
                    is_test: false,
                    is_async: false,
                });

                extract_py_children(&node, source, file, symbols, relationships, container_stack);
                container_stack.pop();
            }
        }
        "import_statement" | "import_from_statement" => {
            let text = node_text(&node, source).trim().to_string();
            let range = node.range();
            let from_id = container_stack.last().cloned().unwrap_or_else(|| file.to_string());
            relationships.push(Relationship {
                from_id,
                from_file: file.to_string(),
                to_id: None,
                to_name: text,
                kind: RelationshipKind::Import,
                line: range.start_point.row as u32 + 1,
                col: range.start_point.column as u32,
            });
        }
        "call" => {
            if let Some(func) = node.child_by_field_name("function") {
                let from_id = container_stack.last().cloned().unwrap_or_else(|| file.to_string());
                let range = node.range();
                let name = node_text(&func, source).trim().to_string();
                relationships.push(Relationship {
                    from_id,
                    from_file: file.to_string(),
                    to_id: None,
                    to_name: name,
                    kind: RelationshipKind::Call,
                    line: range.start_point.row as u32 + 1,
                    col: range.start_point.column as u32,
                });
            }
        }
        _ => {
            extract_py_children(&node, source, file, symbols, relationships, container_stack);
        }
    }
}

fn extract_py_children(
    node: &tree_sitter::Node,
    source: &str,
    file: &str,
    symbols: &mut Vec<Symbol>,
    relationships: &mut Vec<Relationship>,
    container_stack: &mut Vec<String>,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        extract_python_symbols(child, source, file, symbols, relationships, container_stack);
    }
}

fn extract_py_params(node: &tree_sitter::Node, source: &str) -> String {
    node.child_by_field_name("parameters")
        .map(|n| node_text(&n, source).to_string())
        .unwrap_or_else(|| "()".to_string())
}

fn extract_py_doc(text: &str) -> Option<String> {
    let mut lines = text.lines().peekable();
    // Check if starts with triple-quoted string
    while let Some(line) = lines.next() {
        if line.trim().starts_with("\"\"\"") || line.trim().starts_with("'''") {
            let cleaned = line.trim_start_matches('"').trim_start_matches('\'').trim_start_matches('#');
            if !cleaned.is_empty() {
                return Some(cleaned.chars().take(80).collect());
            }
            break;
        }
    }
    None
}

// ─── Go extraction ──────────────────────────────────────────────────────────

fn extract_go_symbols(
    node: tree_sitter::Node,
    source: &str,
    file: &str,
    symbols: &mut Vec<Symbol>,
    relationships: &mut Vec<Relationship>,
    container_stack: &mut Vec<String>,
) {
    let kind = node.kind();

    match kind {
        "function_declaration" | "function_definition" => {
            let name = get_go_fn_name(&node, source);
            let _text = node_text(&node, source);
            let range = node.range();

            if let Some(name) = name {
                let qualified = qualify_name(&name, container_stack);
                let id = format!("{}::{}", file, qualified);
                let is_method = node.children(&mut node.walk()).any(|c| c.kind() == "parameter_list");
                let is_test = name.starts_with("Test") || name.starts_with("Benchmark");
                let is_exported = name.chars().next().map(|c| c.is_uppercase()).unwrap_or(false);

                symbols.push(Symbol {
                    id,
                    name: name.clone(),
                    qualified_name: qualified,
                    kind: if is_method { SymbolKind::Method } else { SymbolKind::Function },
                    file: file.to_string(),
                    start_line: range.start_point.row as u32 + 1,
                    end_line: range.end_point.row as u32 + 1,
                    start_col: range.start_point.column as u32,
                    end_col: range.end_point.column as u32,
                    signature: Some(extract_go_signature(&node, source)),
                    doc: None,
                    language: "Go".to_string(),
                    parent_id: container_stack.last().cloned(),
                    visibility: if is_exported { "exported" } else { "private" }.to_string(),
                    is_test,
                    is_async: false,
                });
            }
        }
        "type_declaration" => {
            let name = get_go_type_name(&node, source);
            let _text = node_text(&node, source);
            let range = node.range();

            if let Some(name) = name {
                let qualified = qualify_name(&name, container_stack);
                let id = format!("{}::{}", file, qualified);
                let is_struct = node_text(&node, source).contains("struct {");
                let kind = if is_struct { SymbolKind::Struct } else { SymbolKind::Interface };
                let is_exported = name.chars().next().map(|c| c.is_uppercase()).unwrap_or(false);
                container_stack.push(id.clone());

                symbols.push(Symbol {
                    id,
                    name,
                    qualified_name: qualified,
                    kind,
                    file: file.to_string(),
                    start_line: range.start_point.row as u32 + 1,
                    end_line: range.end_point.row as u32 + 1,
                    start_col: range.start_point.column as u32,
                    end_col: range.end_point.column as u32,
                    signature: None,
                    doc: None,
                    language: "Go".to_string(),
                    parent_id: container_stack.get(container_stack.len().saturating_sub(2)).cloned(),
                    visibility: if is_exported { "exported" } else { "private" }.to_string(),
                    is_test: false,
                    is_async: false,
                });

                extract_go_children(&node, source, file, symbols, relationships, container_stack);
                container_stack.pop();
            }
        }
        "import_declaration" => {
            let text = node_text(&node, source).trim().to_string();
            let range = node.range();
            let from_id = container_stack.last().cloned().unwrap_or_else(|| file.to_string());
            relationships.push(Relationship {
                from_id,
                from_file: file.to_string(),
                to_id: None,
                to_name: text,
                kind: RelationshipKind::Import,
                line: range.start_point.row as u32 + 1,
                col: range.start_point.column as u32,
            });
        }
        _ => {
            extract_go_children(&node, source, file, symbols, relationships, container_stack);
        }
    }
}

fn extract_go_children(
    node: &tree_sitter::Node,
    source: &str,
    file: &str,
    symbols: &mut Vec<Symbol>,
    relationships: &mut Vec<Relationship>,
    container_stack: &mut Vec<String>,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        extract_go_symbols(child, source, file, symbols, relationships, container_stack);
    }
}

fn get_go_fn_name(node: &tree_sitter::Node, source: &str) -> Option<String> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .find(|c| c.kind() == "identifier")
        .map(|n| node_text(&n, source).to_string())
}

fn get_go_type_name(node: &tree_sitter::Node, source: &str) -> Option<String> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .find(|c| c.kind() == "type_identifier")
        .map(|n| node_text(&n, source).to_string())
}

fn extract_go_signature(node: &tree_sitter::Node, source: &str) -> String {
    let name = get_go_fn_name(node, source).unwrap_or_default();
    let params: String = node.children(&mut node.walk())
        .filter(|c| c.kind() == "parameter_list")
        .map(|c| node_text(&c, source).to_string())
        .collect::<Vec<_>>()
        .join(", ");

    let result = node.children(&mut node.walk())
        .find(|c| c.kind() == "result")
        .map(|c| format!(" -> {}", node_text(&c, source).trim()))
        .unwrap_or_default();

    format!("func {}({}){}", name, params, result)
}

// ─── Helpers ─────────────────────────────────────────────────────────────────

fn qualify_name(name: &str, container_stack: &[String]) -> String {
    if container_stack.is_empty() {
        name.to_string()
    } else {
        let parent = container_stack.last().unwrap();
        let short = parent.rsplit("::").next().unwrap_or(parent.as_str());
        format!("{}::{}", short, name)
    }
}

/// Build a call graph from relationships.
pub fn build_call_graph(relationships: &[Relationship]) -> HashMap<String, Vec<String>> {
    let mut graph: HashMap<String, Vec<String>> = HashMap::new();
    for rel in relationships.iter().filter(|r| r.kind == RelationshipKind::Call) {
        graph.entry(rel.from_id.clone())
            .or_default()
            .push(rel.to_name.clone());
    }
    graph
}
