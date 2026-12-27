use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct ChangedFile {
    pub status: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitEntry {
    pub hash: String,
    pub date: String,
    pub author: String,
    pub subject: String,
}

fn run_git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .with_context(|| format!("Failed to invoke git {:?}", args))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("git {:?} failed: {}", args, stderr.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn repo_root(path: &Path) -> Result<PathBuf> {
    let out = run_git(path, &["rev-parse", "--show-toplevel"])?;
    Ok(PathBuf::from(out.trim()))
}

pub fn changed_files(repo: &Path, base: Option<&str>, staged: bool) -> Result<Vec<ChangedFile>> {
    let mut args = vec!["diff", "--name-status"];
    if staged {
        args.push("--cached");
    }
    if let Some(b) = base {
        args.push(b);
    }
    let out = run_git(repo, &args)?;
    let mut files = Vec::new();
    for line in out.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 2 {
            let status = parts[0].chars().next().unwrap_or('M').to_string();
            let path = parts.last().unwrap().to_string();
            files.push(ChangedFile { status, path });
        }
    }
    Ok(files)
}

pub fn file_at_rev(repo: &Path, rev: &str, rel_path: &str) -> Option<String> {
    let spec = format!("{}:{}", rev, rel_path);
    run_git(repo, &["show", &spec]).ok()
}

pub fn file_at_index(repo: &Path, rel_path: &str) -> Option<String> {
    let spec = format!(":{}", rel_path);
    run_git(repo, &["show", &spec]).ok()
}

pub fn symbol_history(
    repo: &Path,
    rel_path: &str,
    start_line: usize,
    end_line: usize,
    limit: usize,
) -> Result<Vec<CommitEntry>> {
    let range = format!("{},{}:{}", start_line, end_line, rel_path);
    let max_arg = format!("-n{}", limit);
    let out = run_git(
        repo,
        &[
            "log",
            &max_arg,
            "--no-patch",
            "--format=%h%x1f%cs%x1f%an%x1f%s",
            "-L",
            &range,
        ],
    )?;

    let mut entries = Vec::new();
    for line in out.lines() {
        let parts: Vec<&str> = line.split('\x1f').collect();
        if parts.len() == 4 {
            entries.push(CommitEntry {
                hash: parts[0].to_string(),
                date: parts[1].to_string(),
                author: parts[2].to_string(),
                subject: parts[3].to_string(),
            });
        }
    }
    Ok(entries)
}
