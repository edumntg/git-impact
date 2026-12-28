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

    // Build single-pass O(1) identifier lookup table + 256-entry first-byte bitmap!
    let mut target_names: HashMap<String, HashSet<String>> = HashMap::new();
    let mut first_byte_mask = [false; 256];
    let mut min_len = usize::MAX;
    let mut max_len = 0usize;

    for ch in &changed_symbols {
        if ch.name.len() >= 3 {
            first_byte_mask[ch.name.as_bytes()[0] as usize] = true;
            min_len = min_len.min(ch.name.len());
            max_len = max_len.max(ch.name.len());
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

    // Single-pass byte identifier scanner across all files in parallel — ZERO regex engine overhead!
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

            let (refs, match_lines) = scan_file_identifiers(
                &content,
                &rel,
                is_test,
                &target_names,
                &first_byte_mask,
                min_len,
                max_len,
            );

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

/// Scan source bytes in ONE single pass, slicing identifiers `[A-Za-z_$][A-Za-z0-9_$]*` and
/// probing `target_names` only when the first byte and token length match!
fn scan_file_identifiers(
    content: &str,
    rel_path: &str,
    is_test: bool,
    target_names: &HashMap<String, HashSet<String>>,
    first_byte_mask: &[bool; 256],
    min_len: usize,
    max_len: usize,
) -> (Vec<String>, Vec<usize>) {
    let bytes = content.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut line_no = 1usize;

    let mut matched_syms: BTreeSet<String> = BTreeSet::new();
    let mut matched_lines: BTreeSet<usize> = BTreeSet::new();

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            line_no += 1;
            i += 1;
        } else if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < len && is_ident_continue(bytes[i]) {
                i += 1;
            }
            let tok_len = i - start;
            if first_byte_mask[b as usize] && tok_len >= min_len && tok_len <= max_len {
                let ident = &content[start..i];
                if let Some(def_files) = target_names.get(ident) {
                    if is_test || !def_files.contains(rel_path) {
                        matched_syms.insert(ident.to_string());
                        if matched_lines.len() < 10 {
                            matched_lines.insert(line_no);
                        }
                    }
                }
            }
        } else {
            i += 1;
        }
    }

    (
        matched_syms.into_iter().collect(),
        matched_lines.into_iter().collect(),
    )
}

#[inline]
fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

#[inline]
fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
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
