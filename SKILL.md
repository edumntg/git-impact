---
name: git-impact
description: Semantic Git diff, symbol-level blast-radius analyzer, and symbol commit history for AI agents. Use instead of raw git diff/log/grep when reasoning about change impact and which tests to run.
---

# git-impact

Analyze Git changes by AST symbol rather than raw text hunks.

## Commands

1. **Semantic diff** (lists added, removed, modified, and signature-changed symbols):
   ```bash
   git-impact diff [--base HEAD|main] [--staged] --json
   ```
2. **Blast-radius & impacted test discovery** (finds downstream files and candidate test files referencing changed symbols):
   ```bash
   git-impact blast-radius [--base HEAD|main] [--staged] --json
   ```
   Key JSON fields: `changed_symbols`, `impacted_files`, `candidate_tests`.
3. **Symbol-scoped commit history** (commits touching a specific function/class/struct):
   ```bash
   git-impact history <file> --symbol <QualifiedId> --limit 5 --json
   ```

Pass `--repo <dir>` to target a repository outside the current working directory.
Supports Rust (`.rs`), Python (`.py`), JS/TS (`.js`, `.jsx`, `.ts`, `.tsx`), and Go (`.go`).
