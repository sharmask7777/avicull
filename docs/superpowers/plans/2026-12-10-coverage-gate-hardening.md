# Coverage Gate Hardening (Option 2: aggressive gate with explicit exclusions)

## Status

- **A (done):** thresholds raised. Python `fail_under` 80 → 95 (`pyproject.toml`,
  `scripts/verify_python.sh`, `CONTRIBUTING.md`, `AGENTS.md`, `scripts/verify.sh`). Rust gains
  `--fail-under-lines`, `--fail-under-regions`, and `--fail-under-functions` gates
  (`.githooks/pre-push`, `.github/workflows/pr_checks.yml`, `CONTRIBUTING.md`, `REVIEW.md`,
  `AGENTS.md`).
- **B (done):** CLI command bodies moved into `src/cli_runtime.rs`; `src/main.rs` is now the
  argument parser, update notice, dispatcher, and the `mount`/`unmount` daemons. Nineteen
  in-process tests in `tests/test_suite/test_cli_runtime.rs` exercise scan, report (json/csv/
  table/fallback), relink, clean, correct, location, models, render-catalog, and
  create-mock-dataset.

## Measurements

Both gating invocations run with `AVICULL_NO_UPDATE_CHECK=1`, because every spawned `avicull`
subprocess otherwise performs a live GitHub release check; with the check enabled the same source
produced 84.08% and 84.13% lines across runs, with the check disabled three consecutive
clean-workspace runs produced identical totals.

| Runner | Lines | Regions | Functions |
|---|---|---|---|
| pre-push (libtest, `--test-threads=4`), 3 clean runs | 84.15 / 84.15 / 84.15 | 78.66 / 78.66 / 78.66 | 79.91 / 79.91 / 79.91 |
| CI (`cargo llvm-cov nextest`, 2 threads), 485 tests | 84.15 | 78.66 | 79.91 |
| Python (`pytest --cov=scripts`) | 95.33 | — | — |

Both runners agree exactly once the update check is disabled. Pinned thresholds: lines 84.1,
regions 78.6, functions 79.8, each 0.05 points below the floor so line-level jitter cannot flip
the gate.

`src/cli_runtime.rs` alone sits at 88.87% lines. The remaining untested surface is deliberate:
`models update` shells out to a torch-backed Python build and `update` downloads from GitHub.

## Finding B (corrected)

An earlier investigation concluded that instrumented CLI child processes never write profiles.
That was wrong, and the evidence that overturned it was a `.profraw` merge showing hits on
`src/main.rs` lines that only a spawned `avicull help` invocation executes.

The real situation:

- `cargo llvm-cov` instruments `target/llvm-cov-target/debug/avicull`; tests spawn exactly that
  binary via `CARGO_BIN_EXE_avicull`, and their profiles are merged into the report.
- `target/debug/build/avicull/<hash>/out/avicull` and `target/debug/avicull` are uninstrumented
  copies produced by plain `cargo build`/`cargo test`. Measuring those shows no profile, which
  is expected, not a bug.
- `LLVM_PROFILE_FILE` set by hand is replaced by cargo-llvm-cov's own value, so manual redirection
  tests silently look at the wrong directory.

So `main.rs` was at ~42% because the subcommand bodies were genuinely unexercised, not because
instrumentation was broken. That left two options: write subprocess tests for every command, or
move the bodies into the library and call them in-process. The second was chosen because it is
faster, gives real assertions on return values, and keeps the untestable mount daemon isolated in
an excluded file.

## Exclusions

`src/main.rs` is excluded from the coverage gate with
`--ignore-filename-regex 'src/main\.rs'`. It contains only `main`, the update notice, the
dispatcher, and `execute_mount`/`execute_unmount`. Those two build a Tokio runtime, install a
`Ctrl+C` handler, call `std::process::exit` on fatal setup errors, and block until the user
unmounts, so no automated test can drive them.

`Commands::Mount`/`Commands::Unmount` reaching `cli_runtime::run_command` returns an error instead
of panicking; the binary entry point intercepts them first.

## Follow-up filed

The unreachable "Could not resolve location" branch in `run_location` is caused by
`resolve_from_override` accepting any gazetteer hit. Filed as
[#85](https://github.com/sharmask7777/avicull/issues/85) for a separate PR; the current test
covers the coordinate override and the unknown-bundle error path instead.
