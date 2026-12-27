use crate::ast::{extract_flat_symbols, Lang, SymbolDef};
use crate::git::{changed_files, file_at_index, file_at_rev};
use anyhow::Result;
use ignore::WalkBuilder;
use rayon::prelude::*;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolChange {
    pub file: String,
    pub id: String,
    pub name: String,
    pub kind: String,
    pub change: String, // "added" | "removed" | "modified" | "signature_changed"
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
    staged: bool,
) -> Result<(usize, Vec<SymbolChange>)> {
    let files = changed_files(repo, base, staged)?;
    let base_rev = base.unwrap_or("HEAD");
    let mut changes = Vec::new();

    for cf in &files {
        let rel = Path::new(&cf.path);
        let Some(lang) = Lang::from_path(rel) else {
            continue;
        };

        let old_src = if cf.status == "A" {
            None
        } else {
            file_at_rev(repo, base_rev, &cf.path)
        };

        let new_src = if cf.status == "D" {
            None
        } else if staged {
            file_at_index(repo, &cf.path)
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

        for (id, ns) in &new_syms {
            match old_syms.get(id) {
                None => changes.push(SymbolChange {
                    file: cf.path.clone(),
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
                    changes.push(SymbolChange {
                        file: cf.path.clone(),
                        id: id.clone(),
                        name: ns.name.clone(),
                        kind: ns.kind.clone(),
                        change: change.to_string(),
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
                changes.push(SymbolChange {
                    file: cf.path.clone(),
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
    }

    Ok((files.len(), changes))
}

pub fn compute_blast_radius(
    repo: &Path,
    base: Option<&str>,
    staged: bool,
) -> Result<BlastRadiusReport> {
    let (changed_files_count, changed_symbols) = compute_semantic_diff(repo, base, staged)?;

    // Build word-boundary regexes for all changed symbol names (ignoring tiny 1-2 char names)
    let mut target_names: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for ch in &changed_symbols {
        if ch.name.len() >= 3 {
            target_names
                .entry(ch.name.clone())
                .or_default()
                .insert(ch.file.clone());
        }
    }

    let matchers: Vec<(String, Regex, BTreeSet<String>)> = target_names
        .into_iter()
        .filter_map(|(name, def_files)| {
            let re = Regex::new(&format!(r"\b{}\b", regex::escape(&name))).ok()?;
            Some((name, re, def_files))
        })
        .collect();

    let repo_files: Vec<_> = WalkBuilder::new(repo)
        .build()
        .flatten()
        .filter(|e| e.path().is_file() && Lang::from_path(e.path()).is_some())
        .map(|e| e.into_path())
        .collect();

    let mut impacted_files: Vec<ImpactedFile> = repo_files
        .par_iter()
        .filter_map(|abs_path| {
            let rel = abs_path
                .strip_prefix(repo)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            let content = fs::read_to_string(abs_path).ok()?;

            let mut refs = Vec::new();
            let mut match_lines = BTreeSet::new();
            for (name, re, def_files) in &matchers {
                // Skip self-only definitions unless it's a test file
                let is_def_file = def_files.contains(&rel);
                if is_def_file && !is_test_file(&rel, &content) {
                    continue;
                }
                let mut found = false;
                for (idx, line) in content.lines().enumerate() {
                    if re.is_match(line) {
                        found = true;
                        if match_lines.len() < 10 {
                            match_lines.insert(idx + 1);
                        }
                    }
                }
                if found {
                    refs.push(name.clone());
                }
            }

            if refs.is_empty() {
                return None;
            }
            let is_test = is_test_file(&rel, &content);
            Some(ImpactedFile {
                file: rel,
                is_test,
                referenced_symbols: refs,
                match_lines: match_lines.into_iter().collect(),
            })
        })
        .collect();

    impacted_files.sort_by(|a, b| a.file.cmp(&b.file));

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

fn is_test_file(rel_path: &str, content: &str) -> bool {
    let p = rel_path.to_ascii_lowercase();
    p.starts_with("tests/")
        || p.contains("/tests/")
        || p.contains("_test.")
        || p.contains(".test.")
        || p.contains(".spec.")
        || p.starts_with("test_")
        || content.contains("#[test]")
        || content.contains("def test_")
        || content.contains("func Test")
}
