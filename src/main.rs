mod compact;
use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use git_impact::ast::{extract_flat_symbols, find_symbol, Lang};
use git_impact::git::{repo_root, repo_status_summary, symbol_blame, symbol_history};
use git_impact::impact::{blast_radius, compute_semantic_diff};
use serde::Serialize;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "git-impact",
    version,
    about = "Semantic Git context and symbol-level blast-radius engine for AI agents"
)]
struct Cli {
    /// Repository directory (defaults to current working directory)
    #[arg(long, global = true, default_value = ".")]
    repo: PathBuf,

    /// Emit machine-readable compact JSON
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Compact agent-native repository status summary
    Status,
    /// Summarize changes by AST symbol instead of raw line hunks
    Diff {
        /// Base git revision (defaults to HEAD)
        #[arg(long)]
        base: Option<String>,
        /// Explicit revision range (e.g. main..feature or HEAD~5..HEAD)
        #[arg(long)]
        range: Option<String>,
        /// Compare staged index changes
        #[arg(long)]
        staged: bool,
    },
    /// Compute downstream files and candidate tests impacted by changed or queried symbols
    BlastRadius {
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        range: Option<String>,
        #[arg(long)]
        staged: bool,
        /// Repeatable query by name or repository-relative path#name
        #[arg(long = "symbol")]
        symbols: Vec<String>,
        /// Maximum dependency hops. Use 1 for direct consumers only.
        #[arg(long, default_value_t = 3)]
        max_depth: usize,
        /// Exclude ambiguous name-only references
        #[arg(long)]
        resolved_only: bool,
        #[command(flatten)]
        view: compact::View,
    },
    /// Compact commit history for a specific symbol or 1-indexed line range
    History {
        file: PathBuf,
        #[arg(long, conflicts_with = "lines")]
        symbol: Option<String>,
        /// Line range START:END (1-indexed)
        #[arg(long, conflicts_with = "symbol")]
        lines: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Compact commit ownership blame summary for a symbol or line range
    Blame {
        file: PathBuf,
        #[arg(long, conflicts_with = "lines")]
        symbol: Option<String>,
        /// Line range START:END (1-indexed)
        #[arg(long, conflicts_with = "symbol")]
        lines: Option<String>,
    },
}

#[derive(Serialize)]
struct DiffOut {
    repo_root: String,
    changed_files_count: usize,
    symbols: Vec<git_impact::impact::SymbolChange>,
}

#[derive(Serialize)]
struct HistoryOut {
    file: String,
    target: String,
    start_line: usize,
    end_line: usize,
    commits: Vec<git_impact::git::CommitEntry>,
}

#[derive(Serialize)]
struct BlameOut {
    file: String,
    target: String,
    start_line: usize,
    end_line: usize,
    owners: Vec<git_impact::git::BlameAuthorGroup>,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {:#}", err);
        std::process::exit(1);
    }
}

fn resolve_target_span(
    root: &Path,
    file: &Path,
    symbol: Option<&str>,
    lines: Option<&str>,
) -> Result<(String, String, usize, usize)> {
    let abs = if file.is_absolute() {
        file.to_path_buf()
    } else {
        root.join(file)
    };
    let rel = abs
        .strip_prefix(root)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/");

    if let Some(range_str) = lines {
        let Some((s, e)) = range_str.split_once(':') else {
            bail!("Invalid --lines '{}': expected START:END (1-indexed)", range_str);
        };
        let start_line: usize = s.parse().context("Invalid start line")?;
        let end_line: usize = e.parse().context("Invalid end line")?;
        if start_line == 0 || end_line < start_line {
            bail!("Invalid line range {}:{}", start_line, end_line);
        }
        return Ok((rel, format!("L{}-L{}", start_line, end_line), start_line, end_line));
    }

    let Some(sym_query) = symbol else {
        bail!("Specify either --symbol <Id> or --lines START:END");
    };
    let lang = Lang::from_path(&abs)
        .with_context(|| format!("Unsupported language for '{}'", abs.display()))?;
    let src = git_impact::read_source(&abs)
        .with_context(|| format!("Failed to read '{}'", abs.display()))?;
    let syms = extract_flat_symbols(lang, &src)?;
    let sym = find_symbol(&syms, sym_query)?;
    Ok((rel, sym.id.clone(), sym.start_line, sym.end_line))
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let root = repo_root(&cli.repo)?;
    let json = cli.json;
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());

    match cli.command {
        Commands::Status => {
            let st = repo_status_summary(&root)?;
            if json {
                serde_json::to_writer(&mut out, &st)?;
                writeln!(out)?;
            } else {
                writeln!(
                    out,
                    "branch={} head={} clean={} staged={} modified={} untracked={}",
                    st.branch,
                    st.head_commit,
                    st.clean,
                    st.staged.len(),
                    st.modified.len(),
                    st.untracked.len()
                )?;
            }
        }
        Commands::Diff {
            base,
            range,
            staged,
        } => {
            let (changed_files_count, symbols) =
                compute_semantic_diff(&root, base.as_deref(), range.as_deref(), staged)?;
            if json {
                let payload = DiffOut {
                    repo_root: root.display().to_string(),
                    changed_files_count,
                    symbols,
                };
                serde_json::to_writer(&mut out, &payload)?;
                writeln!(out)?;
            } else if symbols.is_empty() {
                writeln!(out, "no symbol changes detected")?;
            } else {
                for s in &symbols {
                    let sig = s
                        .new_signature
                        .as_deref()
                        .or(s.old_signature.as_deref())
                        .unwrap_or("");
                    writeln!(out, "[{}] {} ({}) {} | {}", s.change, s.file, s.kind, s.id, sig)?;
                }
            }
        }
        Commands::BlastRadius {
            base,
            range,
            staged,
            symbols,
            max_depth,
            resolved_only,
            view,
        } => {
            let report = blast_radius(
                &root,
                base.as_deref(),
                range.as_deref(),
                staged,
                &symbols,
                max_depth,
                resolved_only,
            )?;
            if view.enabled(json) {
                view.write(&report, json, &mut out)?;
            } else if json {
                serde_json::to_writer(&mut out, &report)?;
                writeln!(out)?;
            } else {
                writeln!(out, "changed_symbols: {}", report.changed_symbols.len())?;
                for s in &report.changed_symbols {
                    writeln!(out, "  [{}] {}::{}", s.change, s.file, s.id)?;
                }
                writeln!(out, "impacted_files: {}", report.impacted_files.len())?;
                for hint in &report.suggested_tests {
                    writeln!(
                        out,
                        "  [SUGGESTED] {} ({})",
                        hint.file,
                        hint.reasons.join(", ")
                    )?;
                }
                for f in &report.impacted_files {
                    let tag = if f.is_test { "[TEST]" } else { "[SRC] " };
                    if f.depth == 1 && !f.imported_symbols.is_empty() {
                        writeln!(out, "  {tag} {} uses {}", f.file, f.imported_symbols.join(", "))?;
                        continue;
                    }
                    writeln!(
                        out,
                        "  {} {} {:?} [{} depth={}] {}",
                        tag,
                        f.file,
                        f.referenced_symbols,
                        f.evidence,
                        f.depth,
                        f.via.join(" -> ")
                    )?;
                }
            }
        }
        Commands::History {
            file,
            symbol,
            lines,
            limit,
        } => {
            let (rel, target, start_line, end_line) =
                resolve_target_span(&root, &file, symbol.as_deref(), lines.as_deref())?;
            let commits = symbol_history(&root, &rel, start_line, end_line, limit)?;
            if json {
                let payload = HistoryOut {
                    file: rel,
                    target,
                    start_line,
                    end_line,
                    commits,
                };
                serde_json::to_writer(&mut out, &payload)?;
                writeln!(out)?;
            } else {
                for c in &commits {
                    writeln!(out, "{} {} ({}) {}", c.hash, c.date, c.author, c.subject)?;
                }
            }
        }
        Commands::Blame {
            file,
            symbol,
            lines,
        } => {
            let (rel, target, start_line, end_line) =
                resolve_target_span(&root, &file, symbol.as_deref(), lines.as_deref())?;
            let owners = symbol_blame(&root, &rel, start_line, end_line)?;
            if json {
                let payload = BlameOut {
                    file: rel,
                    target,
                    start_line,
                    end_line,
                    owners,
                };
                serde_json::to_writer(&mut out, &payload)?;
                writeln!(out)?;
            } else {
                for o in &owners {
                    writeln!(
                        out,
                        "{} ({} lines) {} | {}",
                        o.commit, o.lines_owned, o.author, o.summary
                    )?;
                }
            }
        }
    }

    out.flush()?;
    Ok(())
}
