//! Spec 010 3.2.1 and 3.2.4 over the three integration manifests this spec
//! owns: no statecraft-cli dependency, and nothing enabled by default.

use std::process::Command;

use serde_json::Value;

const CRATES: [&str; 3] = ["rustev-aicortex", "rustev-rahi", "rustev-serve"];

fn cargo_metadata() -> Value {
    let out = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--no-deps", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run cargo metadata");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("cargo metadata is JSON")
}

#[test]
fn the_integrations_enable_nothing_by_default() {
    let meta = cargo_metadata();
    for name in CRATES {
        let package = meta["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or_else(|| panic!("{name} is not in the workspace metadata"));
        let default = &package["features"]["default"];
        assert!(
            default.is_null() || default.as_array().is_some_and(Vec::is_empty),
            "{name}: {default}"
        );
    }
}

#[test]
fn no_statecraft_package_is_in_the_workspaces_graph() {
    // The boundary check allows an ecosystem package under `integrations/`
    // (spec 001 3.4.2); 3.2.1 here refuses statecraft-cli there too.
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"))
        .expect("the workspace lockfile");
    let names: Vec<&str> = lock
        .lines()
        .filter_map(|l| l.strip_prefix("name = \""))
        .filter_map(|l| l.strip_suffix('"'))
        .collect();
    // The control: the same reading finds an ecosystem this spec allows.
    assert!(names.contains(&"rahi-store"));
    let found: Vec<&&str> = names
        .iter()
        .filter(|n| n.starts_with("statecraft"))
        .collect();
    assert!(found.is_empty(), "{found:?}");
}
