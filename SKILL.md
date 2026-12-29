---
name: git-impact
description: Semantic Git status, AST symbol diff, proactive/diff blast-radius analyzer, symbol history, and compact blame for AI agents.
---

# git-impact

Reason about Git state, symbol changes, and downstream blast radius in milliseconds.

For CommonJS, query the defining file and local name. Inspect whole-module consumers separately from property reads. Treat dynamically selected exports as uncertain. Use candidate tests for prioritization. Always run the full suite before relying on coverage.

## Commands

1. **Compact repo status**:
   ```bash
   git-impact status --json
   ```
2. **Semantic AST diff** (`added`, `removed`, `modified`, `signature_changed`, `moved`):
   ```bash
   git-impact diff [--base HEAD|main] [--range A..B] [--staged] --json
   ```
3. **Blast radius & candidate test discovery** (from current diff OR proactively before editing via `--symbol`):
   ```bash
   git-impact blast-radius [--base main] [--staged] --json
   git-impact blast-radius --symbol validate_token --json
   git-impact blast-radius --symbol 'pkg/auth.py#validate_token' --resolved-only --max-depth 3 --json
   ```
   Read `via`, `depth` and `evidence` for the strongest path. Check `imported_symbols` to distinguish direct imports from calls via another function. Name-only guesses are direct hints. Use `GIT_IMPACT_NO_CACHE=1` for a read-only scan. Use `--staged` for the index or `--range A..B` for the tree at B. Run the full suite before shipping.
4. **Symbol or line-range commit history**:
   ```bash
   git-impact history <file> --symbol <QualifiedId> --limit 5 --json
   git-impact history <file> --lines 10:40 --limit 5 --json
   ```
5. **Compact symbol or line-range blame summary** (grouped by commit owner):
   ```bash
   git-impact blame <file> --symbol <QualifiedId> --json
   git-impact blame <file> --lines 10:40 --json
   ```

Pass `--repo <dir>` to target another directory. Supports Rust, Python, JS/TS/TSX, and Go.

Prefer a qualified target such as `src/api.py#Worker.run`, `src/client.ts#Client.send` or `render/reader.go#Reader.Render`. When no tests resolve, inspect `suggested_tests` separately and validate the candidates. Raise `--max-depth` if callers cross modules.
