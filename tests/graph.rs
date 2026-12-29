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

#[test]
fn method_queries_propagate_self_cls_and_alias_calls_without_merging_classes() {
    let d=fixture(&[
        ("api.py","class A:\n    def _check(self): return 1\n    def run(self): return self._check()\nclass B:\n    def _check(self): return 2\n    def run(self): return self._check()\nclass C:\n    @classmethod\n    def check(cls): pass\n    @classmethod\n    def go(cls): return cls.check()\n"),
        ("tests/test_a.py","from api import A as Alias\nAlias().run()\n"),
        ("tests/test_b.py","from api import B\nB().run()\n"),
        ("tests/test_c.py","import api as mod\nmod.C.go()\n"),
        ("tests/test_unrelated.py","from api import A\nprint(A)\n"),
    ]);
    for (symbol, expected) in [
        ("A._check", "tests/test_a.py"),
        ("B._check", "tests/test_b.py"),
        ("C.check", "tests/test_c.py"),
    ] {
        let r = trace(&d, &format!("api.py#{symbol}"), 1);
        assert_eq!(r.candidate_tests, [expected]);
        assert!(r.suggested_tests.is_empty());
        assert_eq!(r.impacted_files[0].depth, 1);
    }
}

#[test]
fn wrapper_calls_propagate_across_modules_and_obey_explicit_depth() {
    let d=fixture(&[
        ("domain.py","class Engine:\n    def _step(self): return 1\n    def start(self): return self._step()\n"),
        ("service.py","from domain import Engine\ndef run(): return Engine().start()\n"),
        ("tests/test_app.py","from service import run\nrun()\n"),
    ]);
    assert!(trace(&d, "domain.py#Engine._step", 1)
        .candidate_tests
        .is_empty());
    let r = trace(&d, "domain.py#Engine._step", 2);
    assert_eq!(r.candidate_tests, ["tests/test_app.py"]);
    let hit = r.impacted_files.iter().find(|h| h.is_test).unwrap();
    assert_eq!(hit.via, ["domain.py", "service.py", "tests/test_app.py"]);
}

#[test]
fn fallback_suggestions_stay_separate_bounded_and_snapshot_specific() {
    let d=fixture(&[
        ("src/queue.py","class Queue:\n    def _transfer(self): pass\n    def dispatch(self): self._transfer()\n"),
        ("testing/test_queue.py","def test_queue(bus): bus.dispatch()\n"),
        ("tests/test_noise.py","def test_noisy(): redispatch()\n"),
        ("other.py","def dispatch(): pass\n"),
    ]);
    git(d.path(), &["add", "."]);
    git(d.path(), &["commit", "-qm", "initial"]);
    let first = trace(&d, "src/queue.py#Queue._transfer", 1);
    assert!(first.impacted_files.is_empty() && first.candidate_tests.is_empty());
    assert_eq!(first.suggested_tests.len(), 1);
    assert_eq!(first.suggested_tests[0].file, "testing/test_queue.py");
    assert!(first.suggested_tests[0]
        .reasons
        .iter()
        .any(|s| s.contains("dispatch")));
    fs::remove_file(d.path().join("testing/test_queue.py")).unwrap();
    for i in 0..8 {
        fs::write(
            d.path().join(format!("tests/test_{i}.py")),
            "obj.dispatch()\n",
        )
        .unwrap();
    }
    let changed = trace(&d, "src/queue.py#Queue._transfer", 1);
    assert_eq!(changed.suggested_tests.len(), 5);
    assert_eq!(changed.suggested_tests[0].file, "tests/test_0.py");
    let staged = blast_radius(
        d.path(),
        None,
        None,
        true,
        &["src/queue.py#Queue._transfer".into()],
        1,
        true,
    )
    .unwrap();
    assert_eq!(staged.suggested_tests.len(), 1);
    assert_eq!(staged.suggested_tests[0].file, "testing/test_queue.py");
}

#[test]
fn python_constructor_locals_do_not_leak_across_rebinding_or_scopes() {
    let d=fixture(&[
        ("worker.py","class Worker:\n    def run(self): pass\n"),
        ("test_good.py","from worker import Worker as Job\ndef test_run():\n    w = Job()\n    w.run()\n"),
        ("test_rebound.py","from worker import Worker\ndef test_run():\n    w=Worker()\n    w=other()\n    w.run()\n"),
        ("test_other.py","from worker import Worker\ndef setup():\n    w=Worker()\ndef test_run(w):\n    w.run()\n"),
    ]);
    assert_eq!(
        trace(&d, "worker.py#Worker.run", 1).candidate_tests,
        ["test_good.py"]
    );
}

#[test]
fn go_receiver_edges_respect_type_package_and_call_chain() {
    let d=fixture(&[
        ("go.mod","module example.org/shop\n"),
        ("pkg/worker.go","package billing\ntype Worker struct{}\nfunc(w *Worker) run(){}\nfunc(w *Worker) Public(){ w.run() }\n"),
        ("pkg/api_test.go","package billing\nfunc TestCall(){ w := &Worker{}; w.Public() }\n"),
        ("pkg/value_test.go","package billing\nfunc TestCall(){ (Worker{}).run() }\n"),
        ("pkg/wrong_test.go","package billing\ntype Other struct{}\nfunc(o Other) run(){}\nfunc TestOther(){ o:=Other{}; o.run() }\n"),
        ("other/wrong_test.go","package billing\nfunc TestOther(){ w:=Worker{}; w.run() }\n"),
        ("ext/worker_test.go","package ext\nimport b \"example.org/shop/pkg\"\nfunc TestCall(){ w:=b.Worker{};w.Public() }\n"),
    ]);
    assert_eq!(
        trace(&d, "pkg/worker.go#Worker.run", 1).candidate_tests,
        ["ext/worker_test.go", "pkg/api_test.go", "pkg/value_test.go"]
    );
}

#[test]
fn typescript_defaults_this_and_constructor_aliases_reach_colocated_tests() {
    let d=fixture(&[
        ("src/worker/index.ts","export class Job { step() {} run(){ this.step() } } export default Job;\nexport class Other { step() {} }"),
        ("src/worker/test.ts","import W from './index.js'; const worker = new W(); worker.run();"),
        ("src/named.spec.ts","import * as w from './worker'; new w.Job().step()"),
        ("other.test.ts","import { Other } from './src/worker/index'; const j = new Other(); j.step();"),
        ("unknown.test.ts","import W from './src/worker/index'; function check(j: unknown){ j.step(); }"),
    ]);
    assert_eq!(
        trace(&d, "src/worker/index.ts#Job.step", 1).candidate_tests,
        ["src/named.spec.ts", "src/worker/test.ts"]
    );
}

#[test]
fn js_reassignments_and_nested_scopes_are_not_constructor_evidence() {
    let d = fixture(&[
        ("worker.js", "export class Worker { run() {} }"),
        (
            "good.test.js",
            "import {Worker as W} from './worker.js'; new W().run()",
        ),
        (
            "bad.test.js",
            "import {Worker as W} from './worker.js'; let w=new W(); w=other; w.run();",
        ),
        (
            "shadow.test.js",
            "import {Worker as W} from './worker.js'; let w=new W(); const f = w => w.run();",
        ),
    ]);
    assert_eq!(
        trace(&d, "worker.js#Worker.run", 1).candidate_tests,
        ["good.test.js"]
    );
}

#[test]
fn suggestions_use_matching_language_and_never_claim_a_dependency() {
    let d = fixture(&[
        ("lib/transform.js", "export function transform() {}"),
        (
            "tests/transform.test.ts",
            "const fn = load('transform'); fn();",
        ),
        ("tests/test_transform.py", "def test_transform(): pass"),
        ("tests/transform_test.go", "package main"),
    ]);
    let r = trace(&d, "lib/transform.js#transform", 1);
    assert!(r.candidate_tests.is_empty());
    assert_eq!(r.suggested_tests.len(), 1);
    assert_eq!(r.suggested_tests[0].file, "tests/transform.test.ts");
}

#[test]
fn commonjs_rule_factory_reaches_rule_tester_but_not_unrelated_members() {
    let d = fixture(&[
        (
            "computed.test.js",
            "require('./lib/rules/check')[key](ctx);",
        ),
        (
            "lib/rules/check.js",
            r#"module.exports = {
            create(context) {
                function used(n) { return n.ok; }
                return { Identifier(n) { if (used(n)) context.report(n); } };
            },
            meta: {}
        };"#,
        ),
        (
            "tests/check.js",
            "const rule = require('../lib/rules/check'); tester.run('check', rule);",
        ),
        (
            "other.test.js",
            "const rule = require('./lib/rules/check'); log(rule.meta);",
        ),
        (
            "unused.test.js",
            "const rule = require('./lib/rules/check');",
        ),
        (
            "dynamic.test.js",
            "const rule = require('./lib/rules/' + id); tester.run(id,rule);",
        ),
        (
            "call.unittest.js",
            "require('./lib/rules/check').create(ctx);",
        ),
        (
            "wrong.test.js",
            "const rule = require('other'); rule.create(ctx);",
        ),
    ]);
    for name in ["used", "create"] {
        let r = trace(&d, &format!("lib/rules/check.js#{name}"), 1);
        assert_eq!(r.candidate_tests, ["call.unittest.js", "tests/check.js"]);
        assert!(r
            .impacted_files
            .iter()
            .all(|f| f.evidence == "import" && f.depth == 1));
    }
}

#[test]
fn commonjs_barrel_and_aliases_keep_depth_and_terminate_cycles() {
    let d = fixture(&[
        (
            "a.js",
            "function work() {} function unrelated() {} module.exports = { run: work, unrelated };",
        ),
        ("b.cjs", "module.exports = require('./a');"),
        ("c.js", "exports.forward = require('./b.cjs').run;"),
        (
            "d.js",
            "const go = require('./c').forward; module.exports.go = go;",
        ),
        (
            "test/use.unittest.js",
            "const {go} = require('../d'); go();",
        ),
        (
            "other.test.js",
            "const other = require('./b.cjs').unrelated; other();",
        ),
        (
            "cycle.js",
            "module.exports = require('./b.cjs'); module.exports.loop = require('./cycle');",
        ),
    ]);
    let r = trace(&d, "a.js#work", 5);
    assert_eq!(r.candidate_tests, ["test/use.unittest.js"]);
    let hit = r.impacted_files.iter().find(|f| f.is_test).unwrap();
    assert_eq!(
        hit.via,
        ["a.js", "b.cjs", "c.js", "d.js", "test/use.unittest.js"]
    );
    assert!(trace(&d, "a.js#work", 3).candidate_tests.is_empty());
}

#[test]
fn commonjs_callable_and_class_aliases_follow_actual_usage() {
    let d = fixture(&[
        (
            "a.js",
            "class Worker { run(){} stop(){} } module.exports = Worker;",
        ),
        ("call.js", "module.exports = function execute() {};"),
        (
            "yes.test.js",
            "const W=require('./a'); const instance = new W(); instance.run();",
        ),
        (
            "no.test.js",
            "const W=require('./a'); const instance = new W(); instance.stop();",
        ),
        ("call.test.js", "require('./call')();"),
        ("dynamic.test.js", "const x = require(path); x.run()"),
    ]);
    assert_eq!(
        trace(&d, "a.js#Worker.run", 1).candidate_tests,
        ["yes.test.js"]
    );
    assert_eq!(
        trace(&d, "call.js#execute", 1).candidate_tests,
        ["call.test.js"]
    );
}

#[test]
fn commonjs_local_reexport_preserves_the_whole_value() {
    let d = fixture(&[
        ("rule.js", "module.exports = { create(){} };"),
        (
            "forward.js",
            "const rule = require('./rule'); module.exports = rule;",
        ),
        ("forward.test.js", "const r=require('./forward'); run(r);"),
    ]);
    assert_eq!(
        trace(&d, "rule.js#create", 2).candidate_tests,
        ["forward.test.js"]
    );
}

#[test]
fn default_object_member_reaches_axios_style_instance_test() {
    let d=fixture(&[
        ("lib/utils.js","const toJSONObject = o => o; const other = () => {}; export default {toJSONObject, copy:toJSONObject, other};"),
        ("lib/core/Problem.js","import tools from '../utils.js'; class Problem { toJSON(){return tools.toJSONObject(this.config)} } export default Problem;"),
        ("tests/core.test.js","import Problem from '../lib/core/Problem.js'; const error=new Problem(); error.toJSON();"),
        ("alias.test.js","import u from './lib/utils'; u.copy({});"),
        ("wrong.test.js","import u from './lib/utils'; u.other();"),
        ("computed.test.js","import u from './lib/utils'; u[key]();"),
    ]);
    assert_eq!(
        trace(&d, "lib/utils.js#toJSONObject", 1).candidate_tests,
        ["alias.test.js"]
    );
    let r = trace(&d, "lib/utils.js#toJSONObject", 2);
    assert_eq!(r.candidate_tests, ["alias.test.js", "tests/core.test.js"]);
    let target = r
        .impacted_files
        .iter()
        .find(|f| f.file == "tests/core.test.js")
        .unwrap();
    assert_eq!(
        target.via,
        ["lib/utils.js", "lib/core/Problem.js", "tests/core.test.js"]
    );
}

#[test]
fn later_export_keys_and_spreads_can_hide_earlier_default_bindings() {
    let d=fixture(&[
        ("utils.ts","const hidden=()=>0, keep=()=>1; export default { hidden, ...opts, keep, old: hidden, old: 42 };"),
        ("hidden.test.ts","import api from './utils'; api.hidden(); api.old();"),
        ("keep.test.ts","import api from './utils'; api.keep();"),
    ]);
    assert!(trace(&d, "utils.ts#hidden", 1).candidate_tests.is_empty());
    assert_eq!(
        trace(&d, "utils.ts#keep", 1).candidate_tests,
        ["keep.test.ts"]
    );
}
