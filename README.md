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

- **Semantic Diff (`diff`):** Classifies every changed AST symbol as `added`, `removed`, `modified`, or `signature_changed` with old/new signatures.
- **Blast Radius & Test Discovery (`blast-radius`):** Scans the repository in parallel (`rayon` + `ignore`) for references to changed symbols and flags `candidate_tests`.
- **Symbol-Scoped History (`history`):** Resolves a symbol's exact line span via `tree-sitter` and returns only the compact commits that touched it.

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

## Usage

```bash
cargo build --release

# Summarize working-tree or branch changes by AST symbol
git-impact diff --json

# Find downstream references and candidate tests impacted by current changes
git-impact blast-radius --base main --json

# Compact commit history for a single symbol
git-impact history src/symbols.rs --symbol resolve_symbol --limit 5 --json
```

## Testing

```bash
cargo test
./bench/benchmark.sh
```
