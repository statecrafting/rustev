//! Spec 001's rules that no other test holds: every family name 3.5 lists,
//! and 3.2.1 (no authorization type) over every crate directory.

use std::path::{Path, PathBuf};

use rustev_boundaries::{Metadata, Violation, check};
use serde_json::json;

/// 3.5's ecosystem families, matched by prefix. Written out, not read from
/// the crate's constants: a name dropped from a constant must fail here.
const ECOSYSTEM: &[&str] = &["aicortex", "rahi", "statecraft", "spec-spine"];
/// 3.5's HTTP stacks.
const HTTP: &[&str] = &[
    "hyper",
    "reqwest",
    "axum",
    "actix-web",
    "warp",
    "tonic",
    "ureq",
    "isahc",
    "surf",
    "h2",
    "http",
];
/// 3.5's async executors.
const EXECUTORS: &[&str] = &[
    "tokio",
    "async-std",
    "smol",
    "futures-executor",
    "async-executor",
];

/// `krate`, a member at `dir`, declaring `dependency` with `kind`.
fn declares(krate: &str, dir: &str, dependency: &str, kind: Option<&str>) -> Vec<Violation> {
    let meta: Metadata = serde_json::from_value(json!({
        "packages": [{
            "id": krate,
            "name": krate,
            "manifest_path": format!("/ws/{dir}/Cargo.toml"),
            "dependencies": [{"name": dependency, "kind": kind, "path": null}],
        }],
        "workspace_members": [krate],
        "workspace_root": "/ws",
        "resolve": null,
    }))
    .expect("synthetic metadata");
    check(&meta)
}

/// `krate` reaching `family` through an external helper crate.
fn reaches(krate: &str, family: &str) -> Vec<Violation> {
    let package = |name: &str, manifest: String| json!({"id": name, "name": name, "manifest_path": manifest, "dependencies": []});
    let edge = |to: &str| json!([{"pkg": to, "dep_kinds": [{"kind": null}]}]);
    let meta: Metadata = serde_json::from_value(json!({
        "packages": [
            package(krate, format!("/ws/crates/{krate}/Cargo.toml")),
            package("helper", "/registry/helper/Cargo.toml".into()),
            package(family, format!("/registry/{family}/Cargo.toml")),
        ],
        "workspace_members": [krate],
        "workspace_root": "/ws",
        "resolve": {"nodes": [
            {"id": krate, "deps": edge("helper")},
            {"id": "helper", "deps": edge(family)},
            {"id": family, "deps": []},
        ]},
    }))
    .expect("synthetic metadata");
    check(&meta)
}

/// Each ecosystem family as the bare name and as a prefixed package.
fn ecosystem_packages() -> Vec<String> {
    ECOSYSTEM
        .iter()
        .flat_map(|p| [p.to_string(), format!("{p}-client")])
        .collect()
}

#[test]
fn every_listed_family_is_refused_outside_integrations_only() {
    let mut names = ecosystem_packages();
    names.extend(HTTP.iter().map(|n| n.to_string()));
    for name in &names {
        // 3.4.2 names no dependency kind, so a build or dev edge counts too.
        for kind in [None, Some("build"), Some("dev")] {
            for dir in ["crates/host", "backends/host", "tools/host"] {
                assert_eq!(
                    declares("host", dir, name, kind),
                    vec![Violation::ForbiddenFamily {
                        krate: "host".into(),
                        dependency: name.clone(),
                    }],
                    "{name} in {dir} as {kind:?}"
                );
            }
            assert_eq!(
                declares("host", "integrations/host", name, kind),
                vec![],
                "{name} under integrations/ as {kind:?}"
            );
        }
    }
    // The exact names are not prefixes.
    for near in ["httparse", "hyperloglog", "serde"] {
        assert_eq!(
            declares("host", "crates/host", near, None),
            vec![],
            "{near}"
        );
    }
}

#[test]
fn every_listed_family_is_refused_in_a_pure_crates_graph() {
    let mut names = ecosystem_packages();
    names.extend(HTTP.iter().chain(EXECUTORS).map(|n| n.to_string()));
    for krate in ["rustev-contract", "rustev-core"] {
        for name in &names {
            assert_eq!(
                reaches(krate, name),
                vec![Violation::ForbiddenTransitive {
                    krate: krate.into(),
                    path: vec![krate.into(), "helper".into(), name.clone()],
                }],
                "{krate} reaching {name}"
            );
        }
        // `futures` without its executor is not an executor.
        for near in ["futures-core", "httparse", "serde"] {
            assert_eq!(reaches(krate, near), vec![], "{krate} reaching {near}");
        }
    }
}

/// The authorization types `source` declares (3.2.1).
fn authorization_types(source: &str) -> Vec<String> {
    let words: Vec<&str> = source
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .collect();
    words
        .windows(2)
        .filter(|w| {
            matches!(w[0], "struct" | "enum" | "union" | "trait" | "type")
                && matches!(w[1], "Permitted" | "Grant")
        })
        .map(|w| w.join(" "))
        .collect()
}

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let entry = entry.expect("directory entry");
        let path = entry.path();
        if entry.file_type().expect("file type").is_dir() {
            if !matches!(entry.file_name().to_str(), Some("node_modules" | "target")) {
                rust_sources(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// 3.2.1 binds every Rustev crate. The acceptance `grep` reads `crates/` and
/// `tools/`; this reads the other three crate directories as well.
#[test]
fn no_rustev_crate_declares_an_authorization_type() {
    // The control. The names are spliced in so that this file holds no
    // declaration the acceptance `grep` would find.
    for name in ["Permitted", "Grant"] {
        for keyword in ["struct", "enum", "trait", "type"] {
            let source = format!("pub {keyword} {name}<T> {{}}");
            assert_eq!(authorization_types(&source).len(), 1, "{source}");
        }
        assert!(authorization_types(&format!("struct {name}Fields;")).is_empty());
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for dir in ["crates", "backends", "integrations", "packages", "tools"] {
        let mut sources = Vec::new();
        rust_sources(&root.join(dir), &mut sources);
        assert!(!sources.is_empty(), "{dir} holds no Rust source");
        for path in sources {
            let source = std::fs::read_to_string(&path).expect("readable source");
            let found = authorization_types(&source);
            assert!(found.is_empty(), "{}: {found:?}", path.display());
        }
    }
}
