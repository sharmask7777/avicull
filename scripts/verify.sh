#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
cd "$REPO_ROOT"

BOLD='\033[1m'
GREEN='\033[0;32m'
RED='\033[0;31m'
BLUE='\033[0;34m'
YELLOW='\033[0;33m'
NC='\033[0m' # No Color

echo -e "\n${BOLD}${BLUE}==============================================${NC}"
echo -e "${BOLD}${BLUE}  avicull Verification Pipeline               ${NC}"
echo -e "${BOLD}${BLUE}==============================================${NC}\n"

# Keep local verification resource-bounded by default (safe on 16GB machines and
# keeps the desktop responsive). Every value below preserves an explicit override.
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"

# Cap child ML/BLAS/tokenizer thread fan-out when unset. Integration tests spawn
# parallel Python Torch inference subprocesses (~0.8-1.3GB each); without these
# caps every subprocess would try to use all CPU cores.
export OMP_NUM_THREADS="${OMP_NUM_THREADS:-1}"
export OPENBLAS_NUM_THREADS="${OPENBLAS_NUM_THREADS:-1}"
export MKL_NUM_THREADS="${MKL_NUM_THREADS:-1}"
export VECLIB_MAXIMUM_THREADS="${VECLIB_MAXIMUM_THREADS:-1}"
export NUMEXPR_NUM_THREADS="${NUMEXPR_NUM_THREADS:-1}"
export TOKENIZERS_PARALLELISM="${TOKENIZERS_PARALLELISM:-false}"

# Run heavy child commands at reduced CPU priority when `nice` is available.
run_low_priority() {
    if command -v nice >/dev/null 2>&1; then
        nice -n 10 "$@"
    else
        "$@"
    fi
}

echo -e "${BOLD}Resource limits:${NC} CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS} RUST_TEST_THREADS=${RUST_TEST_THREADS} OMP_NUM_THREADS=${OMP_NUM_THREADS} OPENBLAS_NUM_THREADS=${OPENBLAS_NUM_THREADS} TOKENIZERS_PARALLELISM=${TOKENIZERS_PARALLELISM}"

# Preflight Tooling Checks
command -v cargo >/dev/null 2>&1 || {
    echo -e "${RED}✗ 'cargo' is not installed or not in PATH.${NC}\n"
    exit 1
}

# 1. Rust Code Formatting
echo -e "${BOLD}[1/9] Checking Rust code formatting (cargo fmt --check)...${NC}"
if cargo fmt --check; then
    if [ -f avicull_lints/Cargo.toml ] && ! (cd avicull_lints && cargo fmt --check); then
        echo -e "${RED}✗ cargo fmt failed for avicull_lints/. Run 'cargo fmt' inside avicull_lints/ to fix formatting.${NC}\n"
        exit 1
    fi
    echo -e "${GREEN}✓ cargo fmt passed.${NC}\n"
else
    echo -e "${RED}✗ cargo fmt failed. Run 'cargo fmt' to fix formatting.${NC}\n"
    exit 1
fi

# 2. Rust Compiler Check
echo -e "${BOLD}[2/9] Running compiler check on all targets (cargo check --all-targets)...${NC}"
if run_low_priority cargo check --all-targets; then
    echo -e "${GREEN}✓ cargo check passed.${NC}\n"
else
    echo -e "${RED}✗ cargo check failed.${NC}\n"
    exit 1
fi

# 3. Rust Linter (Clippy)
echo -e "${BOLD}[3/9] Running strict Rust linter (cargo clippy --all-targets --all-features -- -D warnings)...${NC}"
if run_low_priority cargo clippy --all-targets --all-features -- -D warnings; then
    if [ -f avicull_lints/Cargo.toml ] && ! (cd avicull_lints && run_low_priority cargo clippy --workspace -- -D warnings); then
        echo -e "${RED}✗ cargo clippy reported warnings or errors in avicull_lints/.${NC}\n"
        exit 1
    fi
    echo -e "${GREEN}✓ cargo clippy passed.${NC}\n"
else
    echo -e "${RED}✗ cargo clippy reported warnings or errors.${NC}"
    echo -e "${YELLOW}  [Sensor Guidance for Coding Agents]:${NC}"
    echo -e "${YELLOW}  • cognitive_complexity error: Refactor large functions into smaller modular helpers.${NC}"
    echo -e "${YELLOW}  • unwrap_used: Replace .unwrap() with idiomatic error propagation (?) or match.${NC}"
    echo -e "${YELLOW}  • panic! / todo!: Production code must never panic or leave unhandled stubs.${NC}\n"
    exit 1
fi

# 3a. Compiler-grade lints (dylint, module graph, public API diff)
echo -e "${BOLD}[3a/9] Running compiler-grade lints (dylint, module graph, public API diff)…${NC}"
# `--bins` matters: `src/main.rs` is a separate target, so a `--lib`-only run
# would never lint it. Word-split deliberately when passed below.
DYLINT_TARGET="--lib --bins"
if [ -f avicull_lints/Cargo.toml ] && command -v cargo-dylint >/dev/null 2>&1; then
    # The lint crates are whatever the lint workspace's members are, so a new
    # crate cannot escape the gate by not being named here, including a member
    # declared with a nested path.
    lint_crates="$(cargo metadata --manifest-path avicull_lints/Cargo.toml --no-deps \
        --format-version 1 \
        | python3 -c 'import json,sys,os;m=json.load(sys.stdin);print("\n".join(p["name"]+" "+os.path.dirname(p["manifest_path"]) for p in m["packages"]))')" || exit 1
    printf '%s\n' "$lint_crates" | while read -r lint_crate lint_dir; do
        # shellcheck disable=SC2086 # DYLINT_TARGET is a deliberate multi-word flag set
        cargo dylint --path "$lint_dir" -- $DYLINT_TARGET || exit 1
    done || exit 1
    printf '%s\n' "$lint_crates" | while read -r lint_crate lint_dir; do
        (cd avicull_lints && cargo test -p "$lint_crate") || exit 1
    done || exit 1
    if ! command -v uv >/dev/null 2>&1; then
        echo -e "${RED}✗ 'uv' is required for the module-graph assertion.${NC}\n"
        exit 1
    fi
    public_api_tmp="$(mktemp)"
    if ! RUSTUP_TOOLCHAIN=nightly-2026-12-12 cargo public-api -ss > "$public_api_tmp"; then
        echo -e "${RED}✗ cargo public-api failed to generate the public API surface.${NC}\n"
        rm -f "$public_api_tmp"
        exit 1
    fi
    if ! diff -u ci/lint/public-api/lib.public-api.txt "$public_api_tmp"; then
        echo -e "${RED}✗ Public API surface differs from ci/lint/public-api/lib.public-api.txt.${NC}\n"
        rm -f "$public_api_tmp"
        exit 1
    fi
    rm -f "$public_api_tmp"
    uv run python scripts/assert_crate_module_edges.py || exit 1
    echo -e "${GREEN}✓ Compiler-grade lints passed.${NC}\n"
elif [ ! -f avicull_lints/Cargo.toml ]; then
    if [ -n "${AVICULL_REQUIRE_LINTS:-}" ]; then
        echo -e "${RED}✗ avicull_lints/ is missing (AVICULL_REQUIRE_LINTS set).${NC}\n"
        exit 1
    fi
    echo -e "${YELLOW}⚠ avicull_lints/ not present; compiler-grade lints skipped.${NC}\n"
elif [ -n "${AVICULL_REQUIRE_LINTS:-}" ]; then
    echo -e "${RED}✗ cargo-dylint is required (AVICULL_REQUIRE_LINTS set).${NC}"
    echo -e "${RED}  Install via: cargo install cargo-dylint dylint-link --version 6.6.0${NC}\n"
    exit 1
else
    echo -e "${YELLOW}⚠ 'cargo-dylint' is not installed; compiler-grade lints skipped.${NC}"
    echo -e "${YELLOW}  Install via: cargo install cargo-dylint dylint-link --version 6.6.0${NC}\n"
fi

# 4. Unit & Integration Tests
export AVICULL_NO_UPDATE_CHECK=1
echo -e "${BOLD}[4/9] Running unit and integration tests (cargo test --lib --test test_suite --test test_mock_directory_structure_e2e -- --test-threads=${RUST_TEST_THREADS})...${NC}"
if run_low_priority cargo test --lib --test test_suite --test test_mock_directory_structure_e2e -- --test-threads="${RUST_TEST_THREADS}"; then
    echo -e "${GREEN}✓ cargo test passed.${NC}\n"
else
    echo -e "${RED}✗ cargo test failed.${NC}\n"
    exit 1
fi

# 5. Python Verification Suite (ruff, mypy, pytest with >= 95% coverage)
echo -e "${BOLD}[5/9] Running Python verification suite (scripts/verify_python.sh)...${NC}"
if [ -x "./scripts/verify_python.sh" ]; then
    if run_low_priority ./scripts/verify_python.sh; then
        echo -e "${GREEN}✓ Python verification suite passed.${NC}\n"
    else
        echo -e "${RED}✗ Python verification suite failed.${NC}\n"
        exit 1
    fi
else
    echo -e "${RED}✗ scripts/verify_python.sh not found or not executable.${NC}\n"
    exit 1
fi

# 6. Cargo Deny Check (Supply-Chain Security, Bans & Licenses)
echo -e "${BOLD}[6/9] Checking dependency supply-chain security and licenses (cargo deny check)...${NC}"
if command -v cargo-deny >/dev/null 2>&1 || cargo deny --version >/dev/null 2>&1; then
    if run_low_priority cargo deny check; then
        echo -e "${GREEN}✓ cargo deny check passed.${NC}\n"
    else
        echo -e "${RED}✗ cargo deny check reported security advisory, license, or ban violations.${NC}\n"
        exit 1
    fi
else
    echo -e "${YELLOW}⚠ 'cargo-deny' is not installed.${NC}"
    echo -e "${YELLOW}  Install via: brew install cargo-deny (or: cargo install --locked cargo-deny)${NC}\n"
fi

# 7a. Catalog TypeScript strict check (app.ts -> app.js parity)
echo -e "${BOLD}[7a/9] Checking catalog TypeScript (strict tsc + app.js diff)...${NC}"
if [ -x "tests/e2e/node_modules/.bin/tsc" ]; then
    TSC_TMPDIR="$(mktemp -d)"
    if tests/e2e/node_modules/.bin/tsc -p src/catalog/template/tsconfig.json --outDir "$TSC_TMPDIR" \
        && diff -q "$TSC_TMPDIR/app.js" src/catalog/template/app.js >/dev/null; then
        echo -e "${GREEN}✓ Catalog TypeScript strict check passed (app.js in sync with app.ts).${NC}\n"
    else
        echo -e "${RED}✗ Catalog TypeScript check failed: app.ts has type errors or app.js is stale. Fix types (no any), then recompile: tests/e2e/node_modules/.bin/tsc -p src/catalog/template/tsconfig.json${NC}\n"
        rm -rf "$TSC_TMPDIR"
        exit 1
    fi
    rm -rf "$TSC_TMPDIR"
else
    echo -e "${YELLOW}⚠ Catalog TypeScript check skipped (tests/e2e/node_modules missing).${NC}\n"
fi

# 7b. Deterministic fixtures + catalog ↔ manifest parity
echo -e "${BOLD}[7b/9] Generating fixtures and checking catalog/manifest parity...${NC}"
# Deterministic fixtures (target/e2e-fixtures) seeded from real manifests.
run_low_priority cargo run --quiet --example generate_fixture_catalog >/dev/null
run_low_priority cargo test --quiet --test test_suite -- test_e2e_fixture_generation --include-ignored >/dev/null
if command -v uv >/dev/null 2>&1; then
    if uv run python scripts/validate_archive_parity.py --input target/e2e-fixtures/parity_archive; then
        echo -e "${GREEN}✓ Catalog/manifest parity passed.${NC}\n"
    else
        echo -e "${RED}✗ Catalog/manifest parity failed (rendered payload diverged from manifest.sqlite).${NC}\n"
        exit 1
    fi
else
    echo -e "${YELLOW}⚠ Catalog parity check skipped ('uv' not installed).${NC}\n"
fi

# 7. Playwright E2E UI Smoke Test (all specs)
echo -e "${BOLD}[7/9] Running Playwright E2E UI smoke test (all specs)...${NC}"
if command -v npm >/dev/null 2>&1 && [ -d "tests/e2e/node_modules" ]; then
    # shellcheck disable=SC2086
    if run_low_priority env AVICULL_NO_UPDATE_CHECK=1 npm --prefix tests/e2e test -- --project=chromium; then
        echo -e "${GREEN}✓ Playwright E2E UI smoke test passed.${NC}\n"
    else
        echo -e "${RED}✗ Playwright E2E UI smoke test failed.${NC}\n"
        exit 1
    fi
else
    echo -e "${YELLOW}⚠ Playwright e2e tests skipped (tests/e2e/node_modules missing or npm not found).${NC}\n"
fi

# 8. Rust Documentation Verification
echo -e "${BOLD}[8/9] Checking Rust documentation (RUSTDOCFLAGS=\"-D warnings\" cargo doc --no-deps)...${NC}"
if run_low_priority env RUSTDOCFLAGS="-D warnings" cargo doc --no-deps; then
    echo -e "${GREEN}✓ Rust documentation check passed (zero warnings).${NC}\n"
else
    echo -e "${RED}✗ Rust documentation check reported warnings or errors.${NC}\n"
    exit 1
fi

echo -e "${BOLD}${GREEN}==============================================${NC}"
echo -e "${BOLD}${GREEN}  Verification Pipeline Succeeded!            ${NC}"
echo -e "${BOLD}${GREEN}==============================================${NC}\n"
exit 0
