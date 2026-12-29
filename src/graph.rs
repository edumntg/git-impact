//! Deterministic reverse dependency traversal. Imported bindings and local
//! callers are separate edges. Only module crossings consume the depth budget.
mod bindings;
mod cache;
mod receiver;
mod suggestions;
use self::bindings::{
    commonjs::{REQUIRE, VALUE},
    Unit,
};
use crate::ast::Lang;
use crate::impact::{ImpactedFile, SymbolChange, TestSuggestion};
use anyhow::{Context, Result};
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component, Path};

type Key = (String, String);
type Units = BTreeMap<String, Unit>;
type GoPackages<'a> = BTreeMap<(&'a Path, &'a str), BTreeMap<&'a str, Vec<&'a str>>>;

fn normalize(parent: &Path, relative: &str) -> Option<String> {
    let mut path = parent.to_owned();
    for part in Path::new(relative).components() {
        match part {
            Component::Normal(s) => path.push(s),
            Component::ParentDir => {
                if !path.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(path.to_string_lossy().replace('\\', "/"))
}

fn module(file: &str, raw: &str, units: &Units, go_module: &str) -> Vec<String> {
    if raw.is_empty() {
        return vec![file.into()];
    }
    let parent = Path::new(file).parent().unwrap();
    let lang = Lang::from_path(Path::new(file)).unwrap();
    let mut paths = Vec::new();
    match lang {
        Lang::Python => {
            let rest = raw.trim_start_matches('.');
            let dots = raw.len() - rest.len();
            let stem = rest.replace('.', "/");
            let mut bases = Vec::new();
            if dots > 0 {
                if let Some(p) = normalize(parent, &format!("{}{}", "../".repeat(dots - 1), stem)) {
                    bases.push(p);
                }
            } else {
                bases.push(stem.clone());
                bases.push(format!("src/{stem}"));
                bases.push(format!("Lib/{stem}"));
                if let Some(p) = normalize(parent, &stem) {
                    bases.push(p);
                }
            }
            for base in bases {
                paths.push(format!("{base}.py"));
                paths.push(format!("{base}/__init__.py"));
            }
        }
        Lang::Rust => {
            let base = file
                .rsplit_once("src/")
                .map(|(prefix, _)| format!("{prefix}src/"))
                .unwrap_or_else(|| {
                    if units.contains_key("src/lib.rs") {
                        "src/".to_owned()
                    } else {
                        String::new()
                    }
                });
            let stem = raw.replace("::", "/");
            let mut local = parent.to_path_buf();
            if !matches!(
                file.rsplit('/').next(),
                Some("lib.rs" | "main.rs" | "mod.rs")
            ) {
                local.push(Path::new(file).file_stem().unwrap());
            }
            if stem == "crate" {
                paths.extend([format!("{base}lib.rs"), format!("{base}main.rs")]);
            }
            let path = if let Some(s) = stem.strip_prefix("crate/") {
                format!("{base}{s}")
            } else if stem.starts_with("super/") || stem.starts_with("self/") {
                let Some(s) = normalize(
                    &local,
                    &stem.replace("super/", "../").replace("self/", "./"),
                ) else {
                    return vec![];
                };
                s
            } else {
                format!("{base}{stem}")
            };
            paths.extend([format!("{path}.rs"), format!("{path}/mod.rs")]);
            if let Some(s) = normalize(parent, &stem) {
                paths.extend([format!("{s}.rs"), format!("{s}/mod.rs")]);
            }
        }
        Lang::Go => {
            if go_module.is_empty() {
                return Vec::new();
            }
            let Some(suffix) = raw.strip_prefix(go_module) else {
                return Vec::new();
            };
            if !suffix.is_empty() && !suffix.starts_with('/') {
                return Vec::new();
            }
            let dir = Path::new(suffix.trim_start_matches('/'));
            return units
                .keys()
                .filter(|s| {
                    s.ends_with(".go")
                        && !s.ends_with("_test.go")
                        && Path::new(s).parent() == Some(dir)
                })
                .cloned()
                .collect();
        }
        _ => {
            if !raw.starts_with('.') {
                return vec![];
            }
            let Some(stem) = normalize(parent, raw) else {
                return Vec::new();
            };
            paths.push(stem.clone());
            if let Some(base) = stem.strip_suffix(".mjs") {
                paths.push(format!("{base}.mts"));
            }
            if let Some(base) = stem.strip_suffix(".cjs") {
                paths.push(format!("{base}.cts"));
            }
            let base = stem.strip_suffix(".js").unwrap_or(&stem);
            for ext in ["ts", "tsx", "js", "jsx", "mjs", "mts", "cjs", "cts"] {
                paths.push(format!("{base}.{ext}"));
                paths.push(format!("{base}/index.{ext}"));
            }
        }
    }
    paths
        .into_iter()
        .find(|p| units.contains_key(p))
        .into_iter()
        .collect()
}

#[derive(Default)]
struct Graph {
    edges: BTreeMap<Key, Vec<(Key, usize)>>,
    stars: BTreeMap<String, Vec<(String, usize)>>,
}

impl Graph {
    fn connect(&mut self, from: &str, name: &str, to: &str, owner: &str, line: usize) {
        let key = (from.into(), name.into());
        let consumer = (to.into(), owner.into());
        if key != consumer {
            self.edges.entry(key).or_default().push((consumer, line));
        }
    }

    fn index(&mut self, file: &str, units: &Units, go_module: &str, packages: &GoPackages) {
        let unit = &units[file];
        let mut namespaces = BTreeMap::new();
        let mut bound = unit.definitions.clone();
        for b in &unit.imports {
            let mut sources = module(file, &b.module, units, go_module);
            let mut namespace = b.remote.is_empty() || b.remote == REQUIRE;
            if b.remote == REQUIRE && unit.value_reads.contains(&b.local) {
                // Passing the entire export to another function (e.g. ESLint RuleTester)
                // is distinct from reading a single property off a namespace.
                for source in &sources {
                    self.connect(source, VALUE, file, &b.local, b.line);
                }
            }
            if file.ends_with(".py") && !namespace && b.remote != "*" {
                let sub = if b.module.ends_with('.') {
                    format!("{}{}", b.module, b.remote)
                } else {
                    format!("{}.{}", b.module, b.remote)
                };
                let child = module(file, &sub, units, go_module);
                if !child.is_empty() {
                    sources = child;
                    namespace = true;
                }
            }
            if file.ends_with(".rs") && !namespace && b.remote != "*" {
                let child = module(
                    file,
                    &format!("{}::{}", b.module, b.remote),
                    units,
                    go_module,
                );
                if !child.is_empty() {
                    namespaces.insert(b.local.as_str(), child);
                }
            }
            if namespace {
                if !sources.is_empty() {
                    namespaces.insert(b.local.as_str(), sources);
                }
                continue;
            }
            if b.remote == "*" {
                for source in sources {
                    self.stars
                        .entry(source)
                        .or_default()
                        .push((file.into(), b.line));
                }
                continue;
            }
            bound.insert(b.local.clone());
            if sources.is_empty() {
                self.connect("", &b.remote, file, &b.local, b.line);
            }
            for source in sources {
                let name = if b.remote == "default" {
                    units[&source].default.as_deref().unwrap_or("default")
                } else {
                    &b.remote
                };
                self.connect(&source, name, file, &b.local, b.line);
            }
        }
        // Go package members are shared across files even without an import.
        let siblings = unit.package.as_ref().and_then(|package| {
            packages.get(&(Path::new(file).parent().unwrap(), package.as_str()))
        });
        for r in &unit.refs {
            if !r.qualifier.is_empty() && !file.ends_with(".rs") {
                let receiver = if !r.constructed.is_empty() {
                    r.constructed.as_str()
                } else if file.ends_with(".py") {
                    r.qualifier.strip_suffix("()").unwrap_or(&r.qualifier)
                } else {
                    &r.qualifier
                };
                let implicit = if file.ends_with(".py") {
                    matches!(receiver, "self" | "cls")
                } else {
                    receiver == "this"
                };
                if implicit {
                    if let Some((class, _)) = r.owner.rsplit_once('.') {
                        self.connect(file, &format!("{class}.{}", r.name), file, &r.owner, r.line);
                        continue;
                    }
                }
                let id = format!("{receiver}.{}", r.name);
                if file.ends_with(".go") {
                    if !r.constructed.is_empty() {
                        if let Some(paths) = siblings.and_then(|members| members.get(id.as_str())) {
                            for path in paths {
                                self.connect(path, &id, file, &r.owner, r.line);
                            }
                        }
                    }
                } else if unit.methods.contains(&id) {
                    self.connect(file, &id, file, &r.owner, r.line);
                    continue;
                }
                if let Some((ns, class)) = receiver.rsplit_once('.') {
                    if let Some(sources) = namespaces.get(ns) {
                        for source in sources {
                            let method = format!("{class}.{}", r.name);
                            if units[source].methods.contains(&method) {
                                self.connect(source, &method, file, &r.owner, r.line);
                            }
                        }
                    }
                }
                for binding in unit
                    .imports
                    .iter()
                    .filter(|b| !b.remote.is_empty() && b.local == receiver)
                {
                    for source in module(file, &binding.module, units, go_module) {
                        if binding.remote == "default" {
                            if let Some(local) = units[&source].default_members.get(&r.name) {
                                self.connect(&source, local, file, &r.owner, r.line);
                                continue;
                            }
                        }
                        let class = if binding.remote == "default" || binding.remote == REQUIRE {
                            units[&source].default.as_deref().unwrap_or("default")
                        } else {
                            &binding.remote
                        };
                        let method = format!("{class}.{}", r.name);
                        if units[&source].methods.contains(&method) {
                            self.connect(&source, &method, file, &r.owner, r.line);
                        }
                    }
                }
            }
            if r.qualifier.is_empty() {
                if let Some(sources) = siblings.and_then(|members| members.get(r.name.as_str())) {
                    for source in sources {
                        if *source != file
                            && (file.ends_with("_test.go") || !source.ends_with("_test.go"))
                        {
                            bound.insert(r.name.clone());
                            self.connect(source, &r.name, file, &r.owner, r.line);
                        }
                    }
                }
            }
            if !r.qualifier.is_empty() {
                if let Some(sources) = namespaces.get(r.qualifier.as_str()) {
                    for source in sources {
                        self.connect(source, &r.name, file, &r.owner, r.line);
                    }
                    continue;
                }
                if file.ends_with(".rs") {
                    let paths = module(file, &r.qualifier, units, go_module);
                    if !paths.is_empty() {
                        for source in paths {
                            self.connect(&source, &r.name, file, &r.owner, r.line);
                        }
                        continue;
                    }
                }
            }
            if r.qualifier.is_empty() {
                self.connect(file, &r.name, file, &r.owner, r.line);
            }
            if !bound.contains(&r.name) {
                self.connect("", &r.name, file, &r.owner, r.line);
            }
        }
    }
}

#[derive(Default)]
struct Hit {
    names: BTreeSet<String>,
    bindings: BTreeSet<String>,
    lines: BTreeSet<usize>,
    best: Option<(bool, usize, Vec<String>)>,
}

// Resolve the root library without running build scripts or reading metadata
// from a different checkout when the caller selected a historical snapshot.
fn library_name(manifest: &str) -> Option<String> {
    let manifest = manifest.parse::<toml::Table>().ok()?;
    let name = |section: &str| manifest.get(section)?.get("name")?.as_str();
    Some(name("lib").or_else(|| name("package"))?.replace('-', "_"))
}

// Follow local callers before filtering one-hop Python consumers. For
// example, a change to quote_plus also reaches users of urlencode.
fn local_names(root: &Unit, symbol: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::from([symbol.to_owned()]);
    if !symbol.contains('.') {
        names.extend(
            root.methods
                .iter()
                .filter(|s| s.rsplit_once('.').is_some_and(|(_, m)| m == symbol))
                .cloned(),
        );
    }
    loop {
        let count = names.len();
        for r in &root.refs {
            let owned = r.owner.rsplit_once('.').is_some_and(|(class, _)| {
                matches!(r.qualifier.as_str(), "self" | "cls")
                    && names.contains(&format!("{class}.{}", r.name))
            });
            if !r.owner.is_empty() && (owned || (r.qualifier.is_empty() && names.contains(&r.name)))
            {
                names.insert(r.owner.clone());
            }
        }
        if count == names.len() {
            return names;
        }
    }
}

pub(crate) fn trace(
    repo: &Path,
    files: Vec<(String, String)>,
    changes: &[SymbolChange],
    max_depth: usize,
    resolved_only: bool,
) -> Result<(Vec<ImpactedFile>, Vec<TestSuggestion>)> {
    let go_module = files
        .iter()
        .find(|(name, _)| name == "go.mod")
        .and_then(|(_, s)| {
            s.lines()
                .find_map(|line| line.trim().strip_prefix("module "))
        })
        .unwrap_or("")
        .trim()
        .to_owned();
    let library = files
        .iter()
        .find(|(p, _)| p == "Cargo.toml")
        .and_then(|(_, src)| library_name(src));
    let cache = cache::Cache::new(repo);
    // An explicit, one-hop Python import must mention the target module.
    // Keep all paths for resolution precedence, including shadowing modules.
    // For package initializers relative imports may omit the name entirely.
    let direct = changes
        .first()
        .filter(|c| {
            changes.len() == 1
                && resolved_only
                && max_depth == 1
                && c.change == "queried"
                && c.file.ends_with(".py")
                && !c.file.ends_with("__init__.py")
        })
        .and_then(|c| Some((c.file.as_str(), Path::new(&c.file).file_stem()?.to_str()?)));
    let root = direct
        .and_then(|(file, _)| files.iter().find(|(p, _)| p == file))
        .map(|(file, src)| cache.parse(file, src, Lang::Python))
        .transpose()?;
    let names = root
        .as_ref()
        .map(|unit| local_names(unit, &changes[0].id.replace("::", ".")));
    let mut units: Units = files
        .par_iter()
        .map(|(p, s)| (p.clone(), s.as_str()))
        .filter(|(p, _)| p != "go.mod" && p != "Cargo.toml")
        .map(|(file, source)| {
            let lang = Lang::from_path(Path::new(&file)).context("Unsupported source")?;
            if let Some((target, stem)) = direct {
                let candidate = match lang {
                    Lang::Python => {
                        source.contains("import")
                            && source.contains(stem)
                            && (names.as_ref().is_some_and(|names| {
                                names
                                    .iter()
                                    .any(|n| source.contains(n.split('.').next().unwrap()))
                            }) || source.split("import").skip(1).any(|s| {
                                s.trim_start_matches(|c: char| c.is_whitespace() || c == '\\')
                                    .starts_with('*')
                            }))
                    }
                    Lang::Go | Lang::Rust => false,
                    _ => source.contains(".py"),
                };
                if file == target || !candidate {
                    return Ok((file, Unit::default()));
                }
            }
            let mut unit = cache.parse(&file, source, lang)?;
            if lang == Lang::Rust {
                if let Some(name) = &library {
                    for path in unit
                        .imports
                        .iter_mut()
                        .map(|b| &mut b.module)
                        .chain(unit.refs.iter_mut().map(|r| &mut r.qualifier))
                    {
                        if path == name
                            || path.strip_prefix(name).is_some_and(|s| s.starts_with("::"))
                        {
                            path.replace_range(..name.len(), "crate");
                        }
                    }
                }
            }
            Ok((file, unit))
        })
        .collect::<Result<_>>()?;
    if let (Some((file, _)), Some(unit)) = (direct, root) {
        units.insert(file.to_owned(), unit);
    }
    // Leave deleted modules in the resolver so surviving importers are visible.
    for change in changes {
        if change.file != "<query>" {
            anyhow::ensure!(
                change.change != "queried" || units.contains_key(&change.file),
                "Source path missing from selected snapshot: {}",
                change.file
            );
            units.entry(change.file.clone()).or_default();
        }
        if let Some(old) = &change.moved_from {
            units.entry(old.clone()).or_default();
        }
    }
    let mut graph = Graph::default();
    let mut packages = GoPackages::new();
    for (path, unit) in &units {
        if let Some(package) = &unit.package {
            let members = packages
                .entry((Path::new(path).parent().unwrap(), package))
                .or_default();
            for name in unit.definitions.iter().chain(&unit.methods) {
                members.entry(name).or_default().push(path);
            }
        }
    }
    for file in units.keys() {
        graph.index(file, &units, &go_module, &packages);
    }
    let mut hits: BTreeMap<String, Hit> = BTreeMap::new();
    for change in changes {
        let name = &change.name;
        let mut queue = VecDeque::new();
        let mut roots = BTreeSet::new();
        if change.file == "<query>" {
            for (file, unit) in &units {
                if unit.definitions.contains(name) {
                    roots.insert(file.clone());
                }
            }
        } else {
            roots.insert(change.file.clone());
            roots.extend(change.moved_from.iter().cloned());
        }
        for f in &roots {
            let id = change.id.replace("::", ".");
            if !f.ends_with(".rs") && id.contains('.') {
                queue.push_back(((f.clone(), id), vec![f.clone()], false));
            } else {
                queue.push_back(((f.clone(), name.clone()), vec![f.clone()], false));
                for method in &units[f].methods {
                    if method.rsplit_once('.').is_some_and(|(_, m)| m == name) {
                        queue.push_back(((f.clone(), method.clone()), vec![f.clone()], false));
                    }
                }
            }
        }
        if !resolved_only {
            queue.push_back((
                (String::new(), name.clone()),
                vec!["<reference>".into()],
                true,
            ));
        }
        let mut seen = BTreeMap::new();
        while let Some((key, path, guessed)) = queue.pop_front() {
            if key.1.is_empty() {
                continue;
            }
            let score = (guessed, path.len());
            if seen.get(&key).is_some_and(|old| *old <= score) {
                continue;
            }
            seen.insert(key.clone(), score);
            let direct = graph.edges.get(&key).into_iter().flatten().cloned();
            let stars = graph
                .stars
                .get(&key.0)
                .into_iter()
                .flatten()
                .map(|(f, l)| ((f.clone(), key.1.clone()), *l));
            for (next, line) in direct.chain(stars) {
                let cross = next.0 != key.0;
                let mut chain = path.clone();
                if cross {
                    chain.push(next.0.clone());
                }
                let depth = chain.len() - 1;
                if depth > max_depth {
                    continue;
                }
                if depth > 0 && (!roots.contains(&next.0) || units[&next.0].test) {
                    let hit = hits.entry(next.0.clone()).or_default();
                    if depth == 1 && cross && !guessed {
                        hit.bindings.insert(if key.1 == VALUE {
                            "module.exports".into()
                        } else {
                            key.1.clone()
                        });
                    }
                    hit.names.insert(name.clone());
                    hit.lines.insert(line);
                    let rank = (guessed, depth, chain.clone());
                    if hit.best.as_ref().is_none_or(|best| rank < *best) {
                        hit.best = Some(rank);
                    }
                }
                // Avoid amplifying ambiguous matches across unrelated modules.
                if !guessed {
                    if cross {
                        queue.push_back((next, chain, false));
                    } else {
                        queue.push_front((next, chain, false));
                    }
                }
            }
        }
    }
    let suggested = if !hits.keys().any(|p| units[p].test) {
        suggestions::expand(&files, changes, &units)
    } else {
        Vec::new()
    };
    let impacted = hits
        .into_iter()
        .map(|(file, hit)| {
            let (guessed, depth, via) = hit.best.unwrap();
            ImpactedFile {
                is_test: units[&file].test,
                file,
                depth,
                via,
                evidence: if guessed { "reference" } else { "import" }.into(),
                referenced_symbols: hit.names.into_iter().collect(),
                imported_symbols: hit.bindings.into_iter().collect(),
                match_lines: hit.lines.into_iter().take(10).collect(),
            }
        })
        .collect();
    Ok((impacted, suggested))
}
