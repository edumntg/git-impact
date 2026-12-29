use assert_cmd::Command;
use serde_json::Value;
use std::{fs, path::Path, process::Command as Git};
use tempfile::TempDir;

fn repo() -> TempDir {
    let d = tempfile::tempdir().unwrap();
    assert!(Git::new("git")
        .args(["init", "-q"])
        .current_dir(d.path())
        .status()
        .unwrap()
        .success());
    fs::write(d.path().join("base.js"), "export function calc() {}").unwrap();
    d
}

fn query(root: &Path) -> Command {
    let mut c = Command::cargo_bin("git-impact").unwrap();
    c.current_dir(root).env_remove("GIT_IMPACT_COMPACT").args([
        "blast-radius",
        "--symbol",
        "base.js#calc",
    ]);
    c
}

fn value(root: &Path, args: &[&str]) -> Value {
    let a = query(root).args(args).arg("--json").assert().success();
    serde_json::from_slice(&a.get_output().stdout).unwrap()
}

#[test]
fn default_limit_and_short_paths_preserve_the_top_test() {
    let d = repo();
    let p = d.path();
    for file in ["a.js", "b.js", "c.js", "d.js", "e.js", "z.test.js"] {
        fs::write(
            p.join(file),
            "import {calc} from './base'; export function run() {calc()}",
        )
        .unwrap();
    }
    fs::write(p.join("a.test.js"), "import {run} from './a'; run()").unwrap();
    let v = value(p, &["--compact"]);
    assert_eq!(v["symbols"], 1);
    assert_eq!(v["omitted"], 2);
    assert_eq!(v["entries"].as_array().unwrap().len(), 5);
    assert_eq!(v["entries"][0]["file"], "z.test.js");
    assert_eq!(v["entries"][1]["depth"], 2);
    assert_eq!(v["entries"][2]["file"], "a.js");
    assert_eq!(v, value(p, &["--compact"]));
    let tests = value(p, &["--tests-only", "--limit", "1"]);
    assert_eq!(tests["omitted"], 1);
    assert_eq!(tests["entries"][0], v["entries"][0]);
    query(p)
        .arg("--tests-only")
        .assert()
        .success()
        .stdout("impact symbols=1 omitted=0\n[TEST] z.test.js\n[TEST] a.test.js +2\n");
    assert_eq!(
        value(p, &["--max-depth", "1", "--tests-only"])["entries"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn compact_mode_does_not_change_existing_machine_output() {
    let d = repo();
    let p = d.path();
    fs::write(p.join("caller.js"), "import {calc} from './base'; calc()").unwrap();
    let original = query(p).assert().success().get_output().stdout.clone();
    query(p)
        .env("GIT_IMPACT_COMPACT", "1")
        .assert()
        .success()
        .stdout("impact symbols=1 omitted=0\n[SRC] caller.js\n");
    query(p)
        .env("GIT_IMPACT_COMPACT", "1")
        .arg("--full")
        .assert()
        .success()
        .stdout(original.clone());
    query(p)
        .env("GIT_IMPACT_COMPACT", "0")
        .assert()
        .success()
        .stdout(original);
    let full = value(p, &[]);
    let auto = query(p)
        .env("GIT_IMPACT_COMPACT", "1")
        .arg("--json")
        .assert()
        .success();
    assert_eq!(
        serde_json::from_slice::<Value>(&auto.get_output().stdout).unwrap(),
        full
    );
    assert_eq!(full["impacted_files"][0]["via"][0], "base.js");
    query(p)
        .arg("--tests-only")
        .assert()
        .success()
        .stdout("impact symbols=1 omitted=0\n");
}

#[test]
fn guesses_and_suggestions_are_explicit_and_never_upgraded() {
    let d = repo();
    let p = d.path();
    fs::write(p.join("base.test.js"), "calc()").unwrap();
    query(p)
        .arg("--compact")
        .assert()
        .success()
        .stdout("impact symbols=1 omitted=0\n[TEST?] base.test.js\n");
    let guessed = value(p, &["--tests-only"]);
    assert_eq!(guessed["entries"][0]["evidence"], "reference");
    let args = ["--resolved-only", "--limit", "1"];
    let v = value(p, &args);
    assert_eq!(v["entries"][0]["kind"], "suggestion");
    assert!(v["entries"][0].get("depth").is_none());
    query(p)
        .args(args)
        .assert()
        .success()
        .stdout("impact symbols=1 omitted=0\n[SUGGESTED] base.test.js\n");
}

#[test]
fn rejects_conflicting_or_unbounded_requests() {
    let d = repo();
    for args in [
        ["--full", "--compact"],
        ["--full", "--tests-only"],
        ["--limit", "0"],
        ["--limit", "51"],
        ["--limit", "-1"],
    ] {
        query(d.path()).args(args).assert().failure();
    }
    query(d.path())
        .args(["--full", "--limit", "2"])
        .assert()
        .failure();
}

#[test]
fn byte_cap_keeps_complete_unicode_records_and_valid_json() {
    let d = repo();
    let p = d.path();
    let mut names = Vec::new();
    for i in 0..40 {
        let name = format!("{i:02} {}.test.js", "東京".repeat(22));
        fs::write(p.join(&name), "import {calc} from './base'; calc()").unwrap();
        names.push(name);
    }
    for json in [false, true] {
        let mut c = query(p);
        c.args(["--limit", "50"]);
        if json {
            c.arg("--json");
        }
        let a = c.assert().success();
        let bytes = &a.get_output().stdout;
        assert!(bytes.len() <= 2048 && bytes.ends_with(b"\n"));
        if json {
            let v: Value = serde_json::from_slice(bytes).unwrap();
            let entries = v["entries"].as_array().unwrap();
            assert!(!entries.is_empty());
            assert_eq!(v["omitted"], 40 - entries.len());
            for (entry, name) in entries.iter().zip(&names) {
                assert_eq!(entry["file"], *name);
            }
        } else {
            let mut lines = std::str::from_utf8(bytes).unwrap().lines();
            let header = lines.next().unwrap();
            let lines = lines.collect::<Vec<_>>();
            assert!(!lines.is_empty());
            assert_eq!(
                header,
                format!("impact symbols=1 omitted={}", 40 - lines.len())
            );
            for (s, name) in lines.iter().zip(&names) {
                assert_eq!(*s, format!("[TEST] {name}"));
            }
        }
    }
}
