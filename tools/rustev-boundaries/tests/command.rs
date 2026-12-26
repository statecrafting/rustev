//! Spec 001 3.5 as the command behaves: its exit status, what it names, and
//! which crate graph confirms a transitive violation.
//!
//! The command runs `$CARGO metadata ...` and `$CARGO tree ...`. Here `CARGO`
//! is `sh` and the working directory holds two scripts named `metadata` and
//! `tree`, so `sh` runs those instead.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    /// The arguments of each `cargo tree` call, one line per call.
    trees: Vec<String>,
}

/// Run the command over `metadata`, with `tree` as the body of the script
/// that stands for `cargo tree`.
fn run(name: &str, metadata: &str, tree: &str) -> Run {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("command-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    let write = |file: &str, text: &str| std::fs::write(dir.join(file), text).expect("write");
    write("metadata.json", metadata);
    write("metadata", "cat metadata.json\n");
    write("tree", &format!("echo \"$*\" >> trees.log\n{tree}\n"));
    let out = Command::new(env!("CARGO_BIN_EXE_rustev-boundaries"))
        .current_dir(&dir)
        .env("CARGO", "sh")
        .output()
        .expect("run rustev-boundaries");
    let log = std::fs::read_to_string(dir.join("trees.log")).unwrap_or_default();
    Run {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        trees: log.lines().map(str::to_string).collect(),
    }
}

/// A workspace of one member, `krate` at `dir`, that declares `declared` and
/// whose workspace-wide resolution reaches `reached`.
fn workspace(krate: &str, dir: &str, declared: &[&str], reached: &str) -> String {
    let declared: Vec<Value> = declared
        .iter()
        .map(|n| json!({"name": n, "kind": null, "path": null}))
        .collect();
    json!({
        "packages": [
            {"id": krate, "name": krate, "manifest_path": format!("/ws/{dir}/Cargo.toml"),
             "dependencies": declared},
            {"id": reached, "name": reached, "manifest_path": "/registry/x/Cargo.toml",
             "dependencies": []},
        ],
        "workspace_members": [krate],
        "workspace_root": "/ws",
        "resolve": {"nodes": [
            {"id": krate, "deps": [{"pkg": reached, "dep_kinds": [{"kind": null}]}]},
            {"id": reached, "deps": []},
        ]},
    })
    .to_string()
}

fn contract_reaching_tokio() -> String {
    workspace("rustev-contract", "crates/rustev-contract", &[], "tokio")
}

const TOKIO_PATH: &str = "001 3.4.1: `rustev-contract` reaches a forbidden family: \
                          rustev-contract -> tokio";

#[test]
fn a_conforming_workspace_exits_zero_without_reading_a_crate_graph() {
    let r = run(
        "conforming",
        &workspace("rustev-contract", "crates/rustev-contract", &[], "serde"),
        "exit 1",
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(r.trees.is_empty(), "{:?}", r.trees);
    assert!(!r.stdout.contains("transitive path(s)"), "{}", r.stdout);
}

#[test]
fn every_violation_is_named_and_a_declared_edge_needs_no_confirmation() {
    let r = run(
        "declared",
        &workspace("host", "crates/host", &["rahi-client", "reqwest"], "serde"),
        // Were it asked, the crate's own graph would hold nothing forbidden.
        "echo 'host v0.1.0'",
    );
    assert_eq!(r.code, Some(1));
    for dependency in ["rahi-client", "reqwest"] {
        let line =
            format!("001 3.4.2: `host` is outside integrations/ and depends on `{dependency}`");
        assert!(r.stderr.contains(&line), "{}", r.stderr);
    }
    assert!(r.trees.is_empty(), "{:?}", r.trees);
}

#[test]
fn a_transitive_violation_stands_when_the_crates_own_graph_holds_it() {
    let r = run(
        "confirmed",
        &contract_reaching_tokio(),
        "echo 'rustev-contract v0.1.0'; echo 'tokio v1.0.0'",
    );
    assert_eq!(r.code, Some(1), "{}", r.stdout);
    assert!(r.stderr.contains(TOKIO_PATH), "{}", r.stderr);
    // The crate's own resolution, for every target.
    assert_eq!(
        r.trees,
        ["-p rustev-contract -e normal,build --target all --prefix none --format {p} --locked"]
    );
}

#[test]
fn a_path_the_crates_own_graph_lacks_is_dismissed_and_counted() {
    let r = run(
        "dismissed",
        &contract_reaching_tokio(),
        "echo 'rustev-contract v0.1.0'; echo 'serde v1.0.0'",
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(
        r.stdout.contains("boundaries: 1 transitive path(s)"),
        "{}",
        r.stdout
    );
}

#[test]
fn a_violation_stands_when_the_crates_own_graph_cannot_be_read() {
    // The output before the failure holds nothing forbidden: it must not
    // count as the crate's graph.
    let r = run(
        "unreadable",
        &contract_reaching_tokio(),
        "echo 'rustev-contract v0.1.0'; exit 101",
    );
    assert_eq!(r.code, Some(1), "{}", r.stdout);
    assert!(r.stderr.contains(TOKIO_PATH), "{}", r.stderr);
    assert!(!r.stdout.contains("transitive path(s)"), "{}", r.stdout);
}

#[test]
fn the_webassembly_binding_is_confirmed_for_its_own_target() {
    let r = run(
        "wasm",
        &workspace("rustev-wasm", "integrations/rustev-wasm", &[], "getrandom"),
        "echo 'rustev-wasm v0.1.0'; echo 'getrandom v0.3.0'",
    );
    assert_eq!(r.code, Some(1), "{}", r.stdout);
    assert_eq!(
        r.trees,
        [
            "-p rustev-wasm -e normal,build --target wasm32-unknown-unknown --prefix none \
          --format {p} --locked"
        ]
    );
}

#[test]
fn unreadable_metadata_is_never_a_pass() {
    for (name, metadata) in [("empty", ""), ("not-metadata", "{}")] {
        let r = run(name, metadata, "exit 1");
        assert_eq!(r.code, Some(2), "{name}: {}", r.stdout);
    }
}
