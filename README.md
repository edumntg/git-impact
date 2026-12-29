# git-impact

**A semantic Git context and symbol-level blast-radius engine built exclusively for AI agents, written in Rust.**

> **For AI Agents:** See [`SKILL.md`](./SKILL.md) for compact, zero-fluff usage instructions.

---

## Why This Exists

Standard `git` commands (`git diff`, `git log`, `git blame`) were designed for human developers reading terminal output:

1. **No Symbol Awareness:** `git diff` shows line-by-line text hunks, not *which functions, structs, or signatures* were added, modified, or broken.
2. **Missing Blast Radius:** When an agent edits a function, `git` cannot tell it which downstream files or test suites reference that symbol.
3. **Noisy History:** Fetching context with `git log` dumps commit boilerplate and unrelated diffs instead of concise symbol-scoped history.

## The Solution

`git-impact` combines fast Git plumbing with parallel `tree-sitter` AST parsing (Rust, Python, JS/TS, Go):

- **Compact Repo Status (`status`):** Branch, HEAD commit, clean flag, and staged/modified/deleted/renamed/untracked file lists without human boilerplate hints.
- **Semantic Diff (`diff`):** Classifies every changed AST symbol across working tree, `--staged`, `--base`, or `--range A..B` as `added`, `removed`, `modified`, `signature_changed`, or `moved` (via `git mv`).
- **Proactive & Diff Blast Radius (`blast-radius`):** Scans the repository in parallel for references to changed symbols—or proactively before editing via `--symbol <name>`—and flags `candidate_tests`.
- **Symbol & Line-Range History & Blame (`history`, `blame`):** Returns compact commit history or grouped commit ownership blame for an exact symbol or `--lines START:END`.

## When to use it

Use a lookup if its result could change what you inspect or test. A shared API or a re-export with unclear consumers is a good reason to query. Skip it for a local fix when you already know the affected code and test.

```sh
# A few candidate tests for a known definition
git-impact blast-radius --symbol 'lib/helpers/throttle.js#throttle' --tests-only --limit 3 --resolved-only

# Tests and callers from staged changes
git-impact blast-radius --staged --compact --max-depth 2 --resolved-only
```

Compact views show at most **five paths and 2 KiB** by default. `--limit 1..50` sets the path limit. Both `--tests-only` and `--limit` imply `--compact`. The byte ceiling also applies to compact JSON. Each view stops at the last complete record that fits. `omitted` counts eligible paths hidden by those limits after filtering. The graph still runs over the selected snapshot.

Resolved paths come before name-only guesses, with tests first within each group. Shorter paths win ties, followed by filename. A `+2` suffix means two file crossings. A question mark marks a name-only match. If no test is found, the top `[SUGGESTED]` hint appears before callers. Suggestions remain separate from graph evidence.

Set `GIT_IMPACT_COMPACT=1` in an agent's environment to shorten text output from `blast-radius`. Use `--full` to see complete dependency chains. Plain `--json` keeps the existing schema even with that environment variable. Explicit compact JSON returns `symbols` (count), `omitted` and `entries` with `kind`, `file`, `evidence` and optional `depth`.

On [six pinned JavaScript queries](bench/js/README.md#context-and-optional-use), compact text used 369 output tokens versus 1,393 for full text. Tests-only used 212. All four existing target tests stayed visible. Those counts cover CLI output only.

[Optional-use benchmark](bench/js/README.md#optional-use-results) · None of the 24 repair attempts with access used git-impact. Differences between groups cannot be attributed to the compact renderer. Agents also skipped it in all six test-selection exercises with access.

## Current behavior

By default, `blast-radius` compares HEAD to the working tree including staged edits. `--staged` builds the graph from the index. `--range A..B` reads B, and `A...B` compares B with the merge base. A proactive `--symbol path#name` limits the starting definition to one repository-relative file.

The graph follows local callers and up to three file crossings by default. It handles Python packages and relative imports, relative JS/TS imports, re-exports and static CommonJS bindings, Rust module paths and grouped imports, and Go package references within a root module. Aliases can carry a change through multiple callers. Cycles terminate.

### JavaScript and CommonJS

A relative literal `require` can carry a whole export, a property or a destructured alias. The graph follows `exports.name`, `module.exports`, object methods and direct re-exports. For example, in ESLint a helper called by a returned visitor can reach the test that passes the entire rule to `RuleTester`.

```sh
# In the ESLint checkout for issue 21677
git-impact blast-radius --symbol 'lib/rules/no-unused-private-class-members.js#isWriteOnlyAssignment' --max-depth 2 --resolved-only
```

The two ESLint tests in the [JavaScript benchmark](bench/js/README.md) now have import paths. Earlier versions returned them as suggestions. Computed keys, dynamic paths, reassigned exports and shadowed bindings remain uncertain. Files ending in `.unittest.js` also count as tests.

For ES default object literals, `export default { copy: serialize }` connects `utils.copy()` to the local `serialize` definition. In Axios this allows a two-hop query from `lib/utils.js#toJSONObject` to reach the AxiosError unit test. See [agent outcomes and limits](https://github.com/edumntg/git-impact/pull/6).

### Reading the results

Each hit includes `depth`, an example file path in `via` and the strongest `evidence`. For example, a two-hop change may reach `tests/test_api.py` via `pkg/billing.py → pkg/service.py → tests/test_api.py`. Use `--resolved-only` to keep import and package paths and exclude direct name-only guesses. Guesses never propagate.

For direct hits, `imported_symbols` shows which names actually crossed the file boundary. A change to CPython’s `quote_plus` can also affect consumers of its local caller `urlencode`. The text report distinguishes the two. Python lookup includes the root, `src/` and `Lib/`. One-hop, path-scoped Python queries in resolved mode prefilter likely importers while retaining module paths for shadowing and local callers.

```bash
# Run in a CPython checkout
GIT_IMPACT_CACHE_STATS=1 git-impact blast-radius --symbol 'Lib/urllib/parse.py#quote_plus' --max-depth 1 --resolved-only
```

The disposable parser cache lives in the Git directory under `git-impact-v1/`. Parsed identifiers and bindings are keyed by path and validated against source contents. The graph is resolved again against the chosen snapshot, including changed and removed files. Source reads and hashing still run on warm queries. Damaged entries are rebuilt. Set `GIT_IMPACT_NO_CACHE=1` to skip cache reads and writes. You can remove the directory when idle.

Working files, staged blobs and committed revisions share a decoder for UTF-8, Unicode byte order marks and common Python coding declarations including Latin-1 and KOI8-R. Unrecognized malformed sequences use the Unicode replacement character, so affected names may be incomplete.

Candidate tests are a starting point. A static import can be unused. Shadowing, wildcard exports, custom module roots, workspace aliases, dynamic imports and runtime dispatch can cause misses or extra hits. Run the full suite before shipping.

**Verification** · [Graph and snapshot tests](tests/graph.rs) · [Regression cases](tests/reliability.rs) · [CI runs](https://github.com/edumntg/git-impact/actions/workflows/test.yml)

### Following a method

```bash
git-impact blast-radius --symbol 'src/service.py#Worker._validate' --max-depth 1 --resolved-only
git-impact blast-radius --symbol 'src/service.py#Worker._validate' --max-depth 3 --json
git-impact blast-radius --symbol 'render/reader.go#Reader.Render' --resolved-only
git-impact blast-radius --symbol 'src/client.ts#Client.send' --resolved-only
```

Qualified queries keep same-named methods on different classes separate. The graph follows local `self` and `cls` calls, imported class aliases and direct calls such as `Worker().run()`. Each file crossing consumes one level. Dynamic receiver types can still hide callers.

The parser can follow a nearby assignment such as `w = Worker()` in Python, `const w = new Worker()` in JS/TS or `w := &Worker{}` in Go. It looks back up to 64 statements in the same block, stopping at an intervening mention of that variable. Go method receivers, JS/TS `this` calls, relative imports with aliases and colocated files like `src/client/test.ts` also contribute edges. This is syntax-based analysis. Inheritance, factories, shadowing and control flow can cause missed or extra matches.

When no test is reached, a single-language query also searches test paths and whole identifiers for module, symbol and caller clues in the selected snapshot. JS and TS share one search group. At most five ranked paths appear under `[SUGGESTED]` or `suggested_tests` with reasons. These hints never enter `impacted_files` or `candidate_tests`. Inspect a hint before choosing a test. An empty graph does not prove a change is safe.

[Graph regressions](tests/graph.rs) · [CI](https://github.com/edumntg/git-impact/actions/workflows/test.yml)


## Measuring output

The fixture produced 4,498 bytes with `git diff -U0`, 3,330 for the symbol diff and 9,340 for the JSON impact report. Compare the symbol summary with `git diff -U0`. The full impact report can be larger because it adds references and test paths.

These are sample output sizes from a macOS release build. The scripts use Python 3 to measure elapsed time and bytes, check exit codes and estimate tokens at four bytes each. Measure full tasks separately to evaluate cost or success rates. [Earlier measurements](https://github.com/edumntg/git-impact/blob/426bdb650814308bc9071164d7ff2aab6f6b54c2/README.md#benchmarks-before-vs-after)

## Installation

Requires a current stable Rust toolchain and `git`.

```bash
git clone https://github.com/edumntg/git-impact.git
cd git-impact

# Option A: install directly into Cargo's bin directory (~/.cargo/bin)
cargo install --path .

# Option B: build release binary and copy into PATH
cargo build --release
install -m 755 target/release/git-impact ~/.local/bin/git-impact

# Verify installation
git-impact --version
```

## Usage

```bash
# Compact repository status
git-impact status --json

# Summarize working-tree, staged, or revision-range changes by AST symbol
git-impact diff --json
git-impact diff --range HEAD~5..HEAD --json

# Proactive blast-radius check BEFORE editing a symbol, or from current diff
git-impact blast-radius --symbol compute_blast_radius --json
git-impact blast-radius --base main --json
git-impact blast-radius --symbol 'src/git.rs#snapshot' --max-depth 2 --resolved-only --json
git-impact blast-radius --staged --max-depth 1 --json

# Compact commit history or blame summary for a single symbol or line range
git-impact history src/impact.rs --symbol compute_blast_radius --limit 5 --json
git-impact blame src/impact.rs --symbol compute_blast_radius --json
```

## Testing & Verification

```bash
# Run end-to-end tests in a real temporary Git repository
cargo test

# Quick live smoke test on this repository
git-impact history src/impact.rs --symbol compute_blast_radius --json

# Run reproducible benchmarks (controlled refactor + real BurntSushi/ripgrep history)
./bench/benchmark.sh
./bench/benchmark_real.sh
```

## Integrating with AI Agents & Harnesses

### 1. Skills-Compatible Agents (Antigravity, Claude Code, Codex CLI)

Install [`SKILL.md`](./SKILL.md) into your agent's skills directory once `git-impact` is on `PATH`:

```bash
# Antigravity
mkdir -p ~/.gemini/antigravity/skills/git-impact && cp SKILL.md ~/.gemini/antigravity/skills/git-impact/

# Claude Code
mkdir -p ~/.claude/skills/git-impact && cp SKILL.md ~/.claude/skills/git-impact/

# Codex CLI
mkdir -p ~/.codex/skills/git-impact && cp SKILL.md ~/.codex/skills/git-impact/
```

### 2. Instruction-File Harnesses (`AGENTS.md`, `CLAUDE.md`, Cursor, Windsurf, Cline)

```markdown
- Decide whether an impact lookup would help. Skip it when the callers and tests are clear.
- For uncertain dependencies, try `git-impact blast-radius --symbol 'FILE#NAME' --compact --resolved-only`. Use `--tests-only` to focus on tests. Expand only if needed.
```

### 3. Custom Agent Harnesses / CI Review Pipelines

```python
import json, subprocess

def get_blast_radius(repo: str = ".", base: str = "main") -> dict:
    res = subprocess.run(
        ["git-impact", "--repo", repo, "blast-radius", "--base", base, "--json"],
        capture_output=True, text=True, check=True,
    )
    return json.loads(res.stdout)
```
