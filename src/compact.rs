//! Bounded views of the completed report. Filtering never changes graph traversal.
use clap::Args;
use git_impact::impact::BlastRadiusReport;
use serde::Serialize;
use std::io::{self, Write};

const MAX_BYTES: usize = 2048;

#[derive(Args)]
pub struct View {
    /// Show up to five paths within 2 KiB. With --json, select the compact schema.
    #[arg(long)]
    compact: bool,
    /// Ignore GIT_IMPACT_COMPACT=1 and print the complete report.
    #[arg(long, conflicts_with_all = ["compact", "limit", "tests_only"])]
    full: bool,
    /// Only show test candidates and suggestions. Implies --compact.
    #[arg(long)]
    tests_only: bool,
    /// Maximum paths in compact output (1-50). Implies --compact.
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=50))]
    limit: Option<u8>,
}

#[derive(Serialize)]
struct Entry<'a> {
    kind: &'static str,
    file: &'a str,
    evidence: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    depth: Option<usize>,
}

#[derive(Serialize)]
struct Summary<'a> {
    symbols: usize,
    omitted: usize,
    entries: Vec<Entry<'a>>,
}

impl Summary<'_> {
    fn render(&self, json: bool) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        if json {
            serde_json::to_writer(&mut out, self)?;
            writeln!(out)?;
            return Ok(out);
        }
        writeln!(
            out,
            "impact symbols={} omitted={}",
            self.symbols, self.omitted
        )?;
        for entry in &self.entries {
            let tag = match (entry.kind, entry.evidence) {
                ("test", "import") => "[TEST]",
                ("test", _) => "[TEST?]",
                ("source", "import") => "[SRC]",
                ("source", _) => "[SRC?]",
                _ => "[SUGGESTED]",
            };
            write!(out, "{tag} ")?;
            if entry.file.chars().any(char::is_control) || entry.file.contains('"') {
                serde_json::to_writer(&mut out, entry.file)?;
            } else {
                out.write_all(entry.file.as_bytes())?;
            }
            if let Some(depth) = entry.depth.filter(|&d| d > 1) {
                write!(out, " +{depth}")?;
            }
            writeln!(out)?;
        }
        Ok(out)
    }
}

impl View {
    pub fn enabled(&self, json: bool) -> bool {
        // Existing JSON consumers must opt into the new schema explicitly.
        self.compact
            || self.tests_only
            || self.limit.is_some()
            || (!self.full
                && !json
                && std::env::var_os("GIT_IMPACT_COMPACT").as_deref() == Some("1".as_ref()))
    }

    pub fn write(
        &self,
        report: &BlastRadiusReport,
        json: bool,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let mut files: Vec<_> = report
            .impacted_files
            .iter()
            .filter(|f| !self.tests_only || f.is_test)
            .collect();
        // Prefer resolved paths to name-only references, then tests and short paths.
        files.sort_unstable_by_key(|f| (f.evidence != "import", !f.is_test, f.depth, &f.file));
        let mut hints = report.suggested_tests.iter().map(|hint| Entry {
            kind: "suggestion",
            file: &hint.file,
            evidence: "hint",
            depth: None,
        });
        // Suggestions exist only when the graph found no test. Keep one visible
        // even if there are many callers, preserving the existing hint ranking.
        let entries = hints
            .next()
            .into_iter()
            .chain(files.into_iter().map(|f| Entry {
                kind: if f.is_test { "test" } else { "source" },
                file: &f.file,
                evidence: &f.evidence,
                depth: Some(f.depth),
            }))
            .chain(hints);
        let mut summary = Summary {
            symbols: report.changed_symbols.len(),
            omitted: if self.tests_only {
                report.candidate_tests.len()
            } else {
                report.impacted_files.len()
            } + report.suggested_tests.len(),
            entries: Vec::new(),
        };
        let mut bytes = summary.render(json)?;
        // Check the encoded size, including escapes, counters and final newline.
        // Keep only complete records. A partial path could point at another file.
        for entry in entries.take(self.limit.unwrap_or(5) as usize) {
            summary.entries.push(entry);
            summary.omitted -= 1;
            let candidate = summary.render(json)?;
            if candidate.len() > MAX_BYTES {
                break;
            }
            bytes = candidate;
        }
        out.write_all(&bytes)
    }
}
