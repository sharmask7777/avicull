//! Scenarios exercised by the scope smoke test. A fixture compiled with
//! `cfg(dylint_lib = "avicull_hir")` must be considered in scope; the
//! harness itself proves the crate-name path works on `avicull`.

fn main() {
    // No lint is registered yet; this fixture exists to prove the workspace
    // and harness build. Task 5 replaces it with lint scenarios.
    println!("scope fixture");
}
