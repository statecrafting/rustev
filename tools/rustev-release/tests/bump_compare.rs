//! Spec 083 3.1 and 3.2: CI's code job runs `cargo test`, not `make code`, so
//! the Python tests of `bump-compare.py` run from here too.

use std::process::Command;

#[test]
fn the_bump_comparison_passes_its_own_tests() {
    let tests = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/test_bump_compare.py");
    let out = Command::new("python3")
        .args(["-I", tests])
        .output()
        .expect("python3 is on PATH");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
