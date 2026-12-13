# Refactor validation playbook & parity harness — design

**Date:** 2026-12-12
**Status:** approved (approach B)
**Author:** implementation agent
**Related:** PR #103 (modularization + `app.ts`), Ranthambore shadow-validation session

## Intent

PR #103 proved that a large refactor can pass the full gate while still
diverging from the database it renders from. The only thing that caught it was an
ad-hoc shadow run plus a hand-written tally script that lived in `/tmp`. This
change makes that validation repeatable, documented, and enforced in CI so the
next refactor is validated the same way without rediscovery.

## Goals

- Document *how* to validate classification/render refactors in `AGENTS.md`
  (techniques, commands, interpretation rules), not just list tripwires.
- Commit the parity harness as a supported script with tests.
- Add static invariants that fail the gate when DB ↔ decision ↔ rendered-payload
  contracts drift, including the `NoBirdDetected` + bird-slug case fixed in
  PR #103.
- Run the render↔DB parity check on synthetic fixtures in `verify.sh` on every
  gate, without touching user archives.

## Non-goals

- No changes to classification, routing, or rendering behavior.
- No shadow runs of ML inference in CI (too slow); CI validates the
  render↔DB contract on deterministic fixtures only.
- No new runtime dependency for the script (stdlib only).

## Anti-goals

- A script that mutates the archive it validates.
- A gate that only compares aggregate counts (totals can match while
  per-bundle assignments are wrong).
- Snapshot tolerances wide enough to hide layout regressions.

## Approaches considered

| Approach | Trade-off |
|---|---|
| A. Docs only | Cheap, nothing enforces it; the next refactor can repeat the drift. |
| **B. Docs + committed harness + static guards (chosen)** | Moderate diff; every gate exercises the contract; harness reusable on real archives. |
| C. B + generic archive audit command and schema-drift detection | More surface/maintenance, slower gate; deferred. |

## Design

### 1. `AGENTS.md`: validation playbook section

New section 5, "Refactor & Archive Validation Playbook", with:

- **Layered validation table** — artifact sync (tsc compile-and-diff), static
  contract tests, render↔DB parity on fixtures, shadow classification on a
  real archive, visual snapshots, pre-push gate.
- **Shadow classification recipe** — copy the manifest, run
  `reclassify --mode hierarchy --output <temp> --reclassify-mode fast` (and
  optionally `forced-all`), then compare per bundle. Explicit rules:
  - split diffs by `is_user_override`; only machine rows count as regressions;
  - confidence tolerance ≤ 0.02 (prior/burst recompute), species/category/tier
    must be identical;
  - `reclassify` resolves its DB from `<output>/avicull_catalog_files/` in
    hierarchy mode; the `--db` flag exists but is silently dropped by
    `From<ReclassifyArgs> for OrganizeArgs`, so the copy must be staged under
    the output root and `--mode hierarchy` is mandatory.
  - hierarchy archives: `reclassify` unlinks files recorded in the copied
    manifest's `hardlink_operations` (absolute `dest_path`s into the real
    archive). The recipe clears that table in the shadow copy before running;
    keep the `DELETE` or run the shadow inside a full archive copy on the same
    volume.
- **Interpretation rules** — sentinel projection (`NoBirdDetected` renders
  `_No_Bird_Detected`, or `_No_Subject_Detected` when the stored slug mentions
  "Subject"; both are accepted) and display vs stored slug normalization are
  expected, not drift.
- **Commands** — `uv run python scripts/validate_archive_parity.py --help`,
  fixture parity in `verify.sh`, snapshot tolerance policy.
- Fix the stale `src/catalog/template.rs` reference (now
  `src/catalog/template/{markup.rs,styles.css}`).

### 2. `scripts/validate_archive_parity.py`

Stdlib-only, read-only. Inputs: archive dir (default `.`), optional
`--shadow-db`, optional `--catalog-html`. Always validates rendered
`catalog-data` vs `manifest.sqlite` per bundle: id set (duplicates flagged), category (tier-authoritative),
routing tier, confidence (strict: missing/mistyped is a finding), species with
taxonomy canonicalization (apostrophes/punctuation) plus sentinel projection. With
`--shadow-db`, additionally: machine-row parity (species/category/tier/review)
and confidence deltas (report max/median, fail above `--conf-tolerance`, default
0.02). Human-reviewed rows are reported separately, never counted as failures.

Exit codes: `0` pass, `1` input/parse error, `2` parity failure. `--json`
emits a machine-readable report for CI logs.

### 3. Python tests

`tests_python/test_validate_archive_parity.py` builds synthetic SQLite
manifests + HTML payloads in `tmp_path` and covers: clean pass, machine-row
regression failure, human-override divergence tolerated, sentinel projection,
apostrophe/unicode canonicalization (validated against all 11,463 taxonomy
rows), duplicate ids, missing/mistyped confidence, tier-authoritative category
for pre-migration manifests, and malformed/missing inputs.

### 4. Rust static guards (`tests/test_suite/test_catalog_db_parity.rs`)

- `test_guardrail_no_bird_tier_dominates_stored_category` and siblings: cover
  the `RoutingTier × AssetCategory` matrix (named variants; `Other(String)`
  excluded) asserting `resolve_category_for_decision` semantics. The SQL
  round-trip is asserted through `record_bundle` + a raw SQLite read, because
  `routing_tier_to_db_str` is `pub(crate)` and unreachable from the integration
  test crate.
- `test_guardrail_render_payload_matches_manifest_for_all_tiers`: seed via
  `record_bundle` (which normalizes category at write time) with
  confirmed/needs-review/no-bird-with-bird-slug/human-corrected rows, render
  through the production path, parse `catalog-data`, and compare against the
  manifest **re-read after rendering** so the legacy reconciliation has run.
  Species comparison is slug-normalized; `NoBirdDetected` accepts the sentinel
  projection. Confidence uses a 1e-6 float tolerance (SQLite `REAL` vs JSON
  `f32`).

### 5. `verify.sh`

Extend the ignored materializer test (not `examples/generate_fixture_catalog`,
which renders a hand-built payload with no manifest) to publish a dedicated
`target/e2e-fixtures/parity_archive/` containing exactly one `catalog.html` and
its `avicull_catalog_files/manifest.sqlite` (after `ManifestDb::checkpoint()`),
because one directory cannot pair four independently generated catalogs with a
single manifest. Stage 7b then runs
stage 7b first generates the deterministic fixtures (moved out of the Playwright
step), then runs `uv run python scripts/validate_archive_parity.py --input target/e2e-fixtures/parity_archive`
before Playwright. Synthetic data only; no user archive.

## Risks

- Fixture manifest must stay byte-usable after the generator copies it
  (`ManifestDb::checkpoint()` before drop/copy, now added to the seeder).
- The Python gate aggregates coverage over `scripts/` with a 95% floor, so the
  new module needs near-total branch coverage (argparse, error paths, JSON and
  text output), and `ruff`'s `C901/PLR0915` limits force small helpers.
- `mypy scripts/` requires full annotations on every helper.
- Keep the new Rust test module small enough to preserve the clippy
  cognitive-complexity budget.

## Rollout

Single PR on `docs/refactor-validation-playbook` based on `main` (v0.2.75).
Run `./scripts/verify.sh`, dispatch the three review subagents plus an
independent validator for this writeup, remediate findings, then open the PR.
