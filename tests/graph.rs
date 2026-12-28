use git_impact::impact::{blast_radius, BlastRadiusReport};
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

fn git(root: &Path, args: &[&str]) {
    let run = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

fn fixture(files: &[(&str, &str)]) -> TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q"]);
    for (path, source) in files {
        let file = d.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, source).unwrap();
    }
    d
}

fn trace(dir: &TempDir, symbol: &str, depth: usize) -> BlastRadiusReport {
    blast_radius(
        dir.path(),
        None,
        None,
        false,
        &[symbol.to_owned()],
        depth,
        true,
    )
    .unwrap()
}

#[test]
fn python_relative_aliases_transitive_tests_and_name_collisions() {
    let d=fixture(&[
        ("pkg/billing.py","def charge(): pass\n"),
        ("pkg/other.py","def charge(): pass\n"),
        ("pkg/service.py","from .billing import charge as pay\ndef helper(): return pay()\ndef checkout(): return helper()\ndef unrelated(): return 3\n"),
        ("tests/test_api.py","from pkg import service as s\ndef test_api(): s.checkout()\n"),
        ("tests/test_other.py","from pkg.other import charge\ncharge()\n"),
        ("tests/test_unused.py","from pkg.service import unrelated\nunrelated()\n"),
        ("tests/test_guess.py","charge()\n"),
    ]);
    let r = trace(&d, "pkg/billing.py#charge", 3);
    assert_eq!(r.candidate_tests, ["tests/test_api.py"]);
    let file = r.impacted_files.iter().find(|f| f.is_test).unwrap();
    assert_eq!(file.depth, 2);
    assert_eq!(
        file.via,
        ["pkg/billing.py", "pkg/service.py", "tests/test_api.py"]
    );
    assert_eq!(file.evidence, "import");
    assert!(trace(&d, "pkg/billing.py#charge", 1)
        .candidate_tests
        .is_empty());
    let loose = blast_radius(
        d.path(),
        None,
        None,
        false,
        &["pkg/billing.py#charge".into()],
        3,
        false,
    )
    .unwrap();
    assert!(loose
        .impacted_files
        .iter()
        .any(|f| f.file == "tests/test_guess.py" && f.evidence == "reference"));
    assert!(!loose
        .candidate_tests
        .contains(&"tests/test_other.py".to_string()));
}

#[test]
fn typescript_barrels_namespace_default_exports_and_cycles() {
    let d = fixture(&[
        ("lib/core.ts", "export default function calc() {return 42}"),
        (
            "lib/index.ts",
            "export {default as compute} from './core.js'; export * from './loop'",
        ),
        ("lib/loop.ts", "export * from './index';"),
        (
            "api.ts",
            "import {compute as run} from './lib'; export const answer = () => run();",
        ),
        (
            "api.test.ts",
            "import * as api from './api'; test('it', () => api.answer())",
        ),
        (
            "other/core.ts",
            "export default function calc() {return 123}",
        ),
        ("other.test.ts", "import calc from './other/core'; calc()"),
    ]);
    let r = trace(&d, "lib/core.ts#calc", 20);
    assert_eq!(r.candidate_tests, ["api.test.ts"]);
    let hit = r.impacted_files.iter().find(|f| f.is_test).unwrap();
    assert_eq!(hit.depth, 3);
    assert_eq!(
        hit.via,
        ["lib/core.ts", "lib/index.ts", "api.ts", "api.test.ts"]
    );
    assert_eq!(r.impacted_files.len(), 4);
}

#[test]
fn rust_grouped_use_and_go_package_aliases() {
    let d=fixture(&[
        ("src/core.rs","pub fn charge() {}"),
        ("src/api.rs","use crate::core::{charge as pay}; pub fn checkout(){pay();}"),
        ("src/api_test.rs","fn test_it(){crate::api::checkout();}"),
        ("go.mod","module example.com/org/shop\n"),
        ("rates/core.go","package rates\nfunc Price() int { return 1 }"),
        ("api/api.go","package api\nimport r \"example.com/org/shop/rates\"\nfunc Total() int {return r.Price()}"),
        ("tests/order_test.go","package tests\nimport \"example.com/org/shop/api\"\nfunc TestOrder(){api.Total()}"),
    ]);
    assert_eq!(
        trace(&d, "src/core.rs#charge", 2).candidate_tests,
        ["src/api_test.rs"]
    );
    assert_eq!(
        trace(&d, "rates/core.go#Price", 2).candidate_tests,
        ["tests/order_test.go"]
    );
}

#[test]
fn staged_and_range_queries_read_matching_snapshots() {
    let d = fixture(&[("api.ts", "export const answer = () => 1;")]);
    let root = d.path();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "before"]);
    fs::write(root.join("api.ts"), "export const answer = () => 2;").unwrap();
    let test = root.join("api.test.ts");
    fs::write(&test, "import { answer as call } from './api'; call()").unwrap();
    git(root, &["add", "."]);
    fs::write(&test, "// no dependency in the checkout").unwrap();
    let r = blast_radius(root, None, None, true, &[], 2, true).unwrap();
    assert_eq!(r.candidate_tests, ["api.test.ts"]);
    git(root, &["commit", "-qm", "after"]);
    let historical = blast_radius(root, None, Some("HEAD~1..HEAD"), false, &[], 2, true).unwrap();
    assert_eq!(historical.candidate_tests, ["api.test.ts"]);
    assert!(trace(&d, "api.ts#answer", 2).candidate_tests.is_empty());
}

#[test]
fn local_bindings_and_package_edges_reach_tests_without_name_guessing() {
    let d=fixture(&[
        ("core.js","function charge(){}; module.exports={charge}"),
        ("api.js","const {charge:pay}=require('./core'); function run(){ const result=pay(); return result; } module.exports={run}"),
        ("api.test.js","const api=require('./api'); api.run()"),
        ("src/core.rs","pub fn charge() {}"),
        ("src/api_test.rs","use crate::core as billing; fn test_it(){billing::charge();}"),
        ("orders/x.go","package orders\nfunc Price() int {return 0}"),
        ("orders/x_test.go","package orders\nfunc TestPrice(){Price()}"),
        ("orders/other_test.go","package orders_test\nfunc TestPrice(){Price()}"),
    ]);
    assert_eq!(
        trace(&d, "core.js#charge", 2).candidate_tests,
        ["api.test.js"]
    );
    assert_eq!(
        trace(&d, "src/core.rs#charge", 1).candidate_tests,
        ["src/api_test.rs"]
    );
    assert_eq!(
        trace(&d, "orders/x.go#Price", 1).candidate_tests,
        ["orders/x_test.go"]
    );
    assert!(blast_radius(
        d.path(),
        None,
        None,
        false,
        &["oops.js#charge".into()],
        1,
        true
    )
    .is_err());
}

#[test]
fn three_dot_ranges_compare_to_the_common_ancestor() {
    let dir = fixture(&[(
        "lib.py",
        "def shared(): return 1\ndef separate(): return 0\n",
    )]);
    let root = dir.path();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "common"]);
    git(root, &["checkout", "-qb", "left"]);
    fs::write(
        root.join("lib.py"),
        "def shared(): return 1\ndef separate(): return 2\n",
    )
    .unwrap();
    git(root, &["commit", "-qam", "unrelated"]);
    git(root, &["checkout", "-qb", "right", "HEAD~1"]);
    fs::write(
        root.join("lib.py"),
        "def shared(): return 2\ndef separate(): return 0\n",
    )
    .unwrap();
    git(root, &["commit", "-qam", "modify shared"]);
    let report = blast_radius(root, None, Some("left...right"), false, &[], 2, true).unwrap();
    assert_eq!(report.changed_symbols.len(), 1);
    assert_eq!(report.changed_symbols[0].name, "shared");
}

#[test]
fn rust_integration_tests_follow_the_library_name_and_ignore_test_strings() {
    let d = fixture(&[
        ("Cargo.toml", "[package]\nname='shop-api'\n"),
        ("src/lib.rs", "pub mod service; pub mod core;"),
        ("src/core.rs", "pub fn charge(){}"),
        (
            "src/service.rs",
            r##"pub fn run() { let _ = "#[test]"; crate::core::charge(); }"##,
        ),
        (
            "tests/login.rs",
            "use shop_api::service::run; #[test] fn works(){run();}",
        ),
    ]);
    let r = trace(&d, "src/core.rs#charge", 2);
    assert_eq!(r.candidate_tests, ["tests/login.rs"]);
    assert_eq!(r.impacted_files.len(), 2);
}

#[test]
fn legacy_sources_work_in_every_snapshot_and_local_wrappers_are_distinct() {
    let d = fixture(&[
        (
            "Lib/urllib/parse.py",
            "def quote_plus(x): return x\ndef urlencode(x): return quote_plus(x)\n",
        ),
        (
            "Lib/test/test_form.py",
            "import urllib.parse\nurllib.parse.urlencode('a')\n",
        ),
        ("Lib/test/test_star.py", "from urllib.parse import *\n"),
    ]);
    let root = d.path();
    fs::write(
        root.join("Lib/test/test_direct.py"),
        b"# -*- coding: latin-1 -*-\nimport urllib.parse\nurllib.parse.quote_plus('caf\xe9')\n",
    )
    .unwrap();
    fs::write(root.join("fixture.py"), b"# \xff\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "legacy"]);
    let query = ["Lib/urllib/parse.py#quote_plus".into()];
    for (range, staged) in [(None, false), (None, true), (Some("HEAD..HEAD"), false)] {
        let r = blast_radius(root, None, range, staged, &query, 1, true).unwrap();
        assert_eq!(
            r.candidate_tests,
            [
                "Lib/test/test_direct.py",
                "Lib/test/test_form.py",
                "Lib/test/test_star.py"
            ]
        );
        assert_eq!(r.impacted_files[0].imported_symbols, ["quote_plus"]);
        assert_eq!(r.impacted_files[1].imported_symbols, ["urlencode"]);
    }
    fs::write(root.join("Lib/urllib/parse.py"),b"# coding: latin1\ndef quote_plus(x): return 'caf\xe9'\ndef urlencode(x): return quote_plus(x)\n").unwrap();
    let (_, changes) = git_impact::impact::compute_semantic_diff(root, None, None, false).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].change, "modified");
}

#[test]
fn cache_is_incremental_disposable_and_never_masks_changes() {
    let d = fixture(&[
        ("service.py", "def send(): pass\ndef wait(): pass\n"),
        ("test_mail.py", "from service import send\nsend()\n"),
        ("unrelated.py", "def other(): pass\n"),
    ]);
    let run = |disable: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_git-impact"));
        cmd.current_dir(d.path())
            .args([
                "blast-radius",
                "--symbol",
                "service.py#send",
                "--resolved-only",
                "--json",
            ])
            .env("GIT_IMPACT_CACHE_STATS", "1")
            .env_remove("GIT_IMPACT_NO_CACHE");
        if disable {
            cmd.env("GIT_IMPACT_NO_CACHE", "1");
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{:?}", out.stderr);
        (
            serde_json::from_slice::<BlastRadiusReport>(&out.stdout)
                .unwrap()
                .candidate_tests,
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    let (hits, cold) = run(false);
    assert_eq!(hits, ["test_mail.py"]);
    assert!(cold.contains("hits=0 misses=3"), "{cold}");
    assert!(run(false).1.contains("hits=3 misses=0"));
    fs::write(
        d.path().join("test_mail.py"),
        "from service import wait\nwait()\n",
    )
    .unwrap();
    let (hits, stats) = run(false);
    assert!(hits.is_empty());
    assert!(stats.contains("hits=2 misses=1"), "{stats}");
    assert_eq!(run(true).0, hits);
    let cache = d.path().join(".git/git-impact-v1");
    for entry in fs::read_dir(&cache).unwrap() {
        fs::write(entry.unwrap().path(), b"damaged").unwrap();
    }
    assert!(run(false).1.contains("misses=3"));
    fs::remove_file(d.path().join("test_mail.py")).unwrap();
    fs::write(d.path().join("test_new.py"), "from service import send\n").unwrap();
    assert_eq!(run(false).0, ["test_new.py"]);
    fs::remove_dir_all(&cache).unwrap();
    fs::write(&cache, "blocked").unwrap();
    assert_eq!(run(false).0, ["test_new.py"]);
}

#[test]
fn new_module_shadows_cached_lib_import_without_reparsing_callers() {
    let d = fixture(&[
        ("Lib/mathx.py", "def square(n): return n*n\n"),
        ("test_x.py", "from mathx import square\n"),
    ]);
    assert_eq!(
        trace(&d, "Lib/mathx.py#square", 1).candidate_tests,
        ["test_x.py"]
    );
    fs::write(d.path().join("mathx.py"), "def square(n): return 0\n").unwrap();
    assert!(trace(&d, "Lib/mathx.py#square", 1)
        .candidate_tests
        .is_empty());
}
