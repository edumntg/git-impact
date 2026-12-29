---
name: git-impact
description: Optional Git dependency lookup for uncertain callers, indirect tests and symbol history in Rust, Python, JS/TS and Go.
---

# git-impact

Decide whether a lookup will change your next step. Skip it for a local fix with known callers and an obvious test. No lookup is required before editing, testing or opening a PR.

For a shared API, re-export or unclear test path, start with one narrow query. Choose the smallest useful view.

```sh
git-impact blast-radius --symbol 'src/api.py#Worker.run' --tests-only --limit 3 --resolved-only
git-impact blast-radius --symbol 'lib/client.js#send' --compact --max-depth 2 --resolved-only
```

Use a repository-relative file and local symbol name. For a pending diff, omit `--symbol`. Select `--staged` or `--range A..B` if appropriate. Stop when you can choose the next test. Use `--full` for dependency chains only when needed.

`+N` counts file crossings. A `?` marks a name-only match. `[SUGGESTED]` marks a search hint. Verify candidates and run relevant tests even if the report is empty.

For other questions, choose a single command such as `git-impact status`, `git-impact diff --staged`, `git-impact history FILE --symbol ID --limit 3` or `git-impact blame FILE --lines 10:25`. Pass `--repo DIR` to select another checkout.
