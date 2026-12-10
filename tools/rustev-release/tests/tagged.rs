//! Spec 058 acceptance: each rule of 3.1.1 broken once, the manifest made
//! from a run's artifacts (3.2.4), and 3.5.2 for crates, npm and the GitHub
//! release (absent, present and equal, present and different). No network:
//! registries and releases are fakes, Git repositories are throwaway.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use rustev_release::ReleaseSet;
use rustev_release::archive::sha256_hex;
use rustev_release::family_artifacts as fa;
use rustev_release::lifecycle::{Lookup, State};
use rustev_release::manifest::{self, Inputs, ReleaseManifest, Toolchain};
use rustev_release::prerelease::{AssetUploads, Assets, Outcome, Release, Releases};
use rustev_release::qualification::{KINDS, SCHEMA, Status, Step, required};
use rustev_release::repro::{Scratch, fresh_dir};
use rustev_release::tagged::{self, Item, Publisher, Record};

const IDENTITY: &str = "release@example.invalid";

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write(path: &Path, b: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b).unwrap();
}

// 3.1.1 -------------------------------------------------------------------

struct Repo {
    _root: Scratch,
    repo: PathBuf,
    signers: PathBuf,
    key: PathBuf,
    other: PathBuf,
}

fn keygen(dir: &Path, name: &str) -> PathBuf {
    let key = dir.join(name);
    run(Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", IDENTITY, "-f"])
        .arg(&key));
    key
}

impl Repo {
    /// One commit on `main` whose release set says `version`.
    fn new(version: &str) -> Repo {
        let root = fresh_dir("rustev-tagged-repo").unwrap();
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let key = keygen(&root, "owner");
        let other = keygen(&root, "other");
        let public = std::fs::read_to_string(key.with_extension("pub")).unwrap();
        let mut parts = public.split_whitespace();
        let signers = root.join("allowed_signers");
        let line = format!(
            "{IDENTITY} {} {}\n",
            parts.next().unwrap(),
            parts.next().unwrap()
        );
        std::fs::write(&signers, line).unwrap();
        let r = Repo {
            _root: root,
            repo,
            signers,
            key,
            other,
        };
        r.git(&["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "Release Owner"),
            ("user.email", IDENTITY),
            ("gpg.format", "ssh"),
            ("commit.gpgsign", "false"),
            ("tag.gpgsign", "false"),
        ] {
            r.git(&["config", k, v]);
        }
        r.commit(version);
        r
    }

    fn git(&self, args: &[&str]) -> String {
        run(Command::new("git").arg("-C").arg(&self.repo).args(args))
    }

    fn commit(&self, version: &str) -> String {
        let text = String::from_utf8(include_bytes!("../release-set.json").to_vec()).unwrap();
        let set = ReleaseSet::parse(text.as_bytes()).unwrap();
        let text = text.replacen(
            &format!("\"version\": \"{}\"", set.version),
            &format!("\"version\": \"{version}\""),
            1,
        );
        write(
            &self.repo.join("tools/rustev-release/release-set.json"),
            text.as_bytes(),
        );
        self.git(&["add", "."]);
        self.git(&["commit", "-q", "--allow-empty", "-m", version]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn sign(&self, tag: &str, key: &Path) {
        self.git(&[
            "-c",
            &format!("user.signingkey={}", key.display()),
            "tag",
            "-s",
            tag,
            "-m",
            tag,
        ]);
    }

    fn check(&self, tag: &str, runs: &[u8]) -> Result<tagged::TagFacts, String> {
        tagged::check_tag(&self.repo, tag, "refs/heads/main", &self.signers, runs)
    }
}

fn gate(commit: &str, conclusion: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({"total_count": 1, "check_runs": [
        {"name": "ci-gate", "head_sha": commit, "status": "completed", "conclusion": conclusion}
    ]}))
    .unwrap()
}

// The tag's signer: the built-in record names exactly the documented owner.
#[test]
fn the_documented_owner_identity_is_the_committed_allowed_signer() {
    let signers = manifest::ALLOWED_SIGNERS;
    let line = signers.lines().next().unwrap();
    assert!(line.starts_with(manifest::OWNER_IDENTITY));
    assert!(line.contains(" ssh-ed25519 "));
    assert!(!signers.contains("PRIVATE"));
}

#[test]
fn a_signed_annotated_tag_on_main_with_a_green_gate_passes() {
    let r = Repo::new("0.3.0");
    let head = r.git(&["rev-parse", "HEAD"]);
    r.sign("v0.3.0", &r.key);
    let facts = r.check("v0.3.0", &gate(&head, "success")).unwrap();
    assert_eq!(facts.commit, head);
    assert_eq!(facts.tag_object, r.git(&["rev-parse", "refs/tags/v0.3.0"]));
    assert_ne!(facts.tag_object, head);
    assert_eq!((facts.version.as_str(), facts.candidate), ("0.3.0", false));
    assert!(facts.outputs().contains("candidate=false\n"));
    // A candidate of the same version (3.7).
    r.sign("v0.3.0-rc.2", &r.key);
    let c = r.check("v0.3.0-rc.2", &gate(&head, "success")).unwrap();
    assert_eq!((c.version.as_str(), c.candidate), ("0.3.0-rc.2", true));
}

#[test]
fn each_rule_of_3_1_1_refuses_once() {
    let r = Repo::new("0.3.0");
    let head = r.git(&["rev-parse", "HEAD"]);
    let green = gate(&head, "success");
    // 1. The ref's form.
    for bad in [
        "0.3.0",
        "v0.3",
        "v0.3.0-rc.0",
        "v03.0.0",
        "v0.3.0-beta.1",
        "release",
    ] {
        assert!(
            r.check(bad, &green).unwrap_err().contains("058 3.1.1"),
            "{bad}"
        );
    }
    // 2. Annotated and signed by an allowed signer.
    r.git(&["tag", "v0.3.0"]);
    assert!(
        r.check("v0.3.0", &green)
            .unwrap_err()
            .contains("not an annotated tag")
    );
    r.git(&["tag", "-d", "v0.3.0"]);
    r.git(&["tag", "-a", "v0.3.0", "-m", "unsigned"]);
    assert!(
        r.check("v0.3.0", &green)
            .unwrap_err()
            .contains("does not verify")
    );
    r.git(&["tag", "-d", "v0.3.0"]);
    r.sign("v0.3.0", &r.other);
    assert!(
        r.check("v0.3.0", &green)
            .unwrap_err()
            .contains("does not verify")
    );
    r.git(&["tag", "-d", "v0.3.0"]);
    // 3. The release set's version.
    r.sign("v0.4.0", &r.key);
    assert!(
        r.check("v0.4.0", &green)
            .unwrap_err()
            .contains("the release set at")
    );
    // 5. A successful ci-gate on the tagged commit.
    r.sign("v0.3.0", &r.key);
    for runs in [
        gate(&head, "failure"),
        gate(&"0".repeat(40), "success"),
        br#"{"total_count":0,"check_runs":[]}"#.to_vec(),
        b"not json".to_vec(),
    ] {
        assert!(r.check("v0.3.0", &runs).unwrap_err().contains("058 3.1.1"));
    }
    assert!(r.check("v0.3.0", &green).is_ok());
    // 4. Reachable from main.
    r.git(&["checkout", "-q", "-b", "side"]);
    let side = r.commit("0.5.0");
    r.sign("v0.5.0", &r.key);
    let err = r.check("v0.5.0", &gate(&side, "success")).unwrap_err();
    assert!(err.contains("not reachable from refs/heads/main"), "{err}");
}

// 3.5.2 for crates and npm -------------------------------------------------

#[derive(Default)]
struct Fake {
    /// The public checksum per name.
    public: BTreeMap<String, String>,
    /// What an upload makes public, per name (absent: the item's own).
    lands_as: BTreeMap<String, String>,
    /// Uploads that fail without landing.
    fails: Vec<String>,
    unknown: Vec<String>,
    /// Names public without npm provenance (A-87), and uploads that land so.
    unattested: Vec<String>,
    published: Vec<String>,
    lag: u32,
    /// 076 3.5: what packaging each name just before its upload gives
    /// (absent: the run's attested bytes), and the names checked.
    packaged: BTreeMap<String, Vec<u8>>,
    checked: Vec<String>,
}

impl Publisher for Fake {
    fn lookup(&mut self, item: &Item, _: &str) -> Lookup {
        if self.unknown.contains(&item.name) {
            return Lookup::Unknown {
                detail: "index HTTP 503".into(),
            };
        }
        match self.public.get(&item.name) {
            Some(c) if self.lag == 0 && self.unattested.contains(&item.name) => {
                Lookup::Unattested {
                    checksum: c.clone(),
                }
            }
            Some(c) if self.lag == 0 => Lookup::Visible {
                checksum: c.clone(),
            },
            _ => Lookup::Absent,
        }
    }
    fn check_before_upload(&mut self, item: &Item, _: &str) -> Result<(), String> {
        self.checked.push(item.name.clone());
        match self.packaged.get(&item.name) {
            Some(bytes) => tagged::packaged_matches(item, bytes),
            // `item` attests `sha256_hex(name)`: the name's own bytes.
            None => tagged::packaged_matches(item, item.name.as_bytes()),
        }
    }
    fn publish(&mut self, item: &Item, _: &str) -> Result<(), String> {
        self.published.push(item.name.clone());
        if self.fails.contains(&item.name) {
            return Err("HTTP 403: no trusted publisher".into());
        }
        let c = self
            .lands_as
            .get(&item.name)
            .unwrap_or(&item.expected)
            .clone();
        self.public.insert(item.name.clone(), c);
        Ok(())
    }
    fn wait(&mut self) {
        self.lag = self.lag.saturating_sub(1);
    }
    fn now(&mut self) -> String {
        tagged::rfc3339(1_761_634_800)
    }
}

fn item(kind: &str, name: &str) -> Item {
    let expected = if kind == "npm" {
        fa::integrity(name.as_bytes())
    } else {
        sha256_hex(name.as_bytes())
    };
    Item {
        kind: kind.into(),
        name: name.into(),
        file: format!("{name}.file"),
        sha256: sha256_hex(name.as_bytes()),
        expected,
    }
}

fn record() -> Record {
    Record {
        schema: tagged::RECORD_SCHEMA.into(),
        version: "0.3.0".into(),
        tag: "v0.3.0".into(),
        commit: "c".repeat(40),
        manifest_sha256: "d".repeat(64),
        entries: vec![],
    }
}

#[test]
fn absent_items_are_published_in_order_and_recorded() {
    for kind in ["crate", "npm"] {
        let items = [item(kind, "a"), item(kind, "b")];
        let mut fake = Fake {
            lag: 2,
            ..Fake::default()
        };
        let mut r = record();
        tagged::publish_items(&items, "0.3.0", 5, &mut fake, &mut r).unwrap();
        assert_eq!(fake.published, ["a", "b"]);
        assert_eq!(r.entries.len(), 2);
        assert!(r.entries.iter().all(|e| e.outcome == "published"));
        assert_eq!(r.entries[0].observed, items[0].expected);
        assert_eq!(r.entries[0].time, "2025-10-28T07:00:00Z");
    }
}

// 076 3.5: each absent item is compared just before its own upload; a
// present one is not packaged again.
#[test]
fn each_upload_is_preceded_by_its_comparison_and_present_items_are_not_packaged() {
    let items = [item("crate", "a"), item("crate", "b")];
    let mut fake = Fake::default();
    fake.public.insert("a".into(), items[0].expected.clone());
    let mut r = record();
    tagged::publish_items(&items, "0.3.0", 5, &mut fake, &mut r).unwrap();
    assert_eq!(fake.checked, ["b"]);
    assert_eq!(fake.published, ["b"]);
}

// 076 3.5: bytes packaged before the upload that differ from the attested
// file stop the run with nothing uploaded, recorded or attempted after.
#[test]
fn a_crate_packaged_differently_from_the_attested_file_is_never_uploaded() {
    let items = [item("crate", "a"), item("crate", "b"), item("crate", "c")];
    let mut fake = Fake::default();
    fake.packaged.insert("b".into(), b"repackaged".to_vec());
    let mut r = record();
    let err = tagged::publish_items(&items, "0.3.0", 5, &mut fake, &mut r).unwrap_err();
    assert!(err.contains("076 3.5: crate b@0.3.0"), "{err}");
    assert!(err.contains(&sha256_hex(b"repackaged")), "{err}");
    assert!(err.contains(&items[1].sha256), "{err}");
    assert!(
        err.contains("it is not uploaded, and no later item is tried"),
        "{err}"
    );
    assert_eq!(fake.published, ["a"]);
    assert_eq!(fake.checked, ["a", "b"]);
    assert_eq!(r.entries.len(), 1);
    assert_eq!(r.entries[0].name, "a");
}

// 076 3.5: the file compared before an upload is the one `cargo package`
// writes for the crate and version; a release set naming a path, `..` or
// another file is refused before anything is removed or read.
#[test]
fn the_packaged_file_is_derived_from_name_and_version_and_nothing_else() {
    let mut it = item("crate", "rustev-core");
    it.file = "rustev-core-0.9.0.crate".into();
    assert_eq!(
        tagged::packaged_file(&it, "0.9.0").unwrap(),
        "rustev-core-0.9.0.crate"
    );
    for file in [
        "/home/runner/.cargo/credentials.toml",
        "../../credentials.toml",
        "rustev-core-0.8.0.crate",
        "sub/rustev-core-0.9.0.crate",
    ] {
        it.file = file.into();
        let err = tagged::packaged_file(&it, "0.9.0").unwrap_err();
        assert!(
            err.contains("076 3.5") && err.contains("not rustev-core-0.9.0.crate"),
            "{err}"
        );
    }
    for (name, version) in [
        ("../x", "0.9.0"),
        ("x", "../0.9.0"),
        ("", "0.9.0"),
        ("x/y", "1"),
    ] {
        let mut it = item("crate", "x");
        it.name = name.into();
        it.file = format!("{name}-{version}.crate");
        let err = tagged::packaged_file(&it, version).unwrap_err();
        assert!(err.contains("not a plain crate name and version"), "{err}");
    }
}

#[test]
fn present_and_equal_is_skipped_without_an_upload() {
    for kind in ["crate", "npm"] {
        let items = [item(kind, "a"), item(kind, "b")];
        let mut fake = Fake::default();
        fake.public.insert("a".into(), items[0].expected.clone());
        let mut r = record();
        tagged::publish_items(&items, "0.3.0", 5, &mut fake, &mut r).unwrap();
        assert_eq!(fake.published, ["b"]);
        assert_eq!(r.entries[0].outcome, "present");
        assert_eq!(r.entries[1].outcome, "published");
    }
}

#[test]
fn present_and_different_fails_and_republishes_nothing() {
    for kind in ["crate", "npm"] {
        let items = [item(kind, "a"), item(kind, "b")];
        let mut fake = Fake::default();
        fake.public.insert("a".into(), "other".into());
        let mut r = record();
        let err = tagged::publish_items(&items, "0.3.0", 5, &mut fake, &mut r).unwrap_err();
        assert!(
            err.contains("058 3.5.2") && err.contains("nothing is republished"),
            "{err}"
        );
        assert!(fake.published.is_empty() && r.entries.is_empty());
    }
}

#[test]
fn present_without_provenance_fails_and_republishes_nothing() {
    // A-87: an npm version published by hand from the run's own tarball has
    // the run's integrity but no provenance; it is refused, not `present`.
    let items = [item("npm", "a"), item("npm", "b")];
    let mut fake = Fake::default();
    fake.public.insert("a".into(), items[0].expected.clone());
    fake.unattested.push("a".into());
    let mut r = record();
    let err = tagged::publish_items(&items, "0.3.0", 5, &mut fake, &mut r).unwrap_err();
    assert!(
        err.contains("A-87") && err.contains("without npm provenance"),
        "{err}"
    );
    assert!(fake.published.is_empty() && r.entries.is_empty());
}

#[test]
fn an_upload_that_lands_without_provenance_fails() {
    let items = [item("npm", "a"), item("npm", "b")];
    let mut fake = Fake {
        unattested: vec!["a".into()],
        ..Fake::default()
    };
    let mut r = record();
    let err = tagged::publish_items(&items, "0.3.0", 5, &mut fake, &mut r).unwrap_err();
    assert!(err.contains("A-87"), "{err}");
    assert_eq!(fake.published, ["a"]);
    assert!(r.entries.is_empty());
}

#[test]
fn a_listing_with_another_checksum_fails_before_the_next_item() {
    let items = [item("crate", "a"), item("crate", "b")];
    let mut fake = Fake::default();
    fake.lands_as.insert("a".into(), "rebuilt".into());
    let mut r = record();
    let err = tagged::publish_items(&items, "0.3.0", 5, &mut fake, &mut r).unwrap_err();
    assert!(err.contains("058 3.3.1"), "{err}");
    assert_eq!(fake.published, ["a"]);
}

#[test]
fn unknown_state_a_refused_upload_or_no_visibility_fails() {
    let items = [item("crate", "a")];
    let mut fake = Fake {
        unknown: vec!["a".into()],
        ..Fake::default()
    };
    let err = tagged::publish_items(&items, "0.3.0", 5, &mut fake, &mut record()).unwrap_err();
    assert!(err.contains("unknown") && fake.published.is_empty());
    let mut fake = Fake {
        fails: vec!["a".into()],
        ..Fake::default()
    };
    let err = tagged::publish_items(&items, "0.3.0", 5, &mut fake, &mut record()).unwrap_err();
    assert!(err.contains("was not published"), "{err}");
    let mut fake = Fake {
        lag: 10,
        ..Fake::default()
    };
    let err = tagged::publish_items(&items, "0.3.0", 3, &mut fake, &mut record()).unwrap_err();
    assert!(err.contains("after 3 polls"), "{err}");
}

/// 3.3.2: npm is waited for at least 25 minutes per package (0.6.0's native
/// packages took more than 15), crates.io 10 minutes, and one npm package's
/// full wait leaves `publish-npm`'s 60-minute job at least half its time.
#[test]
fn registry_wait_bounds_follow_3_3() {
    let minutes = |polls: u32| u64::from(polls) * tagged::WAIT_SECONDS / 60;
    assert_eq!(minutes(tagged::CRATE_POLLS), 10);
    assert_eq!(minutes(tagged::NPM_POLLS), 25);
    assert!(minutes(tagged::NPM_POLLS) <= 30);
}

// The manifest from a run's artifacts (3.2.4) and the release ---------------

/// Spec 076: the evidence files a run's manifest names, written into `dir`,
/// with their digests. `changelog.md` is also an artifact (031 3.10).
fn evidence(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for name in manifest::required_evidence(false, true)
        .into_iter()
        .chain(["changelog.md"])
    {
        let bytes = match name {
            "allowed_signers" => manifest::ALLOWED_SIGNERS.as_bytes().to_vec(),
            "changelog.md" => b"release notes".to_vec(),
            other => format!("{other} of the run\n").into_bytes(),
        };
        write(&dir.join(name), &bytes);
        out.insert(name.to_string(), sha256_hex(&bytes));
    }
    out
}

/// A run's manifest at 0.3.0 built from its evidence and artifacts, staged
/// with every bundle and a publication record into a release directory.
fn release() -> (Scratch, ReleaseManifest, PathBuf) {
    let root = fresh_dir("rustev-tagged-release").unwrap();
    let mut set = ReleaseSet::parse(include_bytes!("../release-set.json")).unwrap();
    // The image's own fixture is tests/image.rs (060 3.4.1).
    set.image = None;
    set.version = "0.3.0".into();
    set.tag = "v0.3.0".into();
    set.upload_order = vec!["rustev-contract".into()];
    set.layers = vec![set.upload_order.clone()];
    set.npm = vec![set.npm.last().unwrap().clone()];
    let dir = root.join("release");
    write(&dir.join("rustev-contract-0.3.0.crate"), b"crate");
    let sbom = br#"{"bomFormat":"CycloneDX","specVersion":"1.5"}"#;
    write(&dir.join("sbom-rustev-contract.cdx.json"), sbom);
    write(&dir.join("changelog.md"), b"release notes");
    let artifacts = root.join("artifacts");
    let mut names = vec![("npm", "rustev-rustev-wasm-0.3.0.tgz".to_string())];
    for p in fa::PLATFORMS {
        names.push(("cli", format!("rustev-0.3.0-{p}.tar.gz")));
    }
    for (kind, name) in names {
        write(&artifacts.join(kind).join(&name), name.as_bytes());
        write(
            &artifacts.join("sbom").join(format!("{name}.cdx.json")),
            sbom,
        );
        if kind == "cli" {
            let line = format!("{}  {name}\n", sha256_hex(name.as_bytes()));
            write(
                &artifacts.join(kind).join(format!("{name}.sha256")),
                line.as_bytes(),
            );
            write(&dir.join(format!("{name}.sha256")), line.as_bytes());
        }
    }
    let inputs = Inputs {
        commit: "c".repeat(40),
        tree: "a".repeat(40),
        toolchain: Toolchain {
            rustc: "fixture".into(),
            cargo: "fixture".into(),
            host: "fixture".into(),
            audit: "fixture".into(),
        },
        source_date_epoch: 0,
        evidence: evidence(&dir),
        limitations: vec![],
    };
    let mut m = manifest::build(&set, &dir, inputs).unwrap();
    m.artifacts = fa::collect(&set, &dir, Some(&artifacts)).unwrap();
    m.msrv = "1.88".into();
    m.edition = "2024".into();
    m.tag_object = Some("e".repeat(40));
    fa::stage(&m, &dir, Some(&artifacts)).unwrap();
    manifest::write_files(&m, &dir).unwrap();
    for p in &m.packages {
        write(&dir.join(format!("{}.intoto.jsonl", p.crate_file)), b"{}");
    }
    for a in &m.artifacts {
        write(&dir.join(format!("{}.intoto.jsonl", a.name)), b"{}");
    }
    for (n, _) in manifest::evidence_only(&m) {
        write(&dir.join(format!("{n}.intoto.jsonl")), b"{}");
    }
    for n in ["release-manifest.json", "SHA256SUMS"] {
        write(&dir.join(format!("{n}.intoto.jsonl")), b"{}");
    }
    let mut r = Record::new(&m);
    for i in tagged::items(&m, "crate", Some(&dir))
        .unwrap()
        .into_iter()
        .chain(tagged::items(&m, "npm", Some(&dir)).unwrap())
    {
        r.entries.push(tagged::Entry {
            kind: i.kind,
            name: i.name,
            file: i.file,
            sha256: i.sha256,
            observed: i.expected,
            outcome: "published".into(),
            time: tagged::rfc3339(0),
        });
    }
    r.write(&dir.join("publication.json")).unwrap();
    (root, m, dir)
}

#[test]
fn the_run_manifest_names_the_tag_object_and_lists_every_artifact() {
    let (_root, m, dir) = release();
    let bytes = std::fs::read(dir.join("release-manifest.json")).unwrap();
    let parsed = ReleaseManifest::parse(&bytes).unwrap();
    assert_eq!(parsed.tag_object.as_deref(), Some("e".repeat(40).as_str()));
    // A manifest made before spec 058 names no tag object and still parses.
    let mut old = parsed.clone();
    old.tag_object = None;
    assert!(
        !String::from_utf8(old.canonical())
            .unwrap()
            .contains("tag_object")
    );
    ReleaseManifest::parse(&old.canonical()).unwrap();
    // SHA256SUMS lists every crate and artifact the run built.
    let sums = std::fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
    // Spec 076 3.2.3: and every evidence file that is not an artifact.
    assert_eq!(
        sums.lines().count(),
        m.packages.len() + m.artifacts.len() + manifest::evidence_only(&m).len()
    );
    assert_eq!(manifest::evidence_only(&m).len(), 10);
    assert!(
        m.artifacts
            .iter()
            .any(|a| a.kind == "npm" && a.integrity.is_some())
    );
    // No signature is an input or an asset.
    let assets = tagged::verify_assets(&m, &dir).unwrap();
    assert!(!assets.keys().any(|n| n.ends_with(".sig")));
    assert!(assets.contains_key("publication.json"));
    assert!(assets.contains_key("SHA256SUMS.intoto.jsonl"));
}

#[test]
fn verify_assets_names_a_missing_bundle_a_changed_byte_and_an_unrecorded_package() {
    let (_root, m, dir) = release();
    std::fs::remove_file(dir.join("release-manifest.json.intoto.jsonl")).unwrap();
    std::fs::write(dir.join("rustev-contract-0.3.0.crate"), b"crate!").unwrap();
    let mut r: Record =
        serde_json::from_slice(&std::fs::read(dir.join("publication.json")).unwrap()).unwrap();
    r.entries.retain(|e| e.kind != "npm");
    r.write(&dir.join("publication.json")).unwrap();
    let problems = tagged::verify_assets(&m, &dir).unwrap_err();
    let all = problems.join("\n");
    assert!(all.contains("release-manifest.json.intoto.jsonl"), "{all}");
    assert!(all.contains("rustev-contract-0.3.0.crate differs"), "{all}");
    assert!(
        all.contains("npm @rustev/rustev-wasm is not recorded"),
        "{all}"
    );
    // A crate on disk that is not the manifest's never reaches a registry.
    assert!(
        tagged::items(&m, "crate", Some(&dir))
            .unwrap_err()
            .contains("not the run's verified")
    );
}

#[derive(Default)]
struct Gh {
    present: Option<Release>,
    creates: Vec<bool>,
}

impl Releases for Gh {
    fn lookup(&mut self, _: &str) -> Result<Option<Release>, String> {
        Ok(self.present.clone())
    }
    fn create_release(
        &mut self,
        _: &str,
        notes: &str,
        assets: &Assets,
        pre: bool,
    ) -> Result<(), String> {
        assert_eq!(notes, "release notes");
        self.creates.push(pre);
        self.present = Some(Release {
            prerelease: pre,
            assets: assets
                .iter()
                .map(|(n, b)| (n.clone(), sha256_hex(b)))
                .collect(),
        });
        Ok(())
    }
}

#[test]
fn the_github_release_is_created_once_and_never_replaced() {
    let (_root, m, dir) = release();
    let assets = tagged::verify_assets(&m, &dir).unwrap();
    let notes = tagged::notes(&m, &assets).unwrap();
    let mut gh = Gh::default();
    // Absent: created, as a release marked latest.
    let o = tagged::publish_release(&mut gh, "v0.3.0", &notes, &assets, false).unwrap();
    assert_eq!(
        (o, gh.creates.as_slice()),
        (Outcome::Created, [false].as_slice())
    );
    // Present and equal: success, nothing uploaded.
    let o = tagged::publish_release(&mut gh, "v0.3.0", &notes, &assets, false).unwrap();
    assert_eq!((o, gh.creates.len()), (Outcome::Present, 1));
    // Present and different (an asset, or the flag): fails, replaces nothing.
    let mut other = assets.clone();
    other.insert("changelog.md".into(), b"edited".to_vec());
    let err = tagged::publish_release(&mut gh, "v0.3.0", &notes, &other, false).unwrap_err();
    assert!(err.contains("058 3.5.2"), "{err}");
    assert!(tagged::publish_release(&mut gh, "v0.3.0", &notes, &assets, true).is_err());
    assert_eq!(gh.creates.len(), 1);
}

#[test]
fn qualification_assets_beside_a_release_are_ignored_never_published() {
    let (_root, m, dir) = release();
    let assets = tagged::verify_assets(&m, &dir).unwrap();
    let notes = tagged::notes(&m, &assets).unwrap();
    let mut gh = Gh::default();
    tagged::publish_release(&mut gh, "v0.3.0", &notes, &assets, false).unwrap();
    // 060 3.7.2: the owner attaches the qualification evidence; a rerun
    // still finds the release present and uploads nothing.
    let present = gh.present.as_mut().unwrap();
    present
        .assets
        .insert("qualification-v0.3.0.json".into(), sha256_hex(b"{}"));
    present.assets.insert(
        "qualification-v0.3.0-linux-x64-gnu.tar.gz".into(),
        sha256_hex(b"bundle"),
    );
    let o = tagged::publish_release(&mut gh, "v0.3.0", &notes, &assets, false).unwrap();
    assert_eq!((o, gh.creates.len()), (Outcome::Present, 1));
    // Any other extra asset still fails and replaces nothing.
    gh.present
        .as_mut()
        .unwrap()
        .assets
        .insert("extra.txt".into(), sha256_hex(b"x"));
    let err = tagged::publish_release(&mut gh, "v0.3.0", &notes, &assets, false).unwrap_err();
    assert!(err.contains("058 3.5.2"), "{err}");
    // A run's own asset set never names qualification evidence.
    let mut own = assets.clone();
    own.insert("qualification-v0.3.0.json".into(), b"{}".to_vec());
    let mut fresh = Gh::default();
    let err = tagged::publish_release(&mut fresh, "v0.3.0", &notes, &own, false).unwrap_err();
    assert!(err.contains("060 3.7.2"), "{err}");
    assert!(fresh.creates.is_empty());
}

// 3.4.2 ------------------------------------------------------------------

fn steps(m: &ReleaseManifest, dir: &Path) {
    for platform in fa::PLATFORMS {
        for kind in KINDS {
            let passed = required(m, kind);
            let step = Step {
                schema: SCHEMA.into(),
                manifest_sha256: m.digest(),
                kind: (*kind).into(),
                platform: (*platform).into(),
                command: vec!["consumer".into()],
                exit_status: passed.then_some(0),
                output_digest: "f".repeat(64),
                lockfile_or_install_record: "records".into(),
                checksums: BTreeMap::from([("x".into(), "f".repeat(64))]),
                host: "h".into(),
                os: "o".into(),
                architecture: "a".into(),
                toolchain: "t".into(),
                node: "n".into(),
                npm_provenance: BTreeMap::new(),
                status: if passed {
                    Status::Passed
                } else {
                    Status::Excluded {
                        reason: "absent".into(),
                    }
                },
            };
            write(
                &dir.join(format!("{platform}.{kind}.json")),
                &serde_json::to_vec(&step).unwrap(),
            );
        }
    }
}

#[test]
fn qualify_needs_no_instruction_or_journal() {
    let (root, m, dir) = release();
    let evidence = root.join("evidence");
    steps(&m, &evidence);
    let q = tagged::qualify(&dir, &evidence, &"e".repeat(40)).unwrap();
    assert_eq!(q.state, State::Qualified);
    assert_eq!(q.manifest_sha256, m.digest());
    assert_eq!(q.evidence.len(), fa::PLATFORMS.len() * KINDS.len());
    // Another tag object than the manifest's is not this run's authority.
    let err = tagged::qualify(&dir, &evidence, &"0".repeat(40)).unwrap_err();
    assert!(err.contains("058 3.1.2"), "{err}");
    // A missing platform's step leaves the lifecycle unqualified.
    std::fs::remove_file(evidence.join("linux-x64-gnu.cli.json")).unwrap();
    assert!(tagged::qualify(&dir, &evidence, &"e".repeat(40)).is_err());
    // So does a package the record does not show public.
    steps(&m, &evidence);
    let mut r = Record::load(&dir.join("publication.json"), &m).unwrap();
    r.entries.pop();
    r.write(&dir.join("publication.json")).unwrap();
    let err = tagged::qualify(&dir, &evidence, &"e".repeat(40)).unwrap_err();
    assert!(err.contains("058 3.5.4"), "{err}");
}

#[test]
fn a_record_of_another_release_is_refused() {
    let (_root, m, dir) = release();
    let path = dir.join("publication.json");
    assert_eq!(Record::load(&path, &m).unwrap().entries.len(), 2);
    let mut other = m.clone();
    other.commit = "b".repeat(40);
    assert!(
        Record::load(&path, &other)
            .unwrap_err()
            .contains("another release")
    );
    assert!(
        Record::load(&dir.join("absent.json"), &m)
            .unwrap()
            .entries
            .is_empty()
    );
}

#[test]
fn an_npm_artifact_without_package_or_integrity_is_refused() {
    let (_root, m, _dir) = release();
    assert!(tagged::items(&m, "npm", None).is_ok());
    for field in ["package", "integrity"] {
        let mut m = m.clone();
        let a = m.artifacts.iter_mut().find(|a| a.kind == "npm").unwrap();
        match field {
            "package" => a.package = None,
            _ => a.integrity = None,
        }
        let err = tagged::items(&m, "npm", None).unwrap_err();
        assert!(
            err.contains("without package or integrity"),
            "{field}: {err}"
        );
    }
}

/// 060 3.7.3: a release that accepts uploads. Every upload lands, unless
/// `fail_on` names it; `gh release upload` without `--clobber` refuses a
/// present name, so the fake does too.
#[derive(Default)]
struct Attach {
    present: Option<Release>,
    uploads: Vec<String>,
    fail_on: Option<String>,
}

impl Releases for Attach {
    fn lookup(&mut self, _: &str) -> Result<Option<Release>, String> {
        Ok(self.present.clone())
    }
    fn create_release(&mut self, _: &str, _: &str, _: &Assets, _: bool) -> Result<(), String> {
        panic!("attaching never creates a release")
    }
}

impl AssetUploads for Attach {
    fn upload_asset(&mut self, _: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
        if self.fail_on.as_deref() == Some(name) {
            return Err(format!("{name}: HTTP 502"));
        }
        let release = self.present.as_mut().expect("a release");
        assert!(
            release
                .assets
                .insert(name.into(), sha256_hex(bytes))
                .is_none(),
            "{name} replaced"
        );
        self.uploads.push(name.into());
        Ok(())
    }
}

fn qualification_assets(tag: &str, state: State) -> Assets {
    let record = tagged::Qualification {
        schema: tagged::QUALIFICATION_SCHEMA.into(),
        version: tag.trim_start_matches('v').into(),
        tag: tag.into(),
        commit: "0".repeat(40),
        manifest_sha256: "1".repeat(64),
        state,
        evidence: BTreeMap::new(),
    };
    let names = tagged::qualification_asset_names(tag);
    let mut assets = Assets::new();
    assets.insert(names[0].clone(), serde_json::to_vec(&record).unwrap());
    for (i, n) in names[1..].iter().enumerate() {
        assets.insert(n.clone(), vec![0x1f, 0x8b, 8, i as u8]);
    }
    assets
}

fn published_release() -> Attach {
    let mut assets = BTreeMap::new();
    assets.insert("release-manifest.json".into(), sha256_hex(b"m"));
    Attach {
        present: Some(Release {
            prerelease: false,
            assets,
        }),
        ..Attach::default()
    }
}

#[test]
fn qualification_evidence_is_attached_once_and_never_replaced() {
    let tag = "v0.5.0";
    let names = tagged::qualification_asset_names(tag);
    assert_eq!(names.len(), 1 + fa::PLATFORMS.len());
    assert_eq!(names[0], "qualification-v0.5.0.json");
    assert!(names.contains(&"qualification-v0.5.0-win32-x64-msvc.tar.gz".to_string()));
    let assets = qualification_assets(tag, State::Qualified);

    // A partial upload resumes: the rerun uploads only what is missing.
    let mut gh = published_release();
    gh.fail_on = Some(names[3].clone());
    let err = tagged::attach_qualification(&mut gh, tag, &assets).unwrap_err();
    assert!(
        err.contains("060 3.7.3") && err.contains("HTTP 502"),
        "{err}"
    );
    assert_eq!(gh.uploads, names[..3]);
    gh.fail_on = None;
    let done = tagged::attach_qualification(&mut gh, tag, &assets).unwrap();
    assert_eq!(gh.uploads, names);
    assert_eq!(
        done.iter().map(|(_, o)| o.clone()).collect::<Vec<_>>(),
        [
            vec![tagged::Attached::Present; 3],
            vec![tagged::Attached::Uploaded; names.len() - 3]
        ]
        .concat()
    );
    // The release's own assets are untouched.
    assert!(
        gh.present
            .as_ref()
            .unwrap()
            .assets
            .contains_key("release-manifest.json")
    );

    // A second qualification of the tag finds every name present: the first
    // record and bundles are kept, never replaced.
    let mut again = qualification_assets(tag, State::Qualified);
    again.insert(names[1].clone(), vec![0x1f, 0x8b, 8, 99]);
    let done = tagged::attach_qualification(&mut gh, tag, &again).unwrap();
    assert_eq!(gh.uploads.len(), names.len());
    assert_eq!(done[1], (names[1].clone(), tagged::Attached::PresentOther));
    assert_eq!(done[0].1, tagged::Attached::Present);
}

#[test]
fn qualification_evidence_is_refused_before_any_upload() {
    let tag = "v0.5.0";
    let names = tagged::qualification_asset_names(tag);
    let refused = |gh: &mut Attach, tag: &str, assets: &Assets| {
        let err = tagged::attach_qualification(gh, tag, assets).unwrap_err();
        assert!(gh.uploads.is_empty(), "{err}");
        err
    };
    // Only a run that recorded `qualified`.
    let err = refused(
        &mut published_release(),
        tag,
        &qualification_assets(tag, State::Released),
    );
    assert!(err.contains("not qualified"), "{err}");
    // Another tag's record.
    let mut other = qualification_assets("v0.4.0", State::Qualified);
    let bundles: Vec<(String, Vec<u8>)> = qualification_assets(tag, State::Qualified)
        .into_iter()
        .filter(|(n, _)| *n != names[0])
        .collect();
    other = std::iter::once((
        names[0].clone(),
        other.remove("qualification-v0.4.0.json").unwrap(),
    ))
    .chain(bundles)
    .collect();
    let err = refused(&mut published_release(), tag, &other);
    assert!(err.contains("is not v0.5.0's record"), "{err}");
    // A missing bundle, an extra file, a bundle that is not gzip.
    let mut missing = qualification_assets(tag, State::Qualified);
    missing.remove(&names[2]);
    assert!(refused(&mut published_release(), tag, &missing).contains("exactly"));
    let mut extra = qualification_assets(tag, State::Qualified);
    extra.insert("qualification-v0.5.0-notes.txt".into(), b"x".to_vec());
    assert!(refused(&mut published_release(), tag, &extra).contains("exactly"));
    let mut plain = qualification_assets(tag, State::Qualified);
    plain.insert(names[4].clone(), b"tar".to_vec());
    assert!(refused(&mut published_release(), tag, &plain).contains("not a gzip"));
    // A candidate, a missing release and a pre-release.
    let good = qualification_assets(tag, State::Qualified);
    assert!(refused(&mut published_release(), "v0.5.0-rc.1", &good).contains("candidate"));
    assert!(refused(&mut Attach::default(), tag, &good).contains("no release"));
    let mut pre = published_release();
    pre.present.as_mut().unwrap().prerelease = true;
    assert!(refused(&mut pre, tag, &good).contains("pre-release"));
}

// Spec 076 3.2.1, 3.3.2 and 3.4.1: every evidence file, the cross-runner
// comparisons and the signing record are attested release assets.
#[test]
fn every_evidence_file_is_an_attested_asset_with_the_manifests_digest() {
    let (_root, m, dir) = release();
    let assets = tagged::verify_assets(&m, &dir).unwrap();
    for name in [
        "compare.txt",
        "deny.txt",
        "toolchain.txt",
        "allowed_signers",
        "crate-reproducibility.txt",
        "artifact-reproducibility.json",
    ] {
        assert!(assets.contains_key(name), "{name} is not an asset");
        assert!(assets.contains_key(&format!("{name}.intoto.jsonl")));
    }
    let sums = std::fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
    let line = format!(
        "{}  allowed_signers\n",
        sha256_hex(manifest::ALLOWED_SIGNERS.as_bytes())
    );
    assert!(sums.contains(&line), "{sums}");
    // A changelog that is both artifact and evidence is listed once.
    assert_eq!(sums.matches("  changelog.md\n").count(), 1);

    // Missing, empty, changed, or without its bundle: each is named. An
    // empty asset is refused by `verify_assets`' own `take` ("058 3.4.1:
    // <name> is empty") before any digest is compared.
    type Change<'a> = &'a dyn Fn(&Path);
    let cases: [(&str, Change); 4] = [
        ("deny.txt: ", &|d| {
            std::fs::remove_file(d.join("deny.txt")).unwrap()
        }),
        ("toolchain.txt is empty", &|d| {
            write(&d.join("toolchain.txt"), b"")
        }),
        (
            "allowed_signers differs from the manifest's evidence digest",
            &|d| write(&d.join("allowed_signers"), b"someone else ssh-ed25519 AAAA"),
        ),
        ("crate-reproducibility.txt.intoto.jsonl", &|d| {
            std::fs::remove_file(d.join("crate-reproducibility.txt.intoto.jsonl")).unwrap()
        }),
    ];
    for (want, change) in cases {
        let (_root, m, dir) = release();
        change(&dir);
        let problems = tagged::verify_assets(&m, &dir).unwrap_err();
        assert!(
            problems.iter().any(|p| p.contains(want)),
            "{want}: {problems:?}"
        );
    }
}

// Spec 076 3.3.2: only a manifest written from a run's artifacts binds the
// cross-runner comparisons; a candidate names no evidence (053 3.2.3).
#[test]
fn required_evidence_binds_the_cross_runner_comparisons_of_a_run() {
    let run = manifest::required_evidence(false, true);
    let local = manifest::required_evidence(false, false);
    for name in ["crate-reproducibility.txt", "artifact-reproducibility.json"] {
        assert!(run.contains(&name));
        assert!(!local.contains(&name));
    }
    for name in ["compare.txt", "toolchain.txt", "allowed_signers"] {
        assert!(run.contains(&name) && local.contains(&name));
    }
    assert!(manifest::required_evidence(true, true).is_empty());
}

// Spec 076 3.2.4: a credential in an evidence file stops the manifest; a
// runner path does not.
#[test]
fn evidence_with_a_credential_is_refused_and_runner_paths_are_not() {
    let deny = b"warning[unmatched-skip]\n  /home/runner/work/rustev/rustev/tools/rustev-release/deny.toml:67:14\n";
    assert!(manifest::evidence_credentials("deny.txt", deny).is_empty());
    let token = format!("token: npm_{}\n", "a1B2".repeat(10));
    let found = manifest::evidence_credentials("deny.txt", token.as_bytes());
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("deny.txt holds a npm-token"), "{found:?}");
}

// Spec 076 3.6: both packaging runs used the manifest's rustc and cargo.
#[test]
fn the_manifest_toolchain_must_be_the_packaging_runs() {
    let rustc = "rustc 1.100.1 (ded5c06cf 2026-11-05)";
    let cargo = "cargo 1.100.1 (3acc79c0c 2026-11-05)";
    let run = |name: &str, r: &str, c: &str| {
        format!(
            "run {name}\n{r}\nbinary: rustc\nhost: x86_64-unknown-linux-gnu\n{c}\nrelease: 1.100.1\n"
        )
    };
    let both = run("a", rustc, cargo) + &run("b", rustc, cargo);
    assert!(manifest::toolchain_problems(&both, rustc, cargo).is_empty());
    let other = run("a", rustc, cargo) + &run("b", "rustc 1.98.1 (48a229cea 2026-09-01)", cargo);
    let p = manifest::toolchain_problems(&other, rustc, cargo);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(p[0].contains("run b packaged with \"rustc 1.98.1"), "{p:?}");
    let other_cargo = run("a", rustc, "cargo 1.99.0 (x 2026-10-01)") + &run("b", rustc, cargo);
    assert_eq!(
        manifest::toolchain_problems(&other_cargo, rustc, cargo).len(),
        1
    );
    let one = run("a", rustc, cargo);
    let p = manifest::toolchain_problems(&one, rustc, cargo);
    assert_eq!(
        p,
        vec!["076 3.6: toolchain.txt records no run b".to_string()]
    );
    assert_eq!(manifest::toolchain_problems("", rustc, cargo).len(), 2);
}
