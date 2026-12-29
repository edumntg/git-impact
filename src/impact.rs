use crate::ast::{extract_flat_symbols, Lang, SymbolDef};
use crate::git::{batch_read_blobs, changed_files};
use anyhow::Result;
use ignore::{WalkBuilder, WalkState};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
    /// Names that cross the first file boundary, including local wrappers.
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    pub imported_symbols: Vec<String>,
    pub match_lines: Vec<usize>,
    pub depth: usize,
    pub evidence: String,
    pub via: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlastRadiusReport {
    pub repo_root: String,
    pub changed_files_count: usize,
    pub changed_symbols: Vec<SymbolChange>,
    pub impacted_files: Vec<ImpactedFile>,
    pub candidate_tests: Vec<String>,
    /// Secondary search only. These paths never become dependency edges.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_tests: Vec<TestSuggestion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestSuggestion {
    pub file: String,
    pub reasons: Vec<String>,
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
        let (a, b) = crate::git::range_endpoints(repo, r)?;
        (a, Some(b))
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
                crate::read_source(repo.join(&cf.path)).ok()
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
    blast_radius(repo, base, range, staged, explicit_symbols, 3, false)
}

pub fn blast_radius(
    repo: &Path,
    base: Option<&str>,
    range: Option<&str>,
    staged: bool,
    explicit_symbols: &[String],
    max_depth: usize,
    resolved_only: bool,
) -> Result<BlastRadiusReport> {
    anyhow::ensure!(max_depth > 0, "Depth must be positive");
    anyhow::ensure!(
        !(staged && range.is_some()),
        "Choose either --staged or --range"
    );
    let (changed_files_count, changed_symbols) = if explicit_symbols.is_empty() {
        compute_semantic_diff(repo, base, range, staged)?
    } else {
        let syms = explicit_symbols
            .iter()
            .map(|s| {
                let (file, s) = s.split_once('#').unwrap_or(("<query>", s));
                let short = s
                    .rsplit("::")
                    .next()
                    .unwrap_or(s)
                    .rsplit('.')
                    .next()
                    .unwrap_or(s)
                    .to_string();
                anyhow::ensure!(
                    !short.trim().is_empty() && !file.trim().is_empty(),
                    "Expected name or path#name"
                );
                Ok(SymbolChange {
                    file: file.to_owned(),
                    moved_from: None,
                    id: s.to_owned(),
                    name: short,
                    kind: "query".to_string(),
                    change: "queried".to_string(),
                    old_signature: None,
                    new_signature: None,
                    line: None,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        (0, syms)
    };

    let (impacted_files, suggested_tests) = if changed_symbols.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        let files = if staged || range.is_some() {
            let rev = range
                .map(|r| crate::git::range_endpoints(repo, r).map(|(_, b)| b))
                .transpose()?;
            crate::git::snapshot(repo, rev.as_deref())?
        } else {
            collect_repo_source_files(repo)
                .into_par_iter()
                .map(|path| {
                    let rel = path
                        .strip_prefix(repo)?
                        .to_string_lossy()
                        .replace('\\', "/");
                    Ok((rel, crate::read_source(path)?))
                })
                .collect::<Result<Vec<_>>>()?
        };
        crate::graph::trace(repo, files, &changed_symbols, max_depth, resolved_only)?
    };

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
        suggested_tests,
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
                        && (Lang::from_path(e.path()).is_some() || e.path() == repo.join("go.mod") || e.path() == repo.join("Cargo.toml"))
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

pub(crate) fn is_test_file(rel_path: &str) -> bool {
    let p = rel_path.to_ascii_lowercase();
    matches!(std::path::Path::new(&p).file_name().and_then(|s|s.to_str()),Some("test.ts"|"test.tsx"|"test.js"|"test.jsx"|"test.mjs"|"test.cjs"))
        || p.starts_with("testing/")
        || p.contains("/testing/")
        || p.starts_with("tests/")
        || p.contains("/tests/")
        || p.contains("_test.")
        || p.contains(".test.")
        || p.contains(".spec.")
        || p.contains(".unittest.")
        || p.starts_with("test_")
        || p.contains("/test_")
        || p.contains("/__tests__/")
        || p.starts_with("__tests__/")
}
