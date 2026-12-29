//! Literal CommonJS imports and exports. No resolution by executing user code.
use super::{field, text, unquote, Unit};
use tree_sitter::Node;

// Internal keys cannot collide with a JavaScript identifier.
pub(in crate::graph) const REQUIRE: &str = "<require>";
pub(in crate::graph) const VALUE: &str = "<module.exports>";

fn require<'a>(call: Node, src: &'a str) -> Option<&'a str> {
    if call.kind() != "call_expression" || field(call, "function", src) != "require" {
        return None;
    }
    let args = call.child_by_field_name("arguments")?;
    let arg = args.named_child(0)?;
    if args.named_child_count() != 1 || arg.kind() != "string" {
        return None;
    }
    let path = unquote(text(arg, src));
    path.starts_with('.').then_some(path)
}

fn member<'a>(n: Node, src: &'a str) -> Option<(&'a str, &'a str)> {
    if n.kind() != "member_expression" {
        return None;
    }
    let module = require(n.child_by_field_name("object")?, src)?;
    Some((module, field(n, "property", src)))
}

fn whole(n: Node, src: &str) -> bool {
    n.kind() == "member_expression"
        && field(n, "object", src) == "module"
        && field(n, "property", src) == "exports"
}

impl Unit {
    pub(super) fn commonjs(&mut self, n: Node, src: &str) -> Option<()> {
        let value = n.child_by_field_name("value")?;
        let name = n.child_by_field_name("name")?;
        if let Some((module, prop)) = member(value, src) {
            if name.kind() != "identifier" {
                return None;
            }
            self.bind(module, prop, text(name, src), name);
            return Some(());
        }
        let module = require(value, src)?;
        match name.kind() {
            "identifier" => self.bind(module, REQUIRE, text(name, src), name),
            "object_pattern" => {
                let mut cursor = name.walk();
                for item in name.named_children(&mut cursor) {
                    match item.kind() {
                        "shorthand_property_identifier_pattern" => {
                            self.bind(module, text(item, src), "", item)
                        }
                        "pair_pattern" => self.bind(
                            module,
                            field(item, "key", src),
                            field(item, "value", src),
                            item,
                        ),
                        _ => {}
                    }
                }
            }
            _ => return None,
        }
        Some(())
    }

    pub(super) fn inline_require(&mut self, n: Node, src: &str, owner: &str) -> Option<()> {
        if n.parent().is_some_and(|p| {
            p.kind() == "subscript_expression" && p.child_by_field_name("object") == Some(n)
        }) {
            return None;
        }
        let (module, remote) = if let Some(pair) = member(n, src) {
            pair
        } else {
            (require(n, src)?, VALUE)
        };
        self.bind(
            module,
            remote,
            if owner.is_empty() {
                "<expression>"
            } else {
                owner
            },
            n,
        );
        Some(())
    }

    fn export_field(&mut self, name: &str, value: Node, src: &str) {
        if name.is_empty() {
            return;
        }
        self.bind("", name, VALUE, value);
        if value.kind() == "identifier" {
            self.value_reads.insert(text(value, src).into());
            self.bind("", text(value, src), name, value);
        } else if let Some((module, prop)) = member(value, src) {
            self.bind(module, prop, name, value);
        } else if let Some(module) = require(value, src) {
            self.bind(module, VALUE, name, value);
        } else {
            if matches!(value.kind(), "function_expression" | "class") {
                let id = field(value, "name", src);
                if !id.is_empty() {
                    self.definitions.insert(id.into());
                    self.bind("", id, name, value);
                }
            }
            self.definitions.insert(name.into());
            self.visit(value, None, crate::ast::Lang::JavaScript, src, name);
        }
    }

    pub(super) fn export_assignment(&mut self, n: Node, src: &str) -> Option<()> {
        let left = n.child_by_field_name("left")?;
        let right = n.child_by_field_name("right")?;
        if !whole(left, src) {
            if left.kind() != "member_expression" {
                return None;
            }
            let obj = left.child_by_field_name("object")?;
            if text(obj, src) != "exports" && !whole(obj, src) {
                return None;
            }
            self.export_field(field(left, "property", src), right, src);
        } else if let Some(module) = require(right, src) {
            self.bind(module, "*", "*", right);
        } else if right.kind() == "object" {
            let mut cursor = right.walk();
            for prop in right.named_children(&mut cursor) {
                match prop.kind() {
                    "pair" => {
                        let key = prop.child_by_field_name("key")?;
                        if matches!(key.kind(), "property_identifier" | "string") {
                            self.export_field(
                                unquote(text(key, src)),
                                prop.child_by_field_name("value")?,
                                src,
                            );
                        }
                    }
                    "shorthand_property_identifier" => {
                        self.value_reads.insert(text(prop, src).into());
                        self.bind("", text(prop, src), VALUE, prop);
                    }
                    "method_definition" => self.export_field(field(prop, "name", src), prop, src),
                    _ => {}
                }
            }
        } else {
            if right.kind() == "identifier" {
                self.default = Some(text(right, src).into())
            }
            self.export_field("default", right, src);
        }
        Some(())
    }
}
