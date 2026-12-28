use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone)]
pub struct ChangedFile {
    pub status: String, // "A", "M", "D", "R"
    pub old_path: Option<String>,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitEntry {
    pub hash: String,
    pub date: String,
    pub author: String,
    pub subject: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlameAuthorGroup {
    pub commit: String,
    pub author: String,
    pub summary: String,
    pub lines_owned: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoStatusSummary {
    pub repo_root: String,
    pub branch: String,
    pub head_commit: String,
    pub clean: bool,
    pub staged: Vec<String>,
    pub modified: Vec<String>,
    pub deleted: Vec<String>,
    pub renamed: Vec<String>,
    pub untracked: Vec<String>,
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

pub(crate) fn git_dir(repo: &Path) -> Result<PathBuf> {
    let path = run_git(repo, &["rev-parse", "--absolute-git-dir"])?;
    Ok(PathBuf::from(path.trim_end()))
}

pub fn repo_root(path: &Path) -> Result<PathBuf> {
    let out = run_git(path, &["rev-parse", "--show-toplevel"])?;
    Ok(PathBuf::from(out.trim()))
}

pub(crate) fn range_endpoints(repo: &Path, range: &str) -> Result<(String, String)> {
    let triple = range.contains("...");
    let (left, right) = range
        .split_once(if triple { "..." } else { ".." })
        .unwrap_or((range, "HEAD"));
    let a = if left.is_empty() { "HEAD" } else { left };
    let b = if right.is_empty() { "HEAD" } else { right };
    anyhow::ensure!(
        !a.starts_with('-') && !b.starts_with('-'),
        "Invalid revision"
    );
    let old = if triple {
        run_git(repo, &["merge-base", a, b])?.trim().to_owned()
    } else {
        a.to_owned()
    };
    Ok((old, b.to_owned()))
}

pub fn changed_files(
    repo: &Path,
    base: Option<&str>,
    range: Option<&str>,
    staged: bool,
) -> Result<Vec<ChangedFile>> {
    let mut args = vec!["diff", "-M", "--name-status", "-z"];
    if staged {
        args.push("--cached");
    }
    if let Some(r) = range {
        anyhow::ensure!(
            !staged && !r.starts_with('-'),
            "Expected a revision range without --staged"
        );
        args.push(r);
        if !r.contains("..") {
            args.push("HEAD");
        }
    } else if let Some(b) = base {
        args.push(b);
    } else if !staged && run_git(repo, &["rev-parse", "--verify", "HEAD"]).is_ok() {
        // Compare the same snapshots that compute_semantic_diff reads.
        args.push("HEAD");
    }
    args.push("--");
    let out = run_git(repo, &args)?;
    let mut fields = out.split_terminator('\0');
    let mut files = Vec::new();
    while let Some(status) = fields.next() {
        let status = status.chars().next().context("Missing Git status")?;
        let old_path = if status == 'R' {
            Some(fields.next().context("Missing rename source")?.to_owned())
        } else {
            None
        };
        let path = fields.next().context("Missing changed path")?.to_owned();
        files.push(ChangedFile {
            status: status.to_string(),
            old_path,
            path,
        });
    }
    Ok(files)
}

/// Fetch dozens of git object blobs (`REV:PATH` or `:PATH`) in ONE single `git cat-file --batch`
/// subprocess instead of spawning 40-80 sequential `git show` processes!
pub fn batch_read_blobs(repo: &Path, specs: &[String]) -> Result<HashMap<String, String>> {
    let mut result = HashMap::with_capacity(specs.len());
    if specs.is_empty() {
        return Ok(result);
    }

    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Failed to spawn git cat-file --batch")?;

    // Drain each reply before sending the next request. Large blob batches
    // otherwise fill both pipes and block both processes indefinitely.
    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::with_capacity(65536, child.stdout.take().unwrap());
    let mut header = String::new();

    for spec in specs {
        if spec.contains('\n') {
            bail!("Git batch paths cannot contain newlines");
        }
        writeln!(stdin, "{spec}")?;
        header.clear();
        if reader.read_line(&mut header)? == 0 {
            break;
        }
        let trimmed = header.trim_end();
        if trimmed.ends_with(" missing") {
            continue;
        }
        // Header format: `<oid> <type> <size>`
        let mut parts = trimmed.split_whitespace();
        let _oid = parts.next();
        let _ty = parts.next();
        let Some(size_str) = parts.next() else {
            continue;
        };
        let Ok(size) = size_str.parse::<usize>() else {
            continue;
        };
        let mut buf = vec![0u8; size];
        reader.read_exact(&mut buf)?;
        // Consume trailing LF after object payload
        let mut lf = [0u8; 1];
        let _ = reader.read_exact(&mut lf);

        result.insert(spec.clone(), crate::source::decode(buf));
    }

    drop(stdin);
    if !child.wait()?.success() {
        bail!("git cat-file failed");
    }
    Ok(result)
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

pub fn symbol_blame(
    repo: &Path,
    rel_path: &str,
    start_line: usize,
    end_line: usize,
) -> Result<Vec<BlameAuthorGroup>> {
    let range = format!("{},{}", start_line, end_line);
    let out = run_git(
        repo,
        &["blame", "--porcelain", "-L", &range, "--", rel_path],
    )?;

    let mut groups: BTreeMap<String, BlameAuthorGroup> = BTreeMap::new();
    let mut current_hash = String::new();

    for line in out.lines() {
        if line.starts_with('\t') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("author ") {
            if let Some(g) = groups.get_mut(&current_hash) {
                if g.author.is_empty() {
                    g.author = rest.to_string();
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("summary ") {
            if let Some(g) = groups.get_mut(&current_hash) {
                if g.summary.is_empty() {
                    g.summary = rest.to_string();
                }
            }
            continue;
        }
        // Porcelain header line starts with 40-char hex hash followed by line numbers
        let mut parts = line.split_whitespace();
        if let (Some(h), Some(_orig_l), Some(_final_l)) = (parts.next(), parts.next(), parts.next())
        {
            if h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
                let short = h[..8].to_string();
                current_hash = short.clone();
                let entry = groups.entry(short.clone()).or_insert_with(|| BlameAuthorGroup {
                    commit: short,
                    author: String::new(),
                    summary: String::new(),
                    lines_owned: 0,
                });
                entry.lines_owned += 1;
            }
        }
    }

    let mut list: Vec<BlameAuthorGroup> = groups.into_values().collect();
    list.sort_by_key(|item| std::cmp::Reverse(item.lines_owned));
    Ok(list)
}

pub fn repo_status_summary(repo: &Path) -> Result<RepoStatusSummary> {
    let branch = run_git(repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .unwrap_or_else(|_| "HEAD".to_string())
        .trim()
        .to_string();
    let head_commit = run_git(repo, &["rev-parse", "--short", "HEAD"])
        .unwrap_or_else(|_| "unborn".to_string())
        .trim()
        .to_string();
    let out = run_git(repo, &["status", "--porcelain=v1", "-uall"])?;

    let mut staged = Vec::new();
    let mut modified = Vec::new();
    let mut deleted = Vec::new();
    let mut renamed = Vec::new();
    let mut untracked = Vec::new();

    for line in out.lines() {
        if line.len() < 4 {
            continue;
        }
        let bytes = line.as_bytes();
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        let path = line[3..].to_string();

        if x == '?' && y == '?' {
            untracked.push(path);
            continue;
        }
        if x == 'R' {
            renamed.push(path.clone());
        } else if x != ' ' && x != '?' {
            staged.push(path.clone());
        }
        if y == 'D' || x == 'D' {
            deleted.push(path);
        } else if y == 'M' {
            modified.push(path);
        }
    }

    let clean = staged.is_empty()
        && modified.is_empty()
        && deleted.is_empty()
        && renamed.is_empty()
        && untracked.is_empty();

    Ok(RepoStatusSummary {
        repo_root: repo.display().to_string(),
        branch,
        head_commit,
        clean,
        staged,
        modified,
        deleted,
        renamed,
        untracked,
    })
}

/// Read both imports and call sites from the same tree used by the diff.
/// None selects the index, including staged files missing from the checkout.
pub(crate) fn snapshot(repo: &Path, rev: Option<&str>) -> Result<Vec<(String, String)>> {
    let list = match rev {
        Some(commit) => run_git(repo, &["ls-tree", "-rz", "--name-only", commit, "--"])?,
        None => run_git(repo, &["ls-files", "--cached", "-z"])?,
    };
    let files: Vec<_> = list
        .split_terminator('\0')
        .filter(|p| matches!(*p,"go.mod"|"Cargo.toml") || crate::ast::Lang::from_path(Path::new(p)).is_some())
        .collect();
    let specs: Vec<_> = files
        .iter()
        .map(|f| format!("{}:{f}", rev.unwrap_or("")))
        .collect();
    let mut data = batch_read_blobs(repo, &specs)?;
    files
        .into_iter()
        .zip(specs)
        .map(|(file, spec)| {
            Ok((
                file.to_owned(),
                data.remove(&spec)
                    .with_context(|| format!("Missing source {file}"))?,
            ))
        })
        .collect()
}
