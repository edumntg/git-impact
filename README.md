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

## v0.2 Speed Optimizations (v0.1 → v0.2)

`v0.2` replaces sequential per-file `git show` subprocesses with a single persistent `git cat-file --batch` pipe, adds parallel Rayon diffing with thread-local `-O3` `TSParser` pools and `set_included_ranges` leaf-body skeleton skipping, and replaces `N` per-symbol regex loops with a single-pass O(file_bytes) identifier scanner + 256-entry first-byte bitmap:

| Operation on `BurntSushi/ripgrep` (`HEAD~15..496a9db`) | `v0.1` Latency | `v0.2` Latency | Speedup |
| --- | --- | --- | --- |
| `git-impact diff --base HEAD~15` | 309.42 ms | **91.16 ms** | **3.39x faster** |
| `git-impact blast-radius --base HEAD~15 --json` | 366.97 ms | **103.53 ms** | **3.54x faster** |

## Benchmarks (Before vs. After)

### 1. Real-World Open-Source Benchmark (`BurntSushi/ripgrep`)

Measured using [`bench/benchmark_real.sh`](./bench/benchmark_real.sh) on real commit range `HEAD~15..496a9db` of [`BurntSushi/ripgrep`](https://github.com/BurntSushi/ripgrep):

| Operation | Before (Raw `git`) | After (`git-impact`) | Savings |
| --- | --- | --- | --- |
| Diff over 15 commits (`git diff HEAD~15` vs `git-impact diff`) | 47 ms, ~21,845 tokens | **382 ms, ~1,890 tokens** | **91.3% fewer tokens (11.6x)** |
| Blast radius + candidate tests (`git-impact blast-radius --json`) | Multiple `git` + `rg` calls | **413 ms, ~7,172 tokens** | Single-call symbol + caller + test graph |
| Symbol history (`git log -n 5 -p searcher/mod.rs` vs `git-impact history`) | 8 ms, ~12,047 tokens | **24 ms, ~67 tokens** | **99.4% fewer tokens (179.8x)** |

### 2. Controlled Multi-Function Refactor Benchmark

Measured using [`bench/benchmark.sh`](./bench/benchmark.sh) on a 40-function Rust repository with signature and body edits across functions:

| Operation | Latency | Output Size | Est. Tokens (~4B/tok) | Notes |
| --- | --- | --- | --- | --- |
| Before: raw `git diff` | 7 ms | 5,273 bytes | ~1,319 tokens | Raw line hunks, no symbol or caller info |
| After: `git-impact diff` | **17 ms** | **3,329 bytes** | **~833 tokens** | **36.8% fewer tokens**, classified by symbol & signature change |
| After: `git-impact blast-radius --json` | **22 ms** | 9,180 bytes | ~2,295 tokens | Single-call diff + repo-wide caller scan + candidate tests |

## Installation

Requires Rust (`rustc` / `cargo` 1.75+) and `git`.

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
