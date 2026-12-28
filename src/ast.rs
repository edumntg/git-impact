use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tree_sitter::{Language, Node, Parser};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Rust = 0,
    Python = 1,
    JavaScript = 2,
    TypeScript = 3,
    Tsx = 4,
    Go = 5,
}

impl Lang {
    #[inline]
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("rs") {
            Some(Self::Rust)
        } else if ext.eq_ignore_ascii_case("py") {
            Some(Self::Python)
        } else if ext.eq_ignore_ascii_case("js")
            || ext.eq_ignore_ascii_case("jsx")
            || ext.eq_ignore_ascii_case("mjs")
            || ext.eq_ignore_ascii_case("cjs")
        {
            Some(Self::JavaScript)
        } else if ext.eq_ignore_ascii_case("ts")
            || ext.eq_ignore_ascii_case("mts")
            || ext.eq_ignore_ascii_case("cts")
        {
            Some(Self::TypeScript)
        } else if ext.eq_ignore_ascii_case("tsx") {
            Some(Self::Tsx)
        } else if ext.eq_ignore_ascii_case("go") {
            Some(Self::Go)
        } else {
            None
        }
    }

    #[inline]
    pub fn ts_language(self) -> Language {
        match self {
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::Go => tree_sitter_go::LANGUAGE.into(),
        }
    }

    pub fn new_parser(self) -> Result<Parser> {
        let mut p = Parser::new();
        p.set_language(&self.ts_language())
            .map_err(|e| anyhow!("parser init failed: {}", e))?;
        Ok(p)
    }

    #[inline]
    fn sep(self) -> &'static str {
        match self {
            Self::Rust => "::",
            _ => ".",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SymbolDef {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub signature: String,
    pub body: String,
    pub start_line: usize,
    pub end_line: usize,
}

pub fn extract_flat_symbols(lang: Lang, source: &str) -> Result<Vec<SymbolDef>> {
    let tree = crate::skeleton::parse_skeleton(lang, source)?;
    let mut out = Vec::with_capacity(16);
    walk(lang, tree.root_node(), source, None, &mut out);
    Ok(out)
}

pub fn find_symbol<'a>(syms: &'a [SymbolDef], query: &str) -> Result<&'a SymbolDef> {
    let norm = query.replace("::", ".");
    if let Some(s) = syms
        .iter()
        .find(|s| s.id == query || s.id.replace("::", ".") == norm)
    {
        return Ok(s);
    }
    let matches: Vec<&SymbolDef> = syms.iter().filter(|s| s.name == query).collect();
    if matches.len() == 1 {
        return Ok(matches[0]);
    }
    if matches.len() > 1 {
        let ids: Vec<&str> = matches.iter().map(|s| s.id.as_str()).collect();
        bail!("Ambiguous symbol '{}'. Matches: {}", query, ids.join(", "));
    }
    let avail: Vec<&str> = syms.iter().take(12).map(|s| s.id.as_str()).collect();
    bail!("Symbol '{}' not found. Available: [{}]", query, avail.join(", "));
}

#[inline]
fn text<'a>(n: Node, src: &'a str) -> &'a str {
    &src[n.start_byte()..n.end_byte()]
}

fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

fn sig_of(n: Node, src: &str, body_field: Option<&str>) -> String {
    let raw = body_field
        .and_then(|f| n.child_by_field_name(f))
        .map(|b| &src[n.start_byte()..b.start_byte()])
        .unwrap_or_else(|| text(n, src).lines().next().unwrap_or(""));
    let mut out = collapse(raw);
    while out.ends_with('{') || out.ends_with(':') || out.ends_with(' ') {
        out.pop();
    }
    out
}

#[inline]
fn qualify(lang: Lang, parent: Option<&str>, name: &str) -> String {
    match parent {
        Some(p) => {
            let sep = lang.sep();
            let mut s = String::with_capacity(p.len() + sep.len() + name.len());
            s.push_str(p);
            s.push_str(sep);
            s.push_str(name);
            s
        }
        None => name.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn push_sym(
    lang: Lang,
    n: Node,
    src: &str,
    parent: Option<&str>,
    name: String,
    kind: &str,
    body_field: Option<&str>,
    out: &mut Vec<SymbolDef>,
) -> String {
    let id = qualify(lang, parent, &name);
    out.push(SymbolDef {
        id: id.clone(),
        name,
        kind: kind.to_string(),
        signature: sig_of(n, src, body_field),
        body: text(n, src).to_string(),
        start_line: n.start_position().row + 1,
        end_line: n.end_position().row + 1,
    });
    id
}

fn walk(lang: Lang, node: Node, src: &str, parent: Option<&str>, out: &mut Vec<SymbolDef>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match lang {
            Lang::Rust => match child.kind() {
                "function_item" => {
                    if let Some(n) = child.child_by_field_name("name") {
                        let k = if parent.is_some() { "method" } else { "fn" };
                        push_sym(lang, child, src, parent, text(n, src).into(), k, Some("body"), out);
                    }
                }
                "struct_item" | "enum_item" | "trait_item" | "type_item" | "const_item" => {
                    if let Some(n) = child.child_by_field_name("name") {
                        let k = child.kind().trim_end_matches("_item");
                        let id = push_sym(lang, child, src, parent, text(n, src).into(), k, Some("body"), out);
                        if child.kind() == "trait_item" {
                            if let Some(b) = child.child_by_field_name("body") {
                                walk(lang, b, src, Some(&id), out);
                            }
                        }
                    }
                }
                "impl_item" => {
                    let ty = child
                        .child_by_field_name("type")
                        .map(|n| collapse(text(n, src)))
                        .unwrap_or_else(|| "impl".into());
                    let p = qualify(lang, parent, &ty);
                    if let Some(b) = child.child_by_field_name("body") {
                        walk(lang, b, src, Some(&p), out);
                    }
                }
                "mod_item" => {
                    if let Some(n) = child.child_by_field_name("name") {
                        let id = push_sym(lang, child, src, parent, text(n, src).into(), "mod", Some("body"), out);
                        if let Some(b) = child.child_by_field_name("body") {
                            walk(lang, b, src, Some(&id), out);
                        }
                    }
                }
                _ => {}
            },
            Lang::Python => match child.kind() {
                "decorated_definition" => {
                    if let Some(def) = child.child_by_field_name("definition") {
                        walk_python_single(def, src, parent, out);
                    }
                }
                _ => walk_python_single(child, src, parent, out),
            },
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => {
                walk_js_ts_single(lang, child, src, parent, out);
            }
            Lang::Go => match child.kind() {
                "function_declaration" => {
                    if let Some(n) = child.child_by_field_name("name") {
                        push_sym(lang, child, src, parent, text(n, src).into(), "fn", Some("body"), out);
                    }
                }
                "method_declaration" => {
                    if let Some(n) = child.child_by_field_name("name") {
                        let recv = child.child_by_field_name("receiver").map(|r| {
                            text(r, src)
                                .trim_matches(|c| c == '(' || c == ')' || c == ' ')
                                .split_whitespace()
                                .last()
                                .unwrap_or("")
                                .trim_start_matches('*')
                                .to_string()
                        });
                        push_sym(
                            lang,
                            child,
                            src,
                            recv.as_deref().filter(|s| !s.is_empty()).or(parent),
                            text(n, src).into(),
                            "method",
                            Some("body"),
                            out,
                        );
                    }
                }
                "type_declaration" => {
                    let mut c2 = child.walk();
                    for spec in child.children(&mut c2) {
                        if spec.kind() == "type_spec" {
                            if let Some(n) = spec.child_by_field_name("name") {
                                push_sym(lang, child, src, parent, text(n, src).into(), "type", None, out);
                            }
                        }
                    }
                }
                _ => {}
            },
        }
    }
}

fn walk_python_single(node: Node, src: &str, parent: Option<&str>, out: &mut Vec<SymbolDef>) {
    match node.kind() {
        "function_definition" => {
            if let Some(n) = node.child_by_field_name("name") {
                let k = if parent.is_some() { "method" } else { "fn" };
                push_sym(Lang::Python, node, src, parent, text(n, src).into(), k, Some("body"), out);
            }
        }
        "class_definition" => {
            if let Some(n) = node.child_by_field_name("name") {
                let id = push_sym(Lang::Python, node, src, parent, text(n, src).into(), "class", Some("body"), out);
                if let Some(b) = node.child_by_field_name("body") {
                    walk(Lang::Python, b, src, Some(&id), out);
                }
            }
        }
        _ => {}
    }
}

fn walk_js_ts_single(
    lang: Lang,
    node: Node,
    src: &str,
    parent: Option<&str>,
    out: &mut Vec<SymbolDef>,
) {
    match node.kind() {
        "lexical_declaration" | "variable_declaration" => {
            let mut c = node.walk();
            for decl in node
                .named_children(&mut c)
                .filter(|n| n.kind() == "variable_declarator")
            {
                if let Some(name) = decl
                    .child_by_field_name("name")
                    .filter(|n| n.kind() == "identifier")
                {
                    let is_fn = decl.child_by_field_name("value").is_some_and(|v| {
                        matches!(v.kind(), "arrow_function" | "function_expression")
                    });
                    push_sym(
                        lang,
                        decl,
                        src,
                        parent,
                        text(name, src).into(),
                        if is_fn { "fn" } else { "variable" },
                        Some("value"),
                        out,
                    );
                }
            }
        }
        "export_statement" => {
            let mut c = node.walk();
            for ch in node.children(&mut c) {
                walk_js_ts_single(lang, ch, src, parent, out);
            }
        }
        "function_declaration" => {
            if let Some(n) = node.child_by_field_name("name") {
                push_sym(lang, node, src, parent, text(n, src).into(), "fn", Some("body"), out);
            }
        }
        "class_declaration" => {
            if let Some(n) = node.child_by_field_name("name") {
                let id = push_sym(lang, node, src, parent, text(n, src).into(), "class", Some("body"), out);
                if let Some(b) = node.child_by_field_name("body") {
                    walk(lang, b, src, Some(&id), out);
                }
            }
        }
        "method_definition" => {
            if let Some(n) = node.child_by_field_name("name") {
                push_sym(lang, node, src, parent, text(n, src).into(), "method", Some("body"), out);
            }
        }
        "interface_declaration" | "type_alias_declaration" => {
            if let Some(n) = node.child_by_field_name("name") {
                push_sym(lang, node, src, parent, text(n, src).into(), "type", Some("body"), out);
            }
        }
        _ => {}
    }
}
