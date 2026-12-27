use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use git_impact::ast::{extract_flat_symbols, find_symbol, Lang};
use git_impact::git::{repo_root, symbol_history};
use git_impact::impact::{compute_blast_radius, compute_semantic_diff};
use serde::Serialize;
use std::fs;
use std::path::PathBuf;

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
    /// Summarize changes by AST symbol instead of raw line hunks
    Diff {
        /// Base git revision (defaults to HEAD)
        #[arg(long)]
        base: Option<String>,
        /// Compare staged index changes
        #[arg(long)]
        staged: bool,
    },
    /// Compute downstream files and candidate tests impacted by changed symbols
    BlastRadius {
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        staged: bool,
    },
    /// Compact commit history for a specific symbol
    History {
        file: PathBuf,
        #[arg(long)]
        symbol: String,
        #[arg(long, default_value_t = 10)]
        limit: usize,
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
    symbol: String,
    start_line: usize,
    end_line: usize,
    commits: Vec<git_impact::git::CommitEntry>,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {:#}", err);
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let root = repo_root(&cli.repo)?;
    let json = cli.json;

    match cli.command {
        Commands::Diff { base, staged } => {
            let (changed_files_count, symbols) =
                compute_semantic_diff(&root, base.as_deref(), staged)?;
            if json {
                let out = DiffOut {
                    repo_root: root.display().to_string(),
                    changed_files_count,
                    symbols,
                };
                println!("{}", serde_json::to_string(&out)?);
            } else if symbols.is_empty() {
                println!("no symbol changes detected");
            } else {
                for s in &symbols {
                    let sig = s
                        .new_signature
                        .as_deref()
                        .or(s.old_signature.as_deref())
                        .unwrap_or("");
                    println!("[{}] {} ({}) {} | {}", s.change, s.file, s.kind, s.id, sig);
                }
            }
        }
        Commands::BlastRadius { base, staged } => {
            let report = compute_blast_radius(&root, base.as_deref(), staged)?;
            if json {
                println!("{}", serde_json::to_string(&report)?);
            } else {
                println!("changed_symbols: {}", report.changed_symbols.len());
                for s in &report.changed_symbols {
                    println!("  [{}] {}::{}", s.change, s.file, s.id);
                }
                println!("impacted_files: {}", report.impacted_files.len());
                for f in &report.impacted_files {
                    let tag = if f.is_test { "[TEST]" } else { "[SRC] " };
                    println!("  {} {} -> {:?}", tag, f.file, f.referenced_symbols);
                }
            }
        }
        Commands::History {
            file,
            symbol,
            limit,
        } => {
            let abs = if file.is_absolute() {
                file.clone()
            } else {
                root.join(&file)
            };
            let rel = abs
                .strip_prefix(&root)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace('\\', "/");
            let lang = Lang::from_path(&abs)
                .with_context(|| format!("Unsupported language for '{}'", abs.display()))?;
            let src = fs::read_to_string(&abs)
                .with_context(|| format!("Failed to read '{}'", abs.display()))?;
            let syms = extract_flat_symbols(lang, &src)?;
            let sym = find_symbol(&syms, &symbol)?;
            let commits = symbol_history(&root, &rel, sym.start_line, sym.end_line, limit)?;

            if json {
                let out = HistoryOut {
                    file: rel,
                    symbol: sym.id.clone(),
                    start_line: sym.start_line,
                    end_line: sym.end_line,
                    commits,
                };
                println!("{}", serde_json::to_string(&out)?);
            } else {
                for c in &commits {
                    println!("{} {} ({}) {}", c.hash, c.date, c.author, c.subject);
                }
            }
        }
    }

    Ok(())
}
