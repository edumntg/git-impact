# JavaScript issue benchmark

The [six cases](cases.json) pin the public issue number, base, upstream fix, query and any test files changed by the fix that already existed at the base. The two experiments answer different questions.

## Can the graph find a relevant existing test?

From the repository root, run the scoring tests and fetch each public base into a disposable directory. No agent, package install or external project code execution is needed for this probe. The webpack checkouts contain over 120,000 files each. To limit the download, append `--issue 21677` or use `--snapshots DIR` instead of `--fetch` with clean base checkouts named by issue number.

```sh
cargo build --release
python3 -B -m unittest discover -s bench/js
python3 bench/js/probe.py --binary target/release/git-impact --fetch
```

Each query uses `--max-depth 2 --resolved-only` with the parser cache disabled. Rebuild at [the baseline](https://github.com/edumntg/git-impact/commit/1659b4663927bdad365bf6379d7c52782c322bb6) in another directory and change `--binary` for comparison.

| Issue | Baseline candidates | Current candidates | Existing target found, baseline → current |
|---|---:|---:|---|
| [Axios 11338](https://github.com/axios/axios/issues/11338) | 2 | 2 | yes → yes |
| [Axios 11145](https://github.com/axios/axios/issues/11145) | 1 | 1 | yes → yes |
| [ESLint 21677](https://github.com/eslint/eslint/issues/21677) | 0 | 2 | hint → yes |
| [ESLint 21733](https://github.com/eslint/eslint/issues/21733) | 0 | 2 | hint → yes |
| [webpack 24500](https://github.com/webpack/webpack/issues/24500) | 0 | 3 | new fixtures |
| [webpack 24593](https://github.com/webpack/webpack/issues/24593) | 0 | 2 | new fixtures |

Counting only paths in `candidate_tests`, the relevant file appeared in 2/4 baseline and 4/4 current queries. Both missing files were already suggested by the baseline. The extra webpack candidates are leads. These counts cannot establish precision, runtime coverage or whether the query was easy to choose.

## Can an agent fix the issue?

Each session gets a clean, single-snapshot copy, the initial issue text, preinstalled dependencies and a four-minute budget. No project history, network, reference fixes or new tests are provided. Only existing production JavaScript files under `lib/` may change. Project-specific agent instructions are excluded from the webpack snapshots. Agents may run local tests and in-memory reproductions.

- A uses ordinary shell and editing tools.
- B also uses the baseline git-impact.
- C uses the current git-impact with the same instructions as B.

The tool prompt asks for a two-hop resolved query on a relevant symbol of the agent's choice. The fixed symbols above are never supplied. Each case runs twice per arm. Sessions run serially with reversed ordering in the second round. The first round ran A/B before C. Treat time and cache differences cautiously.

A separate checkout receives only the patch and the upstream regression tests. A passing run must have a production patch and pass the following checks.

- Axios runs the updated throttle or AxiosError unit file with Vitest.
- ESLint runs the updated rule file with Mocha.
- webpack 24500 runs the local minifier against both changed fixtures, checks that the output parses and compares its console output to the original under two option sets.
- webpack 24593 compiles and executes the upstream fixture with module concatenation on and off, checking side effects and the inlined export.

Each check failed on the clean base and passed with the upstream production change. These are focused regressions. A passing patch can still have side effects elsewhere. Two repetitions on six selected issues cannot establish a general productivity gain.

