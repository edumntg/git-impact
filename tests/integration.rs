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
fn semantic_diff_blast_radius_and_symbol_history() {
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
        r#"use crate::auth::validate_token;
pub fn handle_req(tok: &str) -> bool {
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

    // Modify validate_token signature and add a new function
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

    // 1. Semantic diff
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

    // 2. Blast radius should identify src/api.rs AND tests/auth_test.rs
    let br_out = git_impact_cmd()
        .args(["--repo", root.to_str().unwrap(), "blast-radius", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let bv: serde_json::Value = serde_json::from_slice(&br_out).unwrap();
    let impacted = bv["impacted_files"].as_array().unwrap();
    assert!(impacted.iter().any(|f| f["file"] == "src/api.rs"));
    let tests = bv["candidate_tests"].as_array().unwrap();
    assert!(tests.iter().any(|t| t == "tests/auth_test.rs"));

    // 3. Symbol history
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
    let commits = hv["commits"].as_array().unwrap();
    assert_eq!(commits.len(), 2);
    assert!(commits[0]["subject"]
        .as_str()
        .unwrap()
        .contains("strict flag"));
}
