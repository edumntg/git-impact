//! Parse bindings separately from ordinary identifiers so a local alias can
//! carry an upstream symbol through a consumer or an explicit re-export.
#[path = "commonjs.rs"]
pub(super) mod commonjs;
use crate::ast::Lang;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Unit {
    // Required on disk to invalidate pre-CommonJS cache entries, even for empty units.
    pub value_reads: BTreeSet<String>,
    pub definitions: BTreeSet<String>,
    // Required on disk, so older units without qualified owners are cache misses.
    pub methods: BTreeSet<String>,
    pub imports: Vec<Binding>,
    pub refs: Vec<Reference>,
    pub test: bool,
    pub default: Option<String>,
    // Public property -> local binding for an ES default object literal.
    pub default_members: BTreeMap<String, String>,
    pub package: Option<String>,
}
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Binding {
    pub module: String,
    pub remote: String, // empty for namespace bindings
    pub local: String,
    pub line: usize,
}
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Reference {
    pub name: String,
    pub qualifier: String,
    // Required on disk so units cached before receiver tracking become misses.
    pub constructed: String,
    pub owner: String,
    pub line: usize,
}

fn text<'a>(n: Node, src: &'a str) -> &'a str {
    &src[n.byte_range()]
}
fn field<'a>(n: Node, key: &str, src: &'a str) -> &'a str {
    n.child_by_field_name(key)
        .map(|v| text(v, src))
        .unwrap_or("")
}
fn unquote(value: &str) -> &str {
    value.trim_matches(['\'', '"', '\x60'])
}

impl Unit {
    fn bind(&mut self, module: &str, remote: &str, local: &str, node: Node) {
        self.imports.push(Binding {
            module: module.into(),
            remote: remote.into(),
            local: if local.is_empty() {
                remote.into()
            } else {
                local.into()
            },
            line: node.start_position().row + 1,
        });
    }

    fn python(&mut self, n: Node, src: &str) {
        let from = field(n, "module_name", src);
        let mut c = n.walk();
        for item in n.children_by_field_name("name", &mut c) {
            let (name, alias) = if item.kind() == "aliased_import" {
                (field(item, "name", src), field(item, "alias", src))
            } else {
                (text(item, src), "")
            };
            if from.is_empty() {
                self.bind(name, "", if alias.is_empty() { name } else { alias }, item);
            } else {
                self.bind(from, name, alias, item);
            }
        }
        if n.named_child(n.named_child_count().saturating_sub(1))
            .is_some_and(|v| v.kind() == "wildcard_import")
        {
            self.bind(from, "*", "*", n);
        }
    }

    fn default_object(&mut self, object: Node, src: &str) {
        let mut cursor = object.walk();
        for item in object.named_children(&mut cursor) {
            match item.kind() {
                "shorthand_property_identifier" => {
                    let name = text(item, src);
                    self.default_members.insert(name.into(), name.into());
                }
                "method_definition" => {
                    let name = field(item, "name", src);
                    self.default_members.insert(name.into(), name.into());
                }
                "pair" => {
                    let Some(key) = item.child_by_field_name("key") else {
                        continue;
                    };
                    if !matches!(key.kind(), "property_identifier" | "string") {
                        self.default_members.clear();
                        continue;
                    }
                    let name = unquote(text(key, src));
                    self.default_members.remove(name);
                    if let Some(value) = item
                        .child_by_field_name("value")
                        .filter(|v| v.kind() == "identifier")
                    {
                        self.default_members
                            .insert(name.into(), text(value, src).into());
                    }
                }
                // A later spread may overwrite every earlier binding.
                "spread_element" => self.default_members.clear(),
                _ => {}
            }
        }
    }

    fn javascript(&mut self, n: Node, src: &str, module: &str) {
        let mut c = n.walk();
        for item in n.named_children(&mut c) {
            match item.kind() {
                "import_clause" | "named_imports" | "export_clause" => {
                    self.javascript(item, src, module)
                }
                "namespace_import" => {
                    if let Some(id) = item.named_child(0) {
                        self.bind(module, "", text(id, src), id)
                    }
                }
                "import_specifier" | "export_specifier" => self.bind(
                    module,
                    field(item, "name", src),
                    field(item, "alias", src),
                    item,
                ),
                "identifier" if n.kind() == "import_clause" => {
                    self.bind(module, "default", text(item, src), item)
                }
                _ => {}
            }
        }
        if n.kind() == "export_statement" && n.children(&mut n.walk()).any(|v| v.kind() == "*") {
            self.bind(module, "*", "*", n);
        }
    }

    fn rust(&mut self, n: Node, src: &str, prefix: &str) {
        match n.kind() {
            "scoped_use_list" => {
                let path = format!("{prefix}{}::", field(n, "path", src));
                if let Some(list) = n.child_by_field_name("list") {
                    self.rust(list, src, &path)
                }
            }
            "use_list" => {
                let mut c = n.walk();
                for item in n.named_children(&mut c) {
                    self.rust(item, src, prefix)
                }
            }
            _ => {
                let raw = if n.kind() == "use_as_clause" {
                    field(n, "path", src)
                } else {
                    text(n, src)
                };
                let path = format!("{prefix}{raw}");
                if let Some((module, remote)) = path.rsplit_once("::") {
                    self.bind(module, remote, field(n, "alias", src), n);
                }
            }
        }
    }

    fn visit(&mut self, n: Node, kind: Option<&str>, lang: Lang, src: &str, owner: &str) {
        let mut scope = owner;
        let qualified;
        if matches!(lang, Lang::JavaScript | Lang::TypeScript | Lang::Tsx) {
            match n.kind() {
                "variable_declarator" if self.commonjs(n, src).is_some() => return,
                "assignment_expression" if self.export_assignment(n, src).is_some() => return,
                "member_expression" | "call_expression"
                    if self.inline_require(n, src, owner).is_some() =>
                {
                    return
                }
                // A caller receives all methods of an object literal returned by a factory.
                "method_definition"
                    if !owner.is_empty()
                        && n.parent().is_some_and(|p| {
                            p.kind() == "object"
                                && p.parent().is_some_and(|g| g.kind() == "return_statement")
                        }) =>
                {
                    self.bind("", field(n, "name", src), owner, n);
                }
                _ => {}
            }
        }
        self.test |= match (lang, n.kind()) {
            (Lang::Rust, "attribute_item") => {
                text(n, src) == "#[test]" || text(n, src).ends_with("::test]")
            }
            (Lang::Python, "function_definition") => {
                let parent = n.parent().and_then(|p| p.parent());
                field(n, "name", src).starts_with("test_")
                    && (owner.is_empty()
                        || parent.is_some_and(|p| {
                            p.kind() == "class_definition"
                                && field(p, "name", src).starts_with("Test")
                        }))
            }
            (Lang::Go, "function_declaration") => field(n, "name", src).starts_with("Test"),
            _ => false,
        };
        match n.kind() {
            "import_from_statement" | "import_statement" if lang == Lang::Python => {
                return self.python(n, src)
            }
            "import_statement" | "export_statement"
                if n.child_by_field_name("source").is_some()
                    || n.named_child(0)
                        .is_some_and(|x| x.kind() == "export_clause") =>
            {
                return self.javascript(n, src, unquote(field(n, "source", src)));
            }
            "export_statement" if n.children(&mut n.walk()).any(|v| v.kind() == "default") => {
                if let Some(object) = n
                    .child_by_field_name("value")
                    .filter(|v| v.kind() == "object")
                {
                    self.default_object(object, src);
                } else {
                    let name = n
                        .child_by_field_name("declaration")
                        .map(|v| field(v, "name", src))
                        .unwrap_or_else(|| field(n, "value", src));
                    if !name.is_empty() {
                        self.default = Some(name.into());
                    }
                }
            }
            "use_declaration" => {
                if let Some(arg) = n.child_by_field_name("argument") {
                    self.rust(arg, src, "");
                }
                return;
            }
            "import_spec" if lang == Lang::Go => {
                let module = unquote(field(n, "path", src));
                let alias = field(n, "name", src);
                let local = if alias.is_empty() {
                    module.rsplit('/').next().unwrap_or(module)
                } else {
                    alias
                };
                self.bind(module, if local == "." { "*" } else { "" }, local, n);
                return;
            }
            "package_clause" if lang == Lang::Go => {
                self.package = n.named_child(0).map(|x| text(x, src).to_owned());
                return;
            }
            "function_item"
            | "function_definition"
            | "function_declaration"
            | "method_declaration"
            | "method_definition"
            | "class_definition"
            | "class_declaration"
            | "variable_declarator"
            | "struct_item"
            | "trait_item"
            | "type_item"
            | "type_spec"
            | "const_item"
            | "enum_item" => {
                let name = field(n, "name", src);
                // A local variable initializer still contributes to its enclosing caller.
                if !name.is_empty() && (n.kind() != "variable_declarator" || owner.is_empty()) {
                    self.definitions.insert(name.to_owned());
                    let mut parent = n.parent();
                    if parent.is_some_and(|p| p.kind() == "decorated_definition") {
                        parent = parent.and_then(|p| p.parent());
                    }
                    let class = match n.kind() {
                        "function_definition"
                            if lang == Lang::Python
                                && parent
                                    .and_then(|p| p.parent())
                                    .is_some_and(|p| p.kind() == "class_definition") =>
                        {
                            Some(owner)
                        }
                        "method_definition" if parent.is_some_and(|p| p.kind() == "class_body") => {
                            Some(owner)
                        }
                        "method_declaration" if lang == Lang::Go => n
                            .child_by_field_name("receiver")
                            .and_then(|p| p.named_child(0))
                            .map(|v| field(v, "type", src).trim_start_matches('*')),
                        _ => None,
                    };
                    if let Some(class) = class.filter(|c| !c.is_empty()) {
                        qualified = format!("{class}.{name}");
                        self.methods.insert(qualified.clone());
                        scope = &qualified;
                    } else {
                        scope = name;
                    }
                }
            }
            "identifier"
            | "type_identifier"
            | "field_identifier"
            | "property_identifier"
            | "shorthand_property_identifier"
            | "package_identifier" => {
                let Some(parent) = n.parent() else { return };
                let declaration = kind == Some("name")
                    && (parent.kind().ends_with("_definition")
                        || parent.kind().ends_with("_declaration")
                        || parent.kind().ends_with("_item")
                        || matches!(
                            parent.kind(),
                            "variable_declarator" | "function_signature" | "type_spec"
                        ));
                if declaration {
                    return;
                }
                if n.kind() == "identifier"
                    && matches!(lang, Lang::JavaScript | Lang::TypeScript | Lang::Tsx)
                    && !(kind == Some("object")
                        && matches!(parent.kind(), "member_expression" | "subscript_expression"))
                {
                    self.value_reads.insert(text(n, src).into());
                }
                let qualifier = match (parent.kind(), kind) {
                    ("member_expression", Some("property")) | ("attribute", Some("attribute")) => {
                        field(parent, "object", src)
                    }
                    ("selector_expression", Some("field")) => field(parent, "operand", src),
                    ("scoped_identifier" | "scoped_type_identifier", Some("name")) => {
                        field(parent, "path", src)
                    }
                    _ => "",
                };
                let constructed = if qualifier.is_empty() {
                    None
                } else {
                    let obj = match parent.kind() {
                        "selector_expression" => parent.child_by_field_name("operand"),
                        "attribute" | "member_expression" => parent.child_by_field_name("object"),
                        _ => None,
                    };
                    obj.and_then(|obj| super::receiver::resolve(obj, lang, src))
                };
                self.refs.push(Reference {
                    constructed: constructed.unwrap_or_default().into(),
                    name: text(n, src).to_owned(),
                    qualifier: qualifier.into(),
                    owner: owner.into(),
                    line: n.start_position().row + 1,
                });
                return;
            }
            _ => {}
        }
        let mut c = n.walk();
        if c.goto_first_child() {
            loop {
                if c.node().is_named() {
                    self.visit(c.node(), c.field_name(), lang, src, scope);
                }
                if !c.goto_next_sibling() {
                    break;
                }
            }
        }
    }
}

pub(super) fn parse(file: &str, source: &str, lang: Lang) -> Result<Unit> {
    let tree = lang
        .new_parser()?
        .parse(source, None)
        .context("Parser cancelled")?;
    let mut unit = Unit {
        test: crate::impact::is_test_file(file),
        ..Unit::default()
    };
    unit.visit(tree.root_node(), None, lang, source, "");
    // Retain only the whole-value reads that affect require bindings.
    let mut reads = std::mem::take(&mut unit.value_reads);
    for b in &unit.imports {
        if b.remote == commonjs::REQUIRE && reads.remove(&b.local) {
            unit.value_reads.insert(b.local.clone());
        }
    }
    Ok(unit)
}
