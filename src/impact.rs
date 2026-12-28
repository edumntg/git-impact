use crate::ast::{extract_flat_symbols, Lang, SymbolDef};
use crate::git::{batch_read_blobs, changed_files};
use anyhow::Result;
use ignore::{WalkBuilder, WalkState};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolChange {
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_from: Option<String>,
    pub id: String,
    pub name: String,
    pub kind: String,
    pub change: String, // "added" | "removed" | "modified" | "signature_changed" | "moved"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_signature: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_signature: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpactedFile {
    pub file: String,
    pub is_test: bool,
    pub referenced_symbols: Vec<String>,
    pub match_lines: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlastRadiusReport {
    pub repo_root: String,
    pub changed_files_count: usize,
    pub changed_symbols: Vec<SymbolChange>,
    pub impacted_files: Vec<ImpactedFile>,
    pub candidate_tests: Vec<String>,
}

pub fn compute_semantic_diff(
    repo: &Path,
    base: Option<&str>,
    range: Option<&str>,
    staged: bool,
) -> Result<(usize, Vec<SymbolChange>)> {
    let files = changed_files(repo, base, range, staged)?;
    if files.is_empty() {
        return Ok((0, Vec::new()));
    }

    let (old_rev, new_rev_opt): (String, Option<String>) = if let Some(r) = range {
        if let Some((a, b)) = r.split_once("...") {
            (a.to_string(), Some(b.to_string()))
        } else if let Some((a, b)) = r.split_once("..") {
            (a.to_string(), Some(b.to_string()))
        } else {
            (r.to_string(), Some("HEAD".to_string()))
        }
    } else {
        (base.unwrap_or("HEAD").to_string(), None)
    };

    // Filter to supported source files and batch-fetch ALL historical/staged git blobs in ONE process!
    let mut specs_to_fetch = Vec::with_capacity(files.len() * 2);
    for cf in &files {
        if Lang::from_path(Path::new(&cf.path)).is_none() {
            continue;
        }
        if cf.status != "A" {
            let old_p = cf.old_path.as_deref().unwrap_or(&cf.path);
            specs_to_fetch.push(format!("{}:{}", old_rev, old_p));
        }
        if cf.status != "D" {
            if let Some(ref nr) = new_rev_opt {
                specs_to_fetch.push(format!("{}:{}", nr, cf.path));
            } else if staged {
                specs_to_fetch.push(format!(":{}", cf.path));
            }
        }
    }

    let blob_map = batch_read_blobs(repo, &specs_to_fetch)?;

    // Parse all old/new file pairs in parallel across Rayon threads with pooled TSParsers!
    let per_file_changes: Vec<Vec<SymbolChange>> = files
        .par_iter()
        .filter_map(|cf| {
            let lang = Lang::from_path(Path::new(&cf.path))?;
            let old_p = cf.old_path.as_deref().unwrap_or(&cf.path);

            let old_src: Option<String> = if cf.status == "A" {
                None
            } else {
                blob_map.get(&format!("{}:{}", old_rev, old_p)).cloned()
            };

            let new_src: Option<String> = if cf.status == "D" {
                None
            } else if let Some(ref nr) = new_rev_opt {
                blob_map.get(&format!("{}:{}", nr, cf.path)).cloned()
            } else if staged {
                blob_map.get(&format!(":{}", cf.path)).cloned()
            } else {
                fs::read_to_string(repo.join(&cf.path)).ok()
            };

            let old_syms: BTreeMap<String, SymbolDef> = old_src
                .as_deref()
                .and_then(|s| extract_flat_symbols(lang, s).ok())
                .unwrap_or_default()
                .into_iter()
                .map(|s| (s.id.clone(), s))
                .collect();

            let new_syms: BTreeMap<String, SymbolDef> = new_src
                .as_deref()
                .and_then(|s| extract_flat_symbols(lang, s).ok())
                .unwrap_or_default()
                .into_iter()
                .map(|s| (s.id.clone(), s))
                .collect();

            let mut file_changes = Vec::new();
            let moved_from = cf.old_path.clone();

            for (id, ns) in &new_syms {
                match old_syms.get(id) {
                    None => file_changes.push(SymbolChange {
                        file: cf.path.clone(),
                        moved_from: moved_from.clone(),
                        id: id.clone(),
                        name: ns.name.clone(),
                        kind: ns.kind.clone(),
                        change: "added".to_string(),
                        old_signature: None,
                        new_signature: Some(ns.signature.clone()),
                        line: Some(ns.start_line),
                    }),
                    Some(os) if os.body != ns.body => {
                        let change = if os.signature != ns.signature {
                            "signature_changed"
                        } else {
                            "modified"
                        };
                        file_changes.push(SymbolChange {
                            file: cf.path.clone(),
                            moved_from: moved_from.clone(),
                            id: id.clone(),
                            name: ns.name.clone(),
                            kind: ns.kind.clone(),
                            change: change.to_string(),
                            old_signature: Some(os.signature.clone()),
                            new_signature: Some(ns.signature.clone()),
                            line: Some(ns.start_line),
                        });
                    }
                    Some(os) if moved_from.is_some() => {
                        file_changes.push(SymbolChange {
                            file: cf.path.clone(),
                            moved_from: moved_from.clone(),
                            id: id.clone(),
                            name: ns.name.clone(),
                            kind: ns.kind.clone(),
                            change: "moved".to_string(),
                            old_signature: Some(os.signature.clone()),
                            new_signature: Some(ns.signature.clone()),
                            line: Some(ns.start_line),
                        });
                    }
                    _ => {}
                }
            }

            for (id, os) in &old_syms {
                if !new_syms.contains_key(id) {
                    file_changes.push(SymbolChange {
                        file: cf.path.clone(),
                        moved_from: moved_from.clone(),
                        id: id.clone(),
                        name: os.name.clone(),
                        kind: os.kind.clone(),
                        change: "removed".to_string(),
                        old_signature: Some(os.signature.clone()),
                        new_signature: None,
                        line: None,
                    });
                }
            }

            Some(file_changes)
        })
        .collect();

    let changes: Vec<SymbolChange> = per_file_changes.into_iter().flatten().collect();
    Ok((files.len(), changes))
}

pub fn compute_blast_radius(
    repo: &Path,
    base: Option<&str>,
    range: Option<&str>,
    staged: bool,
    explicit_symbols: &[String],
) -> Result<BlastRadiusReport> {
    let (changed_files_count, changed_symbols) = if explicit_symbols.is_empty() {
        compute_semantic_diff(repo, base, range, staged)?
    } else {
        let syms = explicit_symbols
            .iter()
            .map(|s| {
                let short = s
                    .rsplit("::")
                    .next()
                    .unwrap_or(s)
                    .rsplit('.')
                    .next()
                    .unwrap_or(s)
                    .to_string();
                SymbolChange {
                    file: "<query>".to_string(),
                    moved_from: None,
                    id: s.clone(),
                    name: short,
                    kind: "query".to_string(),
                    change: "queried".to_string(),
                    old_signature: None,
                    new_signature: None,
                    line: None,
                }
            })
            .collect();
        (0, syms)
    };

    let mut target_names: HashMap<String, HashSet<String>> = HashMap::new();
    for ch in &changed_symbols {
        if !ch.name.is_empty() {
            target_names
                .entry(ch.name.clone())
                .or_default()
                .insert(ch.file.clone());
        }
    }

    if target_names.is_empty() {
        return Ok(BlastRadiusReport {
            repo_root: repo.display().to_string(),
            changed_files_count,
            changed_symbols,
            impacted_files: Vec::new(),
            candidate_tests: Vec::new(),
        });
    }

    let repo_files = collect_repo_source_files(repo);

    let mut impacted_files: Vec<ImpactedFile> = repo_files
        .par_iter()
        .filter_map(|abs_path| {
            let rel = abs_path
                .strip_prefix(repo)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            let content = fs::read_to_string(abs_path).ok()?;
            let is_test = is_test_file(&rel, &content);

            let lang = Lang::from_path(abs_path)?;
            let (refs, match_lines) =
                scan_file_identifiers(repo, lang, &content, &rel, is_test, &target_names)?;

            if refs.is_empty() {
                return None;
            }
            Some(ImpactedFile {
                file: rel,
                is_test,
                referenced_symbols: refs,
                match_lines,
            })
        })
        .collect();

    impacted_files.sort_unstable_by(|a, b| a.file.cmp(&b.file));

    let candidate_tests: Vec<String> = impacted_files
        .iter()
        .filter(|f| f.is_test)
        .map(|f| f.file.clone())
        .collect();

    Ok(BlastRadiusReport {
        repo_root: repo.display().to_string(),
        changed_files_count,
        changed_symbols,
        impacted_files,
        candidate_tests,
    })
}

// Name-based candidates, not a type checker. Only consider identifier nodes,
// including expressions embedded in interpolated strings and Rust macros.
fn scan_file_identifiers(
    repo: &Path,
    lang: Lang,
    content: &str,
    rel_path: &str,
    is_test: bool,
    targets: &HashMap<String, HashSet<String>>,
) -> Option<(Vec<String>, Vec<usize>)> {
    if targets.len() <= 8 && !targets.keys().any(|name| content.contains(name)) {
        return None;
    }
    let tree = lang.new_parser().ok()?.parse(content, None)?;
    let root = tree.root_node();
    let mut unrelated = HashSet::new();
    if lang == Lang::Python {
        // A top-level "from other import f" binds unqualified f to that module.
        // Keep qualified calls and unresolved imports as candidates.
        let mut cursor = root.walk();
        for stmt in root
            .named_children(&mut cursor)
            .filter(|n| n.kind() == "import_from_statement")
        {
            let Some(module) = stmt.child_by_field_name("module_name") else {
                continue;
            };
            let module = content[module.byte_range()]
                .trim_start_matches('.')
                .replace('.', "/");
            let mut names = stmt.walk();
            for binding in stmt.children_by_field_name("name", &mut names) {
                let name = &content[binding.byte_range()];
                if let Some(files) = targets.get(name) {
                    if unrelated_module(repo, &module, name, files) {
                        unrelated.insert(name);
                    }
                }
            }
        }
    }
    let mut symbols = BTreeSet::new();
    let mut lines = BTreeSet::new();
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if matches!(
            node.kind(),
            "identifier"
                | "type_identifier"
                | "field_identifier"
                | "property_identifier"
                | "shorthand_property_identifier"
                | "package_identifier"
        ) {
            let ident = &content[node.byte_range()];
            if let Some(files) = targets.get(ident) {
                let parent = node.parent()?;
                let declaration = matches!(cursor.field_name(), Some("name" | "declarator"))
                    && (parent.kind().ends_with("_definition")
                        || parent.kind().ends_with("_declaration")
                        || parent.kind().ends_with("_item")
                        || matches!(parent.kind(), "variable_declarator" | "function_signature"));
                let shadowed = unrelated.contains(ident) && parent.kind() != "attribute";
                if !declaration && !shadowed && (is_test || !files.contains(rel_path)) {
                    symbols.insert(ident.to_string());
                    if lines.len() < 10 {
                        lines.insert(node.start_position().row + 1);
                    }
                }
            }
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Some((symbols.into_iter().collect(), lines.into_iter().collect()));
            }
        }
    }
}

fn unrelated_module(repo: &Path, module: &str, name: &str, files: &HashSet<String>) -> bool {
    if module.is_empty() {
        return false;
    }
    let file = format!("{module}.py");
    let init = format!("{module}/__init__.py");
    // Only suppress an import when another local module actually defines
    // that name. An unknown module may be a re-export of the edited symbol.
    let defines_name = [&file, &init].iter().any(|candidate| {
        fs::read_to_string(repo.join(candidate))
            .ok()
            .and_then(|source| extract_flat_symbols(Lang::Python, &source).ok())
            .is_some_and(|symbols| symbols.iter().any(|s| s.id == name))
    });
    defines_name
        && files.iter().all(|s| {
            let path = Path::new(s);
            s.ends_with(".py") && !path.ends_with(&file) && !path.ends_with(&init)
        })
}

fn collect_repo_source_files(repo: &Path) -> Vec<PathBuf> {
    struct Batch<'a> {
        shared: &'a Mutex<Vec<PathBuf>>,
        buf: Vec<PathBuf>,
    }
    impl Drop for Batch<'_> {
        fn drop(&mut self) {
            if !self.buf.is_empty() {
                self.shared.lock().unwrap().append(&mut self.buf);
            }
        }
    }

    let collected: Mutex<Vec<PathBuf>> = Mutex::new(Vec::with_capacity(128));
    WalkBuilder::new(repo)
        .parents(false)
        .git_global(false)
        .git_exclude(false)
        .build_parallel()
        .run(|| {
            let mut batch = Batch {
                shared: &collected,
                buf: Vec::with_capacity(32),
            };
            Box::new(move |entry| {
                if let Ok(e) = entry {
                    if e.file_type().map(|ft| ft.is_file()).unwrap_or(false)
                        && Lang::from_path(e.path()).is_some()
                    {
                        batch.buf.push(e.into_path());
                        if batch.buf.len() >= 64 {
                            batch.shared.lock().unwrap().append(&mut batch.buf);
                        }
                    }
                }
                WalkState::Continue
            })
        });
    collected.into_inner().unwrap()
}

fn is_test_file(rel_path: &str, content: &str) -> bool {
    let p = rel_path.to_ascii_lowercase();
    p.starts_with("tests/")
        || p.contains("/tests/")
        || p.contains("_test.")
        || p.contains(".test.")
        || p.contains(".spec.")
        || p.starts_with("test_")
        || memchr::memmem::find(content.as_bytes(), b"#[test]").is_some()
        || memchr::memmem::find(content.as_bytes(), b"def test_").is_some()
        || memchr::memmem::find(content.as_bytes(), b"func Test").is_some()
}
