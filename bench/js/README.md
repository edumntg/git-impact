# JavaScript issue benchmark

The [six cases](cases.json) pin the public issue number, base, upstream fix, query and any test files changed by the fix that already existed at the base. Fixed queries measure retrieval and output size. Independent agents measure task outcomes.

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

## Context and optional use

The six pinned two-hop queries produced the following totals. The standard text view matched the [pre-change binary](https://github.com/edumntg/git-impact/commit/d757e6f36be4a3302079726243603e0f3a93ef61) byte for byte. All four pre-existing target tests remained visible. The two webpack fixes added new fixtures, so the retrieval denominator stays at four.

| Text view | Bytes | Output tokens | Existing targets |
|---|---:|---:|---:|
| Full | 5,318 | 1,393 | 4/4 |
| Compact | 1,257 | 369 | 4/4 |
| Tests only | 750 | 212 | 4/4 |

The counts use `tiktoken==0.14.0` with `o200k_base` on stdout including newlines. This measures one command per case. A full agent turn also includes prompts, file reads, commands, test logs, cached inputs and generated tokens. The compact view can hide relevant paths. Check the omitted count before relying on it.

A separate stress sample of three shared symbols produced 3,798 full, 217 compact and 235 tests-only tokens. The tests-only view can include more suggestions than the mixed view when no test is resolved. No retrieval score is assigned to that sample.

```sh
# Run at the repository root after cargo build --release
python3 -B bench/js/context_probe.py --binary target/release/git-impact --fetch
# With tiktoken available, add --tokens. Compare against a previous binary with
# --baseline PATH, use --shared for the stress sample or --save DIR for stdout.
```

For the optional-use study, group A has ordinary tools. B and C have identical instructions and access to the previous and current binaries respectively. The sole additional instruction in both groups is

> Optional CLI on PATH: git-impact blast-radius --symbol 'FILE#NAME' --max-depth 2 --resolved-only. Use it only if unclear callers or test coverage justify a dependency lookup. Skip it when the relevant tests and callers are already clear. Decide for yourself.

Only C sets `GIT_IMPACT_COMPACT=1`. Agents can ignore the CLI. The repository skill is not loaded. Agent results count all assigned sessions including skips, with tool use reported separately. The historical study below required a lookup and used different builds.

### Optional-use results

None of the 24 repair attempts with access used git-impact. Differences between groups cannot be attributed to the compact renderer. Agents also skipped it in all six test-selection exercises with access. [Per-session measurements](optional-sessions.csv) include skipped lookups and patches that failed verification. Commands in 36/36 repair sessions included `rg`. The `rg_blocks` column counts command blocks containing that command, including combined shell commands.

| Arm | Passed | Used CLI | Seconds | Tokens | Cached input | Est. USD | Calls |
|---|---:|---:|---:|---:|---:|---:|---:|
| A · Control | 4/12 | — | 277.11 | 1,707,155 | 1,573,100 | 0.03324 | 87 |
| B · Previous, optional | 4/12 | 0 | 265.15 | 1,680,134 | 1,539,518 | 0.03329 | 84 |
| C · Compact, optional | 5/12 | 0 | 286.46 | 1,649,283 | 1,503,861 | 0.03341 | 81 |

| Historical repair | A | B | C |
|---|---:|---:|---:|
| [axios #11338](https://github.com/axios/axios/issues/11338) | 0/2 | 0/2 | 0/2 |
| [eslint #21677](https://github.com/eslint/eslint/issues/21677) | 2/2 | 2/2 | 2/2 |
| [axios #11145](https://github.com/axios/axios/issues/11145) | 0/2 | 0/2 | 0/2 |
| [eslint #21733](https://github.com/eslint/eslint/issues/21733) | 2/2 | 2/2 | 2/2 |
| [webpack #24500](https://github.com/webpack/webpack/issues/24500) | 0/2 | 0/2 | 0/2 |
| [webpack #24593](https://github.com/webpack/webpack/issues/24593) | 0/2 | 0/2 | 1/2 |

All three groups passed the ESLint cases and failed the Axios cases. The only additional pass in C came from a single webpack #24593 attempt that skipped git-impact.

Each arm had two attempts per issue. We used Codex CLI 0.179.0 with GPT-6 Luna, medium reasoning effort and four minutes per attempt. The same six bases and regression checks as the earlier study were used. The first eight runs used A or B while the CLI was being built. A second pass reversed the assignment matrix. The runs were serial. Machine load, caching, service latency and ordering can affect the measurements.

### Separate read-only exercise

After seeing early skips, we ran three additional exercises per arm. Agents had to identify the consumer and test for Axios error serialization, three ESLint rules and their tests for a line-position helper, and the webpack printer consumer and contract test. We checked these paths against the source files independently of git-impact. These exercises measure test selection only. They are excluded from the repair results.

| Arm | Passed | Used CLI | Seconds | Tokens | Cached input | Est. USD | Calls |
|---|---:|---:|---:|---:|---:|---:|---:|
| A · Control | 3/3 | — | 25.78 | 114,163 | 96,600 | 0.00291 | 5 |
| B · Previous, optional | 3/3 | 0 | 19.05 | 86,841 | 65,603 | 0.00292 | 3 |
| C · Compact, optional | 3/3 | 0 | 17.08 | 85,934 | 65,603 | 0.00282 | 3 |

Times and counts are totals. Time covers each agent turn and its own checks, excluding setup and independent grading. Calls are completed agent tool calls, which may group shell commands. A use requires recorded git-impact output. Tokens sum input (including cache) and output. [Standard short-context API rates](https://developers.openai.com/api/docs/pricing/) of $0.10 per million fresh input tokens, $0.01 cached and $0.50 output give a cost estimate. Actual billing is unknown. With six historical issues and three exploratory exercises, avoid inferring a general speedup from these results.

## Can an agent fix the issue? (Earlier study)

Each session gets a clean, single-snapshot copy, the initial issue text, preinstalled dependencies and a four-minute budget. No project history, network, reference fixes or new tests are provided. Only existing production JavaScript files under `lib/` may change. Project-specific agent instructions are excluded from the webpack snapshots. Agents may run local tests and in-memory reproductions.

- A uses ordinary shell and editing tools.
- B also uses the baseline git-impact.
- C uses the [CommonJS build](https://github.com/edumntg/git-impact/commit/02078a4032cd82d3cc3646135f66d992aa503033) with the same instructions as B.

The tool prompt asks for a two-hop resolved query on a relevant symbol of the agent's choice. The fixed symbols above are never supplied. Each case runs twice per arm. Sessions run serially with reversed ordering in the second round. The first round ran A/B before C. One interrupted session hit the usage limit before it returned token counts and was restarted on a fresh copy. Only completed sessions are scored. Treat time and cache differences cautiously.

A separate checkout receives only the patch and the upstream regression tests. A passing run must have a production patch and pass the following checks.

- Axios runs the updated throttle or AxiosError unit file with Vitest.
- ESLint runs the updated rule file with Mocha.
- webpack 24500 runs the local minifier against both changed fixtures, checks that the output parses and compares its console output to the original under two option sets.
- webpack 24593 compiles and executes the upstream fixture with module concatenation on and off, checking side effects and the inlined export.

Each check failed on the clean base and passed with the upstream production change. These are focused regressions. A passing patch can still have side effects elsewhere. Two repetitions on six selected issues cannot establish a general productivity gain.

[Agent results and validation](https://github.com/edumntg/git-impact/pull/6) report elapsed agent time, tokens including cached inputs, estimated API equivalent, completed tool calls and verified fixes. The model was GPT-6 Luna with medium reasoning effort in Codex CLI 0.179.0. A session stays in its assigned group even if the agent skips the requested query. The evaluation clock excludes checkout preparation and independent grading.

## Follow-up prompted by Axios

In [Axios 11145](https://github.com/axios/axios/issues/11145), agents also queried the serializer helper in `utils.js`. The baseline and the CommonJS build suggested the error test but missed the import path. A separate fix follows static properties and aliases of ES default object literals. Replaying the same query now reaches `lib/core/AxiosError.js` and then `tests/unit/core/AxiosError.test.js`. All six original candidate lists remain unchanged.

```sh
python3 bench/js/probe.py --binary target/release/git-impact --fetch --axios-helper
```

The follow-up uses the final build for two more sessions per Axios issue. Keep these four runs separate from the original 36. This query was chosen after observing the agents.
