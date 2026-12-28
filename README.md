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

## Current behavior

`blast-radius` visits identifier nodes, including short names, Unicode and interpolated expressions. It skips comments, literal text and declaration names. For direct Python imports it checks for a separate local definition. The default diff compares HEAD with the working tree, including staged changes.

Treat candidate tests as a starting point. The scan uses the current checkout and cannot resolve every alias, dynamic dispatch or transitive dependency. Keep the full test suite as the final check.

**Verification** · 5 tests passed on macOS and Linux. [Regression cases](tests/reliability.rs) · [CI runs](https://github.com/edumntg/git-impact/actions/workflows/test.yml)

## Measuring output

The fixture produced 4,498 bytes with `git diff -U0`, 3,330 for the symbol diff and 9,189 for the JSON impact report. Compare the symbol summary with `git diff -U0`. The full impact report can be larger because it adds references and test paths.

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
git-impact blast-radius --symbol go --json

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
- Before running tests or opening a PR, run `git-impact blast-radius --json` to see changed symbols, impacted callers, and `candidate_tests`.
- Use `git-impact history <file> --symbol <Id> --json` instead of raw `git log -p` to understand why a function changed.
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
