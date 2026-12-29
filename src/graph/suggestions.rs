//! Lower-confidence fallback. Keep inferred tests separate from proven edges,
//! including when callers request --resolved-only or a strict depth limit.
use super::{local_names, SymbolChange, TestSuggestion, Units};
use crate::ast::Lang;
use std::{collections::BTreeSet, path::Path};

fn tokens(s: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    let mut word = String::new();
    for c in s.chars().chain([' ']) {
        if !c.is_alphanumeric() || c.is_uppercase() {
            if word.len() >= 4
                && !matches!(
                    word.as_str(),
                    "test"
                        | "tests"
                        | "base"
                        | "self"
                        | "init"
                        | "main"
                        | "index"
                        | "spec"
                        | "src"
                        | "class"
                        | "utils"
                )
            {
                tokens.insert(std::mem::take(&mut word));
            }
            word.clear();
        }
        if c.is_alphanumeric() {
            word.push(c.to_ascii_lowercase())
        }
    }
    tokens
}

fn family(file: &str) -> Option<Lang> {
    match Lang::from_path(Path::new(file))? {
        Lang::Tsx | Lang::TypeScript => Some(Lang::JavaScript),
        x => Some(x),
    }
}

pub(super) fn expand(
    files: &[(String, String)],
    changes: &[SymbolChange],
    units: &Units,
) -> Vec<TestSuggestion> {
    // Limit lexical work on very large changes. The graph itself is not capped.
    let mut words = BTreeSet::new();
    let mut stems = BTreeSet::new();
    let mut symbols = BTreeSet::new();
    let Some(language) = changes.first().and_then(|c| family(&c.file)) else {
        return vec![];
    };
    // Do not mix clues from different languages on a multi-file diff.
    if changes.iter().any(|c| family(&c.file) != Some(language)) {
        return vec![];
    }
    for c in changes.iter().take(24) {
        let id = c.id.replace("::", ".");
        words.extend(tokens(&id));
        if let Some(stem) = Path::new(&c.file).file_stem().and_then(|s| s.to_str()) {
            words.extend(tokens(stem));
            if !tokens(stem).is_empty() {
                stems.insert(stem.trim_start_matches('_').to_lowercase());
            }
        }
        if let Some(root) = units.get(&c.file) {
            for name in local_names(root, &id).into_iter().take(32) {
                let leaf = name.rsplit('.').next().unwrap();
                if leaf.len() >= 4
                    && !matches!(leaf, "__init__" | "__repr__" | "__str__" | "__call__")
                {
                    symbols.insert(leaf.to_owned());
                }
            }
        }
    }
    if words.is_empty() && symbols.is_empty() {
        return vec![];
    }
    let mut selected = Vec::new();
    for (file, src) in files {
        if family(file) != Some(language)
            || !(crate::impact::is_test_file(file) || units.get(file).is_some_and(|u| u.test))
            || changes.iter().any(|s| s.file == *file)
        {
            continue;
        }
        let stem = Path::new(file).file_stem().unwrap().to_string_lossy();
        let stem = stem
            .trim_start_matches("test_")
            .trim_end_matches("_test")
            .trim_end_matches(".test")
            .trim_end_matches(".spec")
            .to_lowercase();
        let mut score = 0;
        let mut reasons = Vec::new();
        if stems.contains(&stem) {
            score += 8;
            reasons.push("matching module".to_owned());
        }
        let path_tokens = tokens(file);
        let shared = path_tokens
            .intersection(&words)
            .take(3)
            .cloned()
            .collect::<Vec<_>>();
        if !shared.is_empty() {
            score += 3 * shared.len();
            reasons.push(format!("path: {}", shared.join(", ")))
        }
        // Whole identifiers only. Substrings of an unrelated helper don't count.
        let mut refs = BTreeSet::new();
        if symbols.iter().any(|name| src.contains(name)) {
            for id in src.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
                if symbols.contains(id) {
                    refs.insert(id);
                    if refs.len() == 3 {
                        break;
                    }
                }
            }
        }
        if !refs.is_empty() {
            score += 4 * refs.len();
            reasons.push(format!(
                "mentions: {}",
                refs.into_iter().collect::<Vec<_>>().join(", ")
            ))
        }
        if score > 0 {
            selected.push((std::cmp::Reverse(score), file, reasons));
        }
    }
    selected.sort();
    selected
        .into_iter()
        .take(5)
        .map(|(_, file, reasons)| TestSuggestion {
            file: file.clone(),
            reasons,
        })
        .collect()
}
