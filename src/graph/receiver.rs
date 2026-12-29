//! Recover a receiver only from local syntax. Do not carry bindings across
//! callbacks or blocks. An intervening use can be a rebind, so stop there.
use crate::ast::Lang;
use tree_sitter::Node;

fn ty<'a>(node: Node, lang: Lang, src: &'a str) -> Option<&'a str> {
    let field = match (lang, node.kind()) {
        (Lang::Python, "call") => "function",
        (Lang::JavaScript | Lang::TypeScript | Lang::Tsx, "new_expression") => "constructor",
        (Lang::Go, "composite_literal") => "type",
        (_, "parenthesized_expression") => return ty(node.named_child(0)?, lang, src),
        (Lang::Go, "unary_expression") if src[node.byte_range()].starts_with('&') => {
            return ty(node.named_child(0)?, lang, src)
        }
        _ => return None,
    };
    let name = &src[node.child_by_field_name(field)?.byte_range()];
    if lang == Lang::Python && !name.rsplit('.').next()?.starts_with(char::is_uppercase) {
        return None;
    }
    Some(name)
}

fn assignment(n: Node, lang: Lang) -> Option<(Node, Node)> {
    fn pair<'a>(x: Node<'a>, l: &str, r: &str) -> Option<(Node<'a>, Node<'a>)> {
        Some((x.child_by_field_name(l)?, x.child_by_field_name(r)?))
    }
    match (lang, n.kind()) {
        (Lang::Python, "expression_statement") => {
            let a = n.named_child(0)?;
            if a.kind() != "assignment" {
                return None;
            }
            pair(a, "left", "right")
        }
        (Lang::Go, "short_var_declaration") => {
            let (lhs, rhs) = pair(n, "left", "right")?;
            if lhs.named_child_count() != 1 || rhs.named_child_count() != 1 {
                return None;
            }
            Some((lhs.named_child(0)?, rhs.named_child(0)?))
        }
        (_, "lexical_declaration" | "variable_declaration") if n.named_child_count() == 1 => {
            pair(n.named_child(0)?, "name", "value")
        }
        _ => None,
    }
}

pub(super) fn resolve<'a>(mut node: Node, lang: Lang, src: &'a str) -> Option<&'a str> {
    if let Some(name) = ty(node, lang, src) {
        return Some(name);
    }
    if node.kind() != "identifier" {
        return None;
    }
    let id = &src[node.byte_range()];
    if matches!(id, "self" | "cls" | "this") {
        return None;
    }
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "block" | "statement_list" | "statement_block" | "program" | "module" => break,
            "function_expression"
            | "arrow_function"
            | "lambda"
            | "func_literal"
            | "list_comprehension"
            | "generator_expression" => return None,
            _ => node = parent,
        }
    }
    let mut budget = 16_384usize;
    for _ in 0..64 {
        let Some(prev) = node.prev_named_sibling() else {
            break;
        };
        node = prev;
        budget = budget.checked_sub(node.byte_range().len())?;
        let body = &src[node.byte_range()];
        if !body
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .any(|s| s == id)
        {
            continue;
        }
        let (lhs, rhs) = assignment(node, lang)?;
        return if &src[lhs.byte_range()] == id {
            ty(rhs, lang, src)
        } else {
            None
        };
    }
    if lang == Lang::Go && node.prev_named_sibling().is_none() {
        let mut p = node.parent()?;
        while matches!(p.kind(), "statement_list" | "block") {
            p = p.parent()?
        }
        if p.kind() == "method_declaration" {
            let param = p.child_by_field_name("receiver")?.named_child(0)?;
            if &src[param.child_by_field_name("name")?.byte_range()] == id {
                return Some(
                    src[param.child_by_field_name("type")?.byte_range()].trim_start_matches('*'),
                );
            }
        }
    }
    None
}
