use git_impact::impact::compute_blast_radius;
use std::{fs, process::Command};

#[test]
fn ignores_trivia_and_unrelated_definitions_but_finds_real_references() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git = |args: &[&str]| {
        assert!(Command::new("git")
            .current_dir(root)
            .args(args)
            .status()
            .unwrap()
            .success())
    };
    git(&["init", "-q"]);
    fs::write(root.join("billing.py"), "def charge(x): return x\n").unwrap();
    fs::write(
        root.join("shipping.py"),
        "def charge(weight): return weight + 1\n",
    )
    .unwrap();
    fs::write(root.join("notes.py"), "# charge\nmessage = 'charge'\n").unwrap();
    fs::write(
        root.join("test_pay.py"),
        "from billing import charge as pay\ndef test_pay(): assert pay(1)\n",
    )
    .unwrap();
    fs::write(
        root.join("test_other.py"),
        "from shipping import charge\ndef test_cost(): assert charge(1)\n",
    )
    .unwrap();
    fs::write(
        root.join("test_public.py"),
        "from public import charge\ndef test_api(): assert charge(1)\n",
    )
    .unwrap();
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=local",
        "-c",
        "user.email=test@example.org",
        "commit",
        "-qm",
        "init",
    ]);
    fs::write(root.join("billing.py"), "def charge(x): return 2 * x\n").unwrap();
    let report = compute_blast_radius(root, None, None, false, &[]).unwrap();
    assert_eq!(report.candidate_tests, ["test_pay.py", "test_public.py"]);
    assert_eq!(report.impacted_files.len(), 2);
}

#[test]
fn finds_short_and_unicode_names_in_expressions_across_languages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (file, code) in [
        ("test_call.py", "def test_a(): return f'{go()} {π()}'\n"),
        ("test_call.rs", "fn test_a(){ assert!(go()); }\n"),
        ("a.test.ts", "const msg = go();\n"),
        ("a_test.go", "package a\nfunc TestA() { x() }\n"),
        ("notes.js", "/* go() */ const text = 'x';\n"),
        ("defs.ts", "export function go() { return 1; }\n"),
    ] {
        fs::write(root.join(file), code).unwrap();
    }
    let report = compute_blast_radius(
        root,
        None,
        None,
        false,
        &["go".into(), "π".into(), "x".into()],
    )
    .unwrap();
    assert_eq!(
        report.candidate_tests,
        ["a.test.ts", "a_test.go", "test_call.py", "test_call.rs"]
    );
    assert_eq!(report.impacted_files.len(), 4);
    assert_eq!(report.impacted_files[2].referenced_symbols, ["go", "π"]);
}

#[test]
fn default_diff_includes_staged_unicode_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git = |args: &[&str]| {
        assert!(Command::new("git")
            .current_dir(root)
            .args(args)
            .status()
            .unwrap()
            .success())
    };
    git(&["init", "-q"]);
    let file = "café api.py";
    fs::write(root.join(file), "def go(): return 1\n").unwrap();
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=local",
        "-c",
        "user.email=test@example.org",
        "commit",
        "-qm",
        "init",
    ]);
    fs::write(root.join(file), "def go(): return 2\n").unwrap();
    git(&["add", "."]);
    let (_, changes) = git_impact::impact::compute_semantic_diff(root, None, None, false).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].file, file);
    assert_eq!(changes[0].change, "modified");
}
