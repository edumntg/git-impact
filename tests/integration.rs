use assert_cmd::Command;
use std::fs;
use std::process::Command as StdCommand;
use tempfile::TempDir;

fn git_impact_cmd() -> Command {
    Command::cargo_bin("git-impact").unwrap()
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let status = StdCommand::new("git")
        .current_dir(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {:?} failed", args);
}

#[test]
fn semantic_diff_blast_radius_proactive_query_status_blame_and_history() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();

    git(root, &["init", "-b", "main"]);
    git(root, &["config", "user.name", "Test Agent"]);
    git(root, &["config", "user.email", "agent@example.com"]);

    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();

    fs::write(
        root.join("src/auth.rs"),
        r#"pub fn validate_token(tok: &str) -> bool {
    !tok.is_empty()
}

pub fn unchanged_helper() -> i32 {
    1
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("src/api.rs"),
        r#"use crate::auth::{validate_token, unchanged_helper};
pub fn handle_req(tok: &str) -> bool {
    let _ = unchanged_helper();
    validate_token(tok)
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("tests/auth_test.rs"),
        r#"#[test]
fn test_validate() {
    assert!(validate_token("abc"));
}
"#,
    )
    .unwrap();

    git(root, &["add", "-A"]);
    git(root, &["commit", "-m", "feat: initial auth module"]);

    // 0. Proactive blast-radius query BEFORE modifying any file!
    let pre_out = git_impact_cmd()
        .args([
            "--repo",
            root.to_str().unwrap(),
            "blast-radius",
            "--symbol",
            "unchanged_helper",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let pv: serde_json::Value = serde_json::from_slice(&pre_out).unwrap();
    assert!(pv["impacted_files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["file"] == "src/api.rs"));

    // Modify validate_token signature and add an untracked file to verify status
    fs::write(
        root.join("src/auth.rs"),
        r#"pub fn validate_token(tok: &str, strict: bool) -> bool {
    if strict { tok.len() > 8 } else { !tok.is_empty() }
}

pub fn revoke_token(tok: &str) -> bool {
    !tok.is_empty()
}

pub fn unchanged_helper() -> i32 {
    1
}
"#,
    )
    .unwrap();
    fs::write(root.join("src/notes.txt"), "scratch").unwrap();

    // 1. Compact status
    let st_out = git_impact_cmd()
        .args(["--repo", root.to_str().unwrap(), "status", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let sv: serde_json::Value = serde_json::from_slice(&st_out).unwrap();
    assert_eq!(sv["branch"], "main");
    assert_eq!(sv["clean"], false);
    assert!(sv["modified"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p == "src/auth.rs"));
    assert!(sv["untracked"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p == "src/notes.txt"));
    fs::remove_file(root.join("src/notes.txt")).unwrap();

    // 2. Semantic diff
    let diff_out = git_impact_cmd()
        .args(["--repo", root.to_str().unwrap(), "diff", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let dv: serde_json::Value = serde_json::from_slice(&diff_out).unwrap();
    let syms = dv["symbols"].as_array().unwrap();
    assert!(syms
        .iter()
        .any(|s| s["id"] == "validate_token" && s["change"] == "signature_changed"));
    assert!(syms
        .iter()
        .any(|s| s["id"] == "revoke_token" && s["change"] == "added"));
    assert!(!syms.iter().any(|s| s["id"] == "unchanged_helper"));

    // 3. Blast radius from diff identifies src/api.rs AND tests/auth_test.rs
    let br_out = git_impact_cmd()
        .args(["--repo", root.to_str().unwrap(), "blast-radius", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let bv: serde_json::Value = serde_json::from_slice(&br_out).unwrap();
    assert!(bv["impacted_files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["file"] == "src/api.rs"));
    assert!(bv["candidate_tests"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t == "tests/auth_test.rs"));

    // 4. Commit, then test symbol history, line-range history, symbol blame, and moved file detection
    git(root, &["add", "-A"]);
    git(root, &["commit", "-m", "feat: add strict flag to validate_token"]);

    let hist_out = git_impact_cmd()
        .args([
            "--repo",
            root.to_str().unwrap(),
            "history",
            "src/auth.rs",
            "--symbol",
            "validate_token",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let hv: serde_json::Value = serde_json::from_slice(&hist_out).unwrap();
    assert_eq!(hv["commits"].as_array().unwrap().len(), 2);

    // Line-range history
    git_impact_cmd()
        .args([
            "--repo",
            root.to_str().unwrap(),
            "history",
            "src/auth.rs",
            "--lines",
            "1:3",
            "--json",
        ])
        .assert()
        .success();

    // Symbol blame
    let blame_out = git_impact_cmd()
        .args([
            "--repo",
            root.to_str().unwrap(),
            "blame",
            "src/auth.rs",
            "--symbol",
            "validate_token",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let blv: serde_json::Value = serde_json::from_slice(&blame_out).unwrap();
    assert!(!blv["owners"].as_array().unwrap().is_empty());

    // 5. File move (`git mv`) detected as semantic "moved"
    git(root, &["mv", "src/auth.rs", "src/security.rs"]);
    let mv_diff = git_impact_cmd()
        .args([
            "--repo",
            root.to_str().unwrap(),
            "diff",
            "--staged",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let mvv: serde_json::Value = serde_json::from_slice(&mv_diff).unwrap();
    let mv_syms = mvv["symbols"].as_array().unwrap();
    assert!(mv_syms
        .iter()
        .any(|s| s["change"] == "moved" && s["moved_from"] == "src/auth.rs"));
}

#[test]
fn multi_language_python_typescript_and_go_semantic_diff_and_range() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();

    git(root, &["init", "-b", "main"]);
    git(root, &["config", "user.name", "Test Agent"]);
    git(root, &["config", "user.email", "agent@example.com"]);

    fs::write(
        root.join("calc.py"),
        "class Calc:\n    def add(self, a, b):\n        return a + b\n",
    )
    .unwrap();
    fs::write(
        root.join("client.ts"),
        "export function fetchUser(id: string): string {\n  return id;\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("worker.go"),
        "package main\n\nfunc RunWorker(n int) int {\n\treturn n\n}\n",
    )
    .unwrap();

    git(root, &["add", "-A"]);
    git(root, &["commit", "-m", "initial polyglot"]);

    // Modify Python signature, modify TS body, delete Go fn & add new Go fn
    fs::write(
        root.join("calc.py"),
        "class Calc:\n    def add(self, a, b, c=0):\n        return a + b + c\n",
    )
    .unwrap();
    fs::write(
        root.join("client.ts"),
        "export function fetchUser(id: string): string {\n  return `user:${id}`;\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("worker.go"),
        "package main\n\nfunc StopWorker() {}\n",
    )
    .unwrap();

    git(root, &["add", "-A"]);
    git(root, &["commit", "-m", "polyglot refactor"]);

    let out = git_impact_cmd()
        .args([
            "--repo",
            root.to_str().unwrap(),
            "diff",
            "--range",
            "HEAD~1..HEAD",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    let syms = v["symbols"].as_array().unwrap();
    assert!(syms.iter().any(|s| s["id"] == "Calc.add" && s["change"] == "signature_changed"));
    assert!(syms.iter().any(|s| s["id"] == "fetchUser" && s["change"] == "modified"));
    assert!(syms.iter().any(|s| s["id"] == "RunWorker" && s["change"] == "removed"));
    assert!(syms.iter().any(|s| s["id"] == "StopWorker" && s["change"] == "added"));
}
