# git-impact

**A semantic Git context and symbol-level impact engine built exclusively for AI agents, written in Rust.**

---

## Why This Exists

Standard `git` commands (`git diff`, `git log`, `git blame`) were designed for human developers reading terminal output:

1. **No Symbol Awareness:** `git diff` shows line-by-line text hunks, not *which functions, structs, or public interfaces* were modified or broken.
2. **Missing Blast Radius:** When an agent edits a function, `git` cannot tell it which downstream files, modules, or test suites depend on that symbol.
3. **Noisy History:** Fetching context with `git log` or `git blame` dumps commit hashes, author emails, and formatting noise instead of concise architectural rationale.

## The Solution

`git-impact` combines pure-Rust Git inspection (`gix` / `git2`) with `tree-sitter` symbol indexing to answer the exact questions coding agents ask before and after making changes:

- **Semantic Diffs:** Summarize working-tree or branch diffs by symbol (`modified fn parse_config`, `added field User::role`, `removed impl Display for Error`) rather than raw line offsets.
- **Blast Radius Analysis:** Given a diff or commit range, compute which files and symbols reference the changed definitions—and which tests are most relevant to run.
- **Token-Compact History:** Distill `blame` and `log` into minimal, structured JSON explaining *why* a symbol changed recently without dumping full patches.
- **Conflict Pre-Diagnosis:** Structure merge conflicts by affected symbol and side-by-side semantic intent rather than raw `<<<<<<<` markers.

## Planned Interface

```bash
# Summarize staged/unstaged changes by symbol instead of raw text hunks
git-impact diff --semantic --json

# Find downstream references and candidate tests affected by current changes
git-impact blast-radius --base main --json

# Compact history for a specific symbol
git-impact history src/lib.rs --symbol Engine::run --limit 5 --json
```

## Why Rust

- **Native Git & AST Performance:** Combining `gitoxide` (`gix`) with `tree-sitter` and `rayon` allows walking commit trees and parsing changed files in parallel in milliseconds.
- **Zero External Dependencies:** Works anywhere as a single binary without spawning dozens of `git` subprocesses.

## Roadmap

- [ ] **Phase 1 (MVP):** Semantic working-tree and commit-range diffing (`tree-sitter` + `gix`/`git2`) with compact JSON output.
- [ ] **Phase 2:** Cross-file reference & test-impact graph for Rust, TypeScript, Python, and Go.
- [ ] **Phase 3:** Semantic merge-conflict analyzer and MCP server mode.
