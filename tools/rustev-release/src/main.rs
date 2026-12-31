//! `rustev-release`: the release checks of spec 021 and the tagged run of
//! spec 058. Only `publish-crates`, `publish-npm` and `github-release`
//! publish, with the credentials the release workflow supplies; nothing here
//! tags or signs.
//!
//! `rustev-release manifests` runs `cargo metadata` for this workspace and
//! exits 1 naming every violation of the release set's manifest policy,
//! and of the npm members' `package.json` (spec 031 3.1).
//!
//! `rustev-release archives <dir>` unpacks each member's `.crate` from
//! `<dir>` (as `cargo package` writes them), prints the archive evidence as
//! JSON and exits 1 naming every violation of the archive policy (3.5).
//!
//! `rustev-release compare <dir-a> <dir-b>` exits 1 naming every difference
//! between two packaging runs' archives (3.7).
//!
//! `rustev-release unpacked <dir> <work> [<toolchain>]` tests each member's
//! unpacked archive outside any workspace, offline, against a vendored
//! source of the candidate archives and the locked third-party crates
//! (3.7). `<work>` must not lie inside a Cargo workspace.
//!
//! `rustev-release deps` prints the dependency report of 3.6 (normal and
//! build closure, development-only additions, each with source, checksum
//! and license) and exits 1 on a missing license or checksum.
//!
//! `rustev-release manifest <evidence-dir> [<artifacts-dir>]` writes the
//! canonical `release-manifest.json` and `SHA256SUMS` for the archives in
//! `<evidence-dir>/a` at the clean commit at HEAD (3.8): the dry run's
//! manifest. A tagged run writes its own through `run-manifest` below and
//! attests it; neither is signed or read back as an input (spec 058 3.2.4).
//!
//! `rustev-release changelog <out.md> [<previous tag>]` writes the release
//! changelog generated from the governed corpus (spec 031, 3.10) through
//! `spec-spine registry list --json` at the clean commit at HEAD and, when a
//! previous release is named, at that tag. It reads only the repository, and
//! exits 1 when a superseded version breaks its support window (3.6.2).
//!
//! Spec 058's tagged run: `tag <tag> <main-ref> <check-runs.json>` checks
//! 3.1.1 and prints the run's identity; `run-manifest <evidence-dir>
//! <artifacts-dir> <tag>` writes the run's manifest naming the tag object;
//! `publish-crates` and `publish-npm <release-dir> <publication.json>`
//! publish idempotently through the trusted-publishing credentials `cargo`
//! and `npm` read; `github-release <release-dir>` creates the release once;
//! `verify-assets <release-dir>` and `observe-registries <manifest>` check
//! what was published; `qualify <release-dir> <evidence-dir>` records the
//! lifecycle with no instruction or journal; `attach-qualification <tag>
//! <assets-dir>` adds a qualified record and its platform bundles to the
//! tag's release, uploading only names not present (spec 060 3.7.3).
//!
//! Spec 060's image: `verify-image <release-dir>` checks the registry
//! against the manifest's image (3.4.2); `image-tag <release-dir>
//! <index-out>` writes the OCI index to push and prints whether the tag is
//! `absent` or already `present` with the run's index, failing on another
//! (3.3.2, 3.3.3). `image-plan <amd64.oci.tar> <arm64.oci.tar> <tag>
//! <out-dir>` writes the image entry and index for a check by hand, which
//! `verify-image <image.json> [<repository>]` reads. None of them pushes.
//!
//! `rustev-release exceptions <YYYY-MM-DD>` exits 1 unless every advisory
//! `deny.toml` ignores has an owner-approved exception unexpired on that
//! date (3.6).
//!
//! `rustev-release image-scan <YYYY-MM-DD> <platform>=<grype.json>...` exits
//! 1 unless every finding of the image scan is covered by an unexpired entry
//! of `image-exceptions.json` and every entry is used (spec 060 3.2).

use std::path::Path;
use std::process::{Command, ExitCode};

use rustev_release::archive::{ArchivePolicy, evidence, unpack_bytes};
use rustev_release::{Metadata, ReleaseSet, check_manifests};

const SET: &str = include_str!("../release-set.json");
const POLICY: &str = include_str!("../archive-policy.json");
const DENY: &str = include_str!("../deny.toml");
const EXCEPTIONS: &str = include_str!("../advisory-exceptions.json");
const IMAGE_EXCEPTIONS: &str = include_str!("../image-exceptions.json");
const DECISIONS: &str = include_str!("../../../docs/decisions/00-founding-decisions.md");
const LOCK: &str = include_str!("../../../Cargo.lock");

fn metadata() -> Result<Metadata, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let out = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked"])
        .output()
        .map_err(|e| format!("could not run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("unreadable cargo metadata: {e}"))
}

fn manifests(set: &ReleaseSet) -> ExitCode {
    let meta = match metadata() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let mut violations: Vec<String> = check_manifests(set, &meta)
        .iter()
        .map(ToString::to_string)
        .collect();
    // Spec 031 3.1: the npm members' manifests, read from this checkout.
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    violations.extend(
        rustev_release::npm::check_npm(set, |p| {
            std::fs::read(root.join(p)).map_err(|e| format!("{p}: {e}"))
        })
        .iter()
        .map(ToString::to_string),
    );
    if violations.is_empty() {
        println!(
            "release set {}: {} crate(s) pass the manifest policy of spec 021 and {} npm package(s) that of spec 031 3.1 (candidate evidence only)",
            set.version,
            set.upload_order.len(),
            set.npm.len()
        );
        ExitCode::SUCCESS
    } else {
        for v in &violations {
            eprintln!("{v}");
        }
        ExitCode::from(1)
    }
}

fn archives(set: &ReleaseSet, dir: &str) -> ExitCode {
    let policy = match ArchivePolicy::parse(POLICY.as_bytes()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let scratch = std::env::temp_dir().join(format!("rustev-release-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    // Every path, failing or not, removes the scratch directory below.
    let result = (|| -> Result<Vec<_>, String> {
        let mut report = Vec::new();
        for name in &set.upload_order {
            let root = format!("{name}-{}", set.version);
            let path = std::path::Path::new(dir).join(format!("{root}.crate"));
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let files = unpack_bytes(&bytes, &path, &scratch.join(name), &root)?;
            report.push(evidence(&policy, name, &set.version, &bytes, &files));
        }
        Ok(report)
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    let report = match result {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let mut failed = false;
    for v in report.iter().flat_map(|ev| &ev.violations) {
        eprintln!("{v}");
        failed = true;
    }
    match serde_json::to_string_pretty(&report) {
        Ok(json) => println!("{json}"),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn compare(set: &ReleaseSet, a: &str, b: &str) -> ExitCode {
    let scratch = match rustev_release::repro::fresh_dir("rustev-release-cmp") {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let result = rustev_release::repro::compare(set, Path::new(a), Path::new(b), &scratch);
    // `scratch` is removed when it drops, on every path.
    match result {
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
        Ok(d) if d.is_empty() => {
            println!(
                "{} archive(s) byte-identical between the two runs",
                set.upload_order.len()
            );
            ExitCode::SUCCESS
        }
        Ok(d) => {
            for x in &d {
                // The differences are the evidence: stdout, like the
                // success line, so a caller capturing stdout sees them.
                println!("{x}");
            }
            ExitCode::from(1)
        }
    }
}

/// The development toolchain pinned by the workspace's `rust-toolchain.toml`.
fn pinned_toolchain() -> Option<String> {
    let text = include_str!("../../../rust-toolchain.toml");
    // Exactly `channel = "<value>"`: the key alone, a double-quoted value.
    text.lines().find_map(|l| {
        let (key, value) = l.split_once('=')?;
        if key.trim() != "channel" {
            return None;
        }
        let value = value.trim();
        let inner = value.strip_prefix('"')?.split('"').next()?;
        (!inner.is_empty()).then(|| inner.to_string())
    })
}

fn unpacked(set: &ReleaseSet, dir: &str, work: &str, toolchain: Option<&str>) -> ExitCode {
    let work = Path::new(work);
    // Refuse a path inside a workspace before creating anything there: the
    // nearest existing ancestor is resolved (symlinks and `..` included), and
    // the part below it does not exist yet, so it holds no `Cargo.toml`.
    let absolute = std::env::current_dir()
        .map(|d| d.join(work))
        .unwrap_or_else(|_| work.to_path_buf());
    let existing = absolute
        .ancestors()
        .find(|a| a.exists())
        .and_then(|a| a.canonicalize().ok());
    if existing.is_some_and(|e| e.ancestors().any(|a| a.join("Cargo.toml").exists())) {
        eprintln!(
            "{} lies inside a Cargo workspace; use a directory outside it (3.7)",
            work.display()
        );
        return ExitCode::from(2);
    }
    // The outermost directory this command creates, if any.
    let first_new = work
        .ancestors()
        .take_while(|a| !a.exists())
        .last()
        .map(Path::to_path_buf);
    if let Err(e) = std::fs::create_dir_all(work) {
        eprintln!("{}: {e}", work.display());
        return ExitCode::from(2);
    }
    let work = match work.canonicalize() {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if work.ancestors().any(|a| a.join("Cargo.toml").exists()) {
        // Remove what this command created rather than leave it behind.
        if let Some(d) = &first_new {
            let _ = std::fs::remove_dir_all(d);
        }
        eprintln!(
            "{} lies inside a Cargo workspace; use a directory outside it (3.7)",
            work.display()
        );
        return ExitCode::from(2);
    }
    let Some(toolchain) = toolchain.map(str::to_string).or_else(pinned_toolchain) else {
        eprintln!("no toolchain given and none pinned");
        return ExitCode::from(2);
    };
    let crates = match Path::new(dir).canonicalize() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{dir}: {e}");
            return ExitCode::from(2);
        }
    };
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let vendor = match rustev_release::repro::vendor(set, &workspace, &crates, &work, &toolchain) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let mut failed = false;
    for name in &set.upload_order {
        match rustev_release::repro::test_unpacked(
            name,
            &set.version,
            &crates,
            &vendor,
            &work,
            &toolchain,
        ) {
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
            Ok(o) if o.status.success() => {
                println!("{name} {}: unpacked tests pass on {toolchain}", set.version)
            }
            Ok(o) => {
                failed = true;
                eprintln!(
                    "021 3.7: `{name}` unpacked tests fail on {toolchain}:\n{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                );
            }
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// One value the candidate script needs, printed alone; refused unless it
/// is plain (no quote, space or control character), so the shell never
/// parses JSON or receives a value it could split or expand.
fn field(set: &ReleaseSet, name: &str) -> ExitCode {
    let values: Vec<String> = match name {
        "version" => vec![set.version.clone()],
        "packages" => set.upload_order.clone(),
        "excluded" => set.excluded.iter().map(|e| e.name.clone()).collect(),
        "msrv" => match metadata().map(|m| {
            m.packages
                .into_iter()
                .find(|p| Some(&p.name) == set.upload_order.first())
                .and_then(|p| p.rust_version)
        }) {
            Ok(Some(v)) => vec![v],
            Ok(None) => {
                eprintln!("no rust-version declared");
                return ExitCode::from(2);
            }
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        },
        "target" => match rustev_release::target_directory() {
            Ok(t) => vec![t],
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        },
        _ => {
            eprintln!("field is version, packages, excluded, msrv or target");
            return ExitCode::from(2);
        }
    };
    for v in &values {
        // A target directory is a path and may hold spaces; every other
        // field is a plain word the script may split. No value may hold a
        // control character (a newline would end it early).
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"._/-+@".contains(&b);
        let ok = !v.is_empty()
            && !v.chars().any(char::is_control)
            && (name == "target" || v.bytes().all(plain));
        if !ok {
            eprintln!("refusing the {name} value {v:?}");
            return ExitCode::from(2);
        }
        println!("{v}");
    }
    ExitCode::SUCCESS
}

fn deps(set: &ReleaseSet) -> ExitCode {
    let meta = match metadata() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let report = rustev_release::audit::report(set, &meta, LOCK);
    for p in &report.problems {
        eprintln!("{p}");
    }
    match serde_json::to_string_pretty(&report) {
        Ok(json) => println!("{json}"),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    }
    if report.problems.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// Today's UTC date as `YYYY-MM-DD`, from the system clock.
fn utc_today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    rustev_release::audit::civil_date(secs)
}

// Spec 060 3.2: every image finding covered by an unexpired exception, and
// every exception used. Each argument is `<platform>=<grype JSON report>`.
fn image_scan(today: &str, reports: &[&str]) -> Result<(), String> {
    let utc = utc_today();
    if today != utc {
        return Err(format!(
            "060 3.2: image-scan takes today's UTC date as YYYY-MM-DD ({utc}), not {today:?}"
        ));
    }
    if reports.is_empty() {
        return Err("060 3.2: image-scan needs at least one <platform>=<report>".into());
    }
    let mut found = Vec::new();
    for arg in reports {
        let (platform, path) = arg
            .split_once('=')
            .ok_or_else(|| format!("060 3.2: {arg:?} is not <platform>=<report>"))?;
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        match rustev_release::image_scan::db_built(&bytes) {
            Some(built) => println!("{platform}: scanned with the database built {built}"),
            None => println!("{platform}: the report names no database build date"),
        }
        found.extend(rustev_release::image_scan::findings(platform, &bytes)?);
    }
    let ex = rustev_release::image_scan::ImageExceptions::parse(IMAGE_EXCEPTIONS.as_bytes())?;
    let rows = rustev_release::image_scan::decision_dates(DECISIONS);
    let v = rustev_release::image_scan::check(&ex, &rows, &found, today);
    if v.is_empty() {
        println!(
            "060 3.2: {} finding(s), each under an unexpired exception; {} exception(s), each used",
            found.len(),
            ex.exceptions.len()
        );
        Ok(())
    } else {
        Err(v.join("\n"))
    }
}

fn exceptions(today: &str) -> ExitCode {
    // Expiry is judged against the real date: the argument must be a
    // `YYYY-MM-DD` date and today's UTC date, so a later date cannot pass an
    // expired exception.
    let well_formed = today.len() == 10
        && today.char_indices().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        });
    // One reading of the clock, for the check and its message alike.
    let utc = utc_today();
    if !well_formed || today != utc {
        eprintln!(
            "021 3.6: exceptions takes today's UTC date as YYYY-MM-DD ({utc}), not {today:?}"
        );
        return ExitCode::from(2);
    }
    let ex = match rustev_release::audit::Exceptions::parse(EXCEPTIONS.as_bytes()) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let ignored = rustev_release::audit::deny_ignored(DENY);
    let v = rustev_release::audit::check_exceptions(&ex, &ignored, today);
    if v.is_empty() {
        println!(
            "{} advisory exception(s), each owner-approved and unexpired on {today}",
            ex.exceptions.len()
        );
        ExitCode::SUCCESS
    } else {
        for x in &v {
            eprintln!("{x}");
        }
        ExitCode::from(1)
    }
}

/// The workspace's spec-spine (`.bin/spec-spine`, which `make tools`
/// installs, or `SPEC_SPINE`), accepted only at the exact version
/// `spec-spine.toml` pins, so no other binary can answer for the corpus.
fn spec_spine() -> Result<String, String> {
    let bin = std::env::var("SPEC_SPINE").unwrap_or_else(|_| ".bin/spec-spine".to_string());
    let toml =
        std::fs::read_to_string("spec-spine.toml").map_err(|e| format!("spec-spine.toml: {e}"))?;
    let pin = toml
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == "required_version").then(|| {
                v.trim()
                    .trim_matches('"')
                    .trim_start_matches('=')
                    .to_string()
            })
        })
        .ok_or("spec-spine.toml pins no required_version")?;
    let version = command_line(&bin, &["--version"])?;
    if version != format!("spec-spine {pin}") {
        return Err(format!(
            "{bin} is `{version}`, not the pinned spec-spine {pin}"
        ));
    }
    Ok(bin)
}

/// The previous tag's tree, extracted into a private directory, gets this
/// commit's spec-spine pin (031 3.10): the release reads both corpora with
/// the one pinned binary, and a pin moved between releases (0.31.0 at
/// v0.4.1, 0.32.0 since) must not refuse the listing. Only the private
/// copy's `[meta] required_version` line changes; the specs are read as
/// tagged.
fn repin(dir: &std::path::Path) -> Result<String, String> {
    let current =
        std::fs::read_to_string("spec-spine.toml").map_err(|e| format!("spec-spine.toml: {e}"))?;
    let line = current
        .lines()
        .find(|l| {
            l.split_once('=')
                .is_some_and(|(k, _)| k.trim() == "required_version")
        })
        .ok_or("spec-spine.toml pins no required_version")?;
    let path = dir.join("spec-spine.toml");
    let previous =
        std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut found = false;
    let mut text: String = previous
        .lines()
        .map(|l| {
            if l.split_once('=')
                .is_some_and(|(k, _)| k.trim() == "required_version")
            {
                found = true;
                line
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if !found {
        return Err(format!("{} pins no required_version", path.display()));
    }
    text.push('\n');
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(String::new())
}

/// The registry listing of the corpus at `repo`.
fn registry(repo: &str) -> Result<Vec<rustev_release::changelog::Spec>, String> {
    let text = command_line(
        &spec_spine()?,
        &["--repo", repo, "registry", "list", "--json"],
    )?;
    serde_json::from_str::<rustev_release::changelog::Registry>(&text)
        .map(|r| r.items)
        .map_err(|e| format!("unreadable registry listing at {repo}: {e}"))
}

fn changelog_cmd(set: &ReleaseSet, out: &str, previous: Option<&str>) -> ExitCode {
    match changelog(set, previous) {
        Ok(text) => {
            if let Err(e) = std::fs::write(out, &text) {
                eprintln!("{out}: {e}");
                return ExitCode::from(1);
            }
            let digest = rustev_release::archive::sha256_hex(text.as_bytes());
            println!("changelog {out}: sha256 {digest}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("031 3.10: {e}");
            ExitCode::from(1)
        }
    }
}

fn changelog(set: &ReleaseSet, previous: Option<&str>) -> Result<String, String> {
    use rustev_release::changelog::{Inputs, approvals, render};
    if !command_line("git", &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
        return Err("the changelog is generated at a clean commit; the tree is dirty".into());
    }
    // `command_line` returns trimmed output, so no newline reaches the text.
    let commit = command_line("git", &["rev-parse", "HEAD"])?;
    let after = registry(".")?;
    // The previous release's corpus, read from its tag's tree.
    let before = match previous {
        None => Vec::new(),
        Some(tag) => {
            // A fresh private directory (`mktemp -d`, mode 0700), never a
            // predictable or reused path.
            let dir = std::path::PathBuf::from(command_line(
                "mktemp",
                &[
                    "-d",
                    &format!("{}/rustev-changelog.XXXXXX", std::env::temp_dir().display()),
                ],
            )?);
            let dir_s = dir.display().to_string();
            let archive = dir.join("tree.tar").display().to_string();
            // Every step's result is taken before the directory is removed,
            // so a failing `git archive` or `tar` leaves nothing behind.
            let r = command_line("git", &["archive", "--output", &archive, tag])
                .and_then(|_| command_line("tar", &["-xf", &archive, "-C", &dir_s]))
                .and_then(|_| repin(&dir))
                .and_then(|_| registry(&dir_s));
            let _ = std::fs::remove_dir_all(&dir);
            r?
        }
    };
    let decisions = std::fs::read_to_string("docs/decisions/00-founding-decisions.md")
        .map_err(|e| format!("decisions: {e}"))?;
    let range = previous.map_or("HEAD".to_string(), |p| format!("{p}..HEAD"));
    let mut commits = std::collections::BTreeMap::new();
    for s in &after {
        let log = command_line(
            "git",
            &[
                "log",
                "--reverse",
                "--format=%h%x09%s",
                &range,
                "--",
                &format!("specs/{}/", s.id),
            ],
        )?;
        let list: Vec<(String, String)> = log
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .map(|(h, s)| (h.to_string(), s.to_string()))
            .collect();
        commits.insert(s.id.clone(), list);
    }
    let (msrv, edition, plan_ids) = compatibility(set, previous)?;
    let superseded = superseded(set, previous)?;
    let inputs = Inputs {
        version: set.version.clone(),
        previous: previous.map(str::to_string),
        commit,
        approvals: approvals(&decisions, &after),
        before,
        after,
        commits,
        msrv,
        edition,
        plan_ids,
        superseded,
    };
    Ok(render(&inputs))
}

/// Spec 031 3.6.2: the superseded versions the notes list, read from the
/// specs and published schemas of this commit and of every earlier release.
fn superseded(set: &ReleaseSet, previous: Option<&str>) -> Result<Vec<(String, String)>, String> {
    use rustev_release::superseded::{Release, check, family_version, schema_version};
    let version = family_version(&set.version)
        .ok_or_else(|| format!("the family version {} is not X.Y.Z", set.version))?;
    let date = |at: &[&str]| -> Result<String, String> {
        let secs = command_line("git", at)?;
        secs.parse()
            .map(rustev_release::audit::civil_date)
            .map_err(|_| format!("git {}: `{secs}` is not a time", at.join(" ")))
    };
    let tagged = |tag: &str| {
        let name = format!("refs/tags/{tag}");
        date(&["for-each-ref", "--format=%(creatordate:unix)", &name])
    };
    let mut earlier = Vec::new();
    for tag in command_line("git", &["tag", "--merged", "HEAD", "--list", "v*"])?.lines() {
        let found = family_version(&tag[1..]).filter(|v| !tag.contains('-') && *v < version);
        if let Some(version) = found {
            earlier.push(Release {
                version,
                date: tagged(tag)?,
                declared: declared_at(tag)?,
            });
        }
    }
    earlier.sort_by_key(|r| r.version);
    // The release date is the tag's when this commit carries it already, so
    // the tagged run judges the window it publishes; else the commit's.
    let own = format!("v{}", set.version);
    let here = command_line("git", &["tag", "--points-at", "HEAD"])?;
    let now = Release {
        version,
        date: if here.lines().any(|t| t == own) {
            tagged(&own)?
        } else {
            date(&["log", "-1", "--format=%ct"])?
        },
        declared: declared_at("HEAD")?,
    };
    let schemas = |rev: &str| -> Result<std::collections::BTreeSet<String>, String> {
        let dir = "crates/rustev-contract/schema/";
        let files = command_line("git", &["ls-tree", "--name-only", rev, "--", dir])?;
        Ok(files
            .lines()
            .filter_map(|f| schema_version(f.strip_prefix(dir)?))
            .collect())
    };
    let before = previous.map_or(Ok(Default::default()), schemas)?;
    check(&earlier, &now, &before, &schemas("HEAD")?)
        .map_err(|e| format!("3.6.2: {}", e.join("; ")))
}

/// The declarations the approved specs carry at `rev`.
fn declared_at(rev: &str) -> Result<Vec<rustev_release::superseded::Declaration>, String> {
    use rustev_release::superseded::{declarations, is_approved};
    // One process per release, not per spec: the empty pattern matches every
    // line, and `-z` ends each path with a NUL, so no text is mistaken for a
    // path. The other options hold off a user's `grep.*` configuration.
    let all = command_line(
        "git",
        &[
            "grep",
            "-z",
            "--text",
            "--no-color",
            "--no-line-number",
            "--no-column",
            "-e",
            "",
            rev,
            "--",
            "specs/*/spec.md",
        ],
    )?;
    let mut texts: std::collections::BTreeMap<&str, String> = Default::default();
    for line in all.lines() {
        let (path, text) = line
            .split_once('\0')
            .ok_or_else(|| format!("unreadable `git grep` line at {rev}: {line}"))?;
        let t = texts.entry(path).or_default();
        t.push_str(text);
        t.push('\n');
    }
    let mut out = Vec::new();
    for (path, text) in texts.iter().filter(|(_, t)| is_approved(t)) {
        out.extend(declarations(text).map_err(|e| format!("{path}: {e}"))?);
    }
    Ok(out)
}

// Spec 031 3.6.7 and 3.7: one reader for changelog and manifest facts.
fn compatibility(
    set: &ReleaseSet,
    previous: Option<&str>,
) -> Result<(String, String, Vec<rustev_release::changelog::PlanIdentity>), String> {
    use rustev_release::changelog::PlanIdentity;
    let meta = metadata()?;
    let first = meta
        .packages
        .iter()
        .find(|p| Some(&p.name) == set.upload_order.first())
        .ok_or("the first release member is not in the workspace")?;
    // One MSRV and edition for the family: the release policy refuses a
    // member that differs (021 3.3), and the changelog states it only when
    // every member agrees.
    for p in meta
        .packages
        .iter()
        .filter(|p| set.members().any(|m| m == p.name))
    {
        if p.rust_version != first.rust_version || p.edition != first.edition {
            return Err(format!(
                "`{}` declares rust-version {:?} and edition {}, not the family's {:?} and {}",
                p.name, p.rust_version, p.edition, first.rust_version, first.edition
            ));
        }
    }
    // Each reference plan's identity, as its `plan check` golden pins it.
    let mut plan_ids = Vec::new();
    let golden = "crates/rustev-cli/tests/golden";
    let mut names: Vec<String> = std::fs::read_dir(golden)
        .map_err(|e| format!("{golden}: {e}"))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".check.json") && !n.contains("refus"))
        .collect();
    names.sort();
    let plan_id = |text: &str| -> Option<String> {
        serde_json::from_str::<serde_json::Value>(text).ok()?["plan_id"]
            .as_str()
            .map(str::to_string)
    };
    for n in names {
        let path = format!("{golden}/{n}");
        let now = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
        // A `plan check` golden always carries a `plan_id`; one without it
        // is an error, here as at the previous release.
        let after = plan_id(&now).ok_or_else(|| format!("{path}: no plan_id"))?;
        // Absent at the previous release is `None`; present but unreadable
        // is an error, never a silent "unchanged".
        let before = match previous {
            None => None,
            Some(p) => {
                let at = format!("{p}:{path}");
                if command_line("git", &["cat-file", "-e", &at]).is_err() {
                    None
                } else {
                    let text = command_line("git", &["show", &at])?;
                    Some(plan_id(&text).ok_or_else(|| format!("{at}: no plan_id"))?)
                }
            }
        };
        plan_ids.push(PlanIdentity {
            plan: n.trim_end_matches(".check.json").to_string(),
            before,
            after,
        });
    }
    Ok((
        first.rust_version.clone().ok_or("missing MSRV")?,
        first.edition.clone(),
        plan_ids,
    ))
}

fn command_line(program: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(program);
    // No inherited `GIT_*` variable (such as `GIT_DIR`) may point the dirty
    // check or the recorded commit and tree at another repository.
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(&k);
        }
    }
    let out = cmd
        .args(args)
        .output()
        .map_err(|e| format!("could not run {program}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{program} {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn manifest(
    set: &ReleaseSet,
    evidence_dir: &str,
    artifacts_dir: Option<&str>,
    tag_object: Option<String>,
) -> ExitCode {
    use rustev_release::archive::sha256_hex;
    use rustev_release::manifest::{Inputs, Toolchain, build};
    let candidate = rustev_release::candidate::is_candidate_version(&set.version);
    let dir = Path::new(evidence_dir);
    let result = (|| -> Result<(), String> {
        if candidate && artifacts_dir.is_none() {
            return Err("058 3.7: a candidate requires the run's artifacts".into());
        }
        if !command_line("git", &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
            return Err(
                "021 3.8: the manifest names an exact clean commit; the tree is dirty".into(),
            );
        }
        let commit = command_line("git", &["rev-parse", "HEAD"])?;
        // Clean and at the same commit after reading it, so nothing changed
        // between the check above and the commit recorded.
        if !command_line("git", &["status", "--porcelain", "--untracked-files=no"])?.is_empty()
            || command_line("git", &["rev-parse", "HEAD"])? != commit
        {
            return Err("021 3.8: the tree changed while the manifest was being built".into());
        }
        let tree = command_line("git", &["rev-parse", &format!("{commit}^{{tree}}")])?;
        let epoch: u64 = command_line("git", &["log", "-1", "--format=%ct", &commit])?
            .parse()
            .map_err(|e| format!("commit time: {e}"))?;
        let rustc = command_line("rustc", &["-vV"])?;
        let host = rustc
            .lines()
            .find_map(|l| l.strip_prefix("host: "))
            .unwrap_or("unknown")
            .to_string();
        let mut evidence = std::collections::BTreeMap::new();
        if !candidate {
            // Spec 076 3.4.1: the record `tag` verified the signature
            // against, published beside the manifest.
            std::fs::write(
                dir.join("allowed_signers"),
                rustev_release::manifest::ALLOWED_SIGNERS,
            )
            .map_err(|e| format!("allowed_signers: {e}"))?;
        }
        for name in rustev_release::manifest::required_evidence(candidate, artifacts_dir.is_some())
        {
            let bytes = std::fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
            evidence.insert(name.to_string(), sha256_hex(&bytes));
        }
        // Spec 076 3.6: the crates were packaged with the toolchain the
        // manifest records.
        if !candidate {
            let text = std::fs::read_to_string(dir.join("toolchain.txt"))
                .map_err(|e| format!("toolchain.txt: {e}"))?;
            let problems = rustev_release::manifest::toolchain_problems(
                &text,
                rustc.lines().next().unwrap_or_default(),
                &command_line("cargo", &["--version"])?,
            );
            if !problems.is_empty() {
                return Err(problems.join("\n"));
            }
        }
        // Spec 031 3.9.1 and 3.10: every member's SBOM and the changelog are
        // release artifacts whose digests the manifest carries; a missing one
        // fails the candidate.
        let sboms = set
            .upload_order
            .iter()
            .map(|n| (format!("sbom-{n}.cdx.json"), "031 3.9.1"));
        for (name, clause) in sboms
            .chain([("changelog.md".to_string(), "031 3.10")])
            .filter(|_| !candidate)
        {
            let bytes =
                std::fs::read(dir.join(&name)).map_err(|e| format!("{clause}: {name}: {e}"))?;
            evidence.insert(name, sha256_hex(&bytes));
        }
        // Spec 076 3.2.4: every evidence file is published, so none may
        // hold a credential.
        let mut found = Vec::new();
        for name in evidence.keys() {
            let bytes = std::fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
            found.extend(rustev_release::manifest::evidence_credentials(name, &bytes));
        }
        if !found.is_empty() {
            return Err(found.join("\n"));
        }
        let mut m = build(
            set,
            &dir.join("a"),
            Inputs {
                commit,
                tree,
                toolchain: Toolchain {
                    rustc: rustc.lines().next().unwrap_or_default().to_string(),
                    cargo: command_line("cargo", &["--version"])?,
                    host,
                    audit: command_line("cargo", &["deny", "--version"])?,
                },
                source_date_epoch: epoch,
                evidence,
                limitations: LIMITATIONS.iter().map(|l| l.to_string()).collect(),
            },
        )?;
        // 053 3.4.3: the release's limitations still hold; the candidate adds its own.
        if candidate {
            m.limitations
                .push(rustev_release::candidate::LIMITATION.into());
        }
        // PREVIOUS names the previous release's tag (`make release-candidate
        // PREVIOUS=<tag>`); only the first release, 0.1.0, has none (3.7).
        let previous = std::env::var("PREVIOUS").ok().filter(|p| !p.is_empty());
        if !candidate && previous.is_none() && set.version != "0.1.0" {
            return Err(format!(
                "PREVIOUS (the previous release's tag) is required for {}; only 0.1.0 is a first release",
                set.version
            ));
        }
        let (msrv, edition, plans) = compatibility(set, previous.as_deref())?;
        m.msrv = msrv;
        m.edition = edition;
        m.plan_ids = plans
            .iter()
            .map(|p| (p.plan.clone(), p.after.clone()))
            .collect();
        m.plan_ids_changed = if previous.is_none() {
            rustev_release::manifest::PlanChanges::First("none".into())
        } else {
            rustev_release::manifest::PlanChanges::Changed(
                plans
                    .iter()
                    .filter(|p| p.before.as_ref() != Some(&p.after))
                    .map(|p| p.plan.clone())
                    .collect(),
            )
        };
        (m.artifacts, m.image) = rustev_release::family_artifacts::collect_family(
            set,
            dir,
            artifacts_dir.map(Path::new),
        )?;
        if artifacts_dir.is_none() {
            m.limitations
                .push(rustev_release::family_artifacts::MISSING.into());
        }
        m.tag_object = tag_object;
        rustev_release::family_artifacts::validate(&m)?;
        rustev_release::family_artifacts::stage(&m, dir, artifacts_dir.map(Path::new))?;
        rustev_release::manifest::write_files(&m, dir)?;
        println!("release-manifest.json sha256 {}", m.digest());
        Ok(())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// Every limitation the first release states (3.8); the release notes
/// repeat them.
const LIMITATIONS: &[&str] = &[
    "Supported targets are those the candidate matrix tested; others are unsupported.",
    "Synthetic reference datasets and reports support no quality or calibration claim.",
    "Pre-1.0: a minor version may change any public contract (3.2).",
];

fn verdict(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

// 031 3.9.1 to 3.9.3: artifact commands emit evidence and never publish.
fn artifact_cmd(set: &ReleaseSet, args: &[&str]) -> ExitCode {
    let result = (|| -> Result<bool, String> {
        let problems = match args {
            ["compare-artifacts", a, b] => {
                let report = rustev_release::artifacts::compare(Path::new(a), Path::new(b))?;
                println!("{}", serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?);
                report.problems
            }
            ["npm-audit", dir] => rustev_release::artifacts::npm_audit(set, Path::new(dir))?,
            ["sbom-check", dir, sboms] => rustev_release::artifacts::sbom_check(Path::new(dir), Path::new(sboms))?,
            ["main-sbom", tarball, epoch] => {
                let epoch = epoch.parse::<u64>().map_err(|e| e.to_string())?;
                let bom = rustev_release::artifacts::main_sbom(set, Path::new(tarball), epoch)?;
                println!("{}", serde_json::to_string_pretty(&bom).map_err(|e| e.to_string())?);
                vec![]
            }
            _ => return Err("usage: compare-artifacts <a> <b> | npm-audit <dir> | sbom-check <artifacts> <sboms> | main-sbom <tarball> <epoch>".into()),
        };
        for problem in &problems {
            eprintln!("{problem}");
        }
        Ok(problems.is_empty())
    })();
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("031 3.9: {e}");
            ExitCode::from(1)
        }
    }
}

/// The built-in `allowed_signers`, written where Git and `ssh-keygen` read it.
fn signers() -> Result<(rustev_release::repro::Scratch, std::path::PathBuf), String> {
    let scratch = rustev_release::repro::fresh_dir("rustev-release-signers")?;
    let path = scratch.join("allowed_signers");
    std::fs::write(&path, rustev_release::manifest::ALLOWED_SIGNERS).map_err(|e| e.to_string())?;
    Ok((scratch, path))
}

// Spec 058 3.1.1: every check of the `tag` job, as `$GITHUB_OUTPUT` lines.
fn tag_cmd(tag: &str, main_ref: &str, check_runs: &str) -> ExitCode {
    verdict((|| {
        let runs = std::fs::read(check_runs).map_err(|e| format!("{check_runs}: {e}"))?;
        let (_scratch, path) = signers()?;
        let facts = rustev_release::tagged::check_tag(Path::new("."), tag, main_ref, &path, &runs)?;
        print!("{}", facts.outputs());
        Ok(())
    })())
}

/// Spec 058 3.2.4: the object id of the annotated tag `tag`, which must be
/// the release set's (or a candidate of it) and point at HEAD.
fn run_tag_object(set: &ReleaseSet, tag: &str) -> Result<String, String> {
    if tag != set.tag {
        return Err(format!(
            "058 3.2.4: {tag} is not the release set's tag {}",
            set.tag
        ));
    }
    let tag_ref = format!("refs/tags/{tag}");
    if command_line("git", &["cat-file", "-t", &tag_ref])? != "tag" {
        return Err(format!("058 3.1.1: {tag} is not an annotated tag"));
    }
    if command_line("git", &["rev-parse", &format!("{tag_ref}^{{commit}}")])?
        != command_line("git", &["rev-parse", "HEAD"])?
    {
        return Err(format!("058 3.2.4: {tag} does not point at HEAD"));
    }
    command_line("git", &["rev-parse", &tag_ref])
}

fn release_manifest(dir: &Path) -> Result<rustev_release::manifest::ReleaseManifest, String> {
    let bytes = std::fs::read(dir.join("release-manifest.json"))
        .map_err(|e| format!("release-manifest.json: {e}"))?;
    rustev_release::manifest::ReleaseManifest::parse(&bytes)
}

// Spec 058 3.3.1, 3.3.2, 3.5: idempotent publication of one registry's items.
fn publish_cmd(dir: &str, record: &str, kind: &str) -> Result<(), String> {
    use rustev_release::tagged::{
        CRATE_POLLS, Cargo, NPM_POLLS, Npm, Publisher, Record, WAIT_SECONDS, items, publish_items,
    };
    let dir = Path::new(dir);
    let bytes = std::fs::read(dir.join("release-manifest.json")).map_err(|e| e.to_string())?;
    // 053 3.4.2: a candidate is refused before any registry contact.
    let m = rustev_release::candidate::publication_manifest(&bytes)?;
    let list = items(&m, kind, Some(dir))?;
    if kind == "npm" {
        // 031 3.1, layer 6: npm starts after every crate is public.
        let missing =
            rustev_release::hosted::observe_crates(&m, &mut rustev_release::cratesio::CratesIo);
        if !missing.is_empty() {
            return Err(format!(
                "058 3.3.2: crates not public: {}",
                missing.join("; ")
            ));
        }
    }
    let path = Path::new(record);
    let mut r = Record::load(path, &m)?;
    let (mut publisher, polls): (Box<dyn Publisher>, u32) = if kind == "crate" {
        (
            Box::new(Cargo {
                wait_seconds: WAIT_SECONDS,
            }),
            CRATE_POLLS,
        )
    } else {
        (
            Box::new(Npm {
                dir: dir.to_path_buf(),
                wait_seconds: WAIT_SECONDS,
            }),
            NPM_POLLS,
        )
    };
    let result = publish_items(&list, &m.version, polls, publisher.as_mut(), &mut r);
    // The record is written whatever happened, so a rerun's evidence and a
    // partial publication are both visible (3.5.4).
    r.write(path)?;
    result.map(|()| {
        println!(
            "{} {kind} item(s) public with the run's checksums",
            list.len()
        )
    })
}

// Spec 058 3.3.3: the run's GitHub release, created once.
fn github_release_cmd(dir: &str) -> Result<(), String> {
    use rustev_release::tagged::{notes, publish_release, verify_assets};
    let m = release_manifest(Path::new(dir))?;
    let assets = verify_assets(&m, Path::new(dir)).map_err(|p| p.join("\n"))?;
    let candidate = rustev_release::candidate::is_candidate_version(&m.version);
    let mut gh = rustev_release::prerelease::Gh {
        executable: "gh".into(),
    };
    let outcome = publish_release(&mut gh, &m.tag, &notes(&m, &assets)?, &assets, candidate)?;
    println!("{}: {outcome:?} with {} asset(s)", m.tag, assets.len());
    Ok(())
}

// Spec 058 3.4.1: a downloaded release against its manifest.
fn verify_assets_cmd(dir: &str) -> Result<(), String> {
    let m = release_manifest(Path::new(dir))?;
    let assets =
        rustev_release::tagged::verify_assets(&m, Path::new(dir)).map_err(|p| p.join("\n"))?;
    println!("{}: {} asset(s) equal the manifest", m.tag, assets.len());
    Ok(())
}

// Spec 058 3.4.1: every crate and npm package public with the manifest's checksum.
fn observe_registries(manifest: &str) -> Result<(), String> {
    let bytes = std::fs::read(manifest).map_err(|e| format!("{manifest}: {e}"))?;
    let m = rustev_release::candidate::publication_manifest(&bytes)?;
    let mut problems =
        rustev_release::hosted::observe_crates(&m, &mut rustev_release::cratesio::CratesIo);
    for item in rustev_release::tagged::items(&m, "npm", None)? {
        match rustev_release::hosted::npm_lookup(&item.name, &m.version) {
            rustev_release::lifecycle::Lookup::Visible { checksum }
                if checksum == item.expected => {}
            other => problems.push(format!("{}: {other:?}", item.name)),
        }
    }
    if problems.is_empty() {
        println!(
            "every crate and npm package of {} is public with its checksum",
            m.tag
        );
        Ok(())
    } else {
        Err(format!("058 3.4.1: {}", problems.join("\n")))
    }
}

// Spec 060 3.7.3: a qualified run's record and bundles kept on its release.
fn attach_qualification_cmd(tag: &str, dir: &str) -> Result<(), String> {
    let mut assets = rustev_release::prerelease::Assets::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{dir}: {e}"))? {
        let entry = entry.map_err(|e| format!("{dir}: {e}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let bytes = std::fs::read(entry.path()).map_err(|e| format!("{name}: {e}"))?;
        assets.insert(name, bytes);
    }
    let mut gh = rustev_release::prerelease::Gh {
        executable: "gh".into(),
    };
    for (name, outcome) in rustev_release::tagged::attach_qualification(&mut gh, tag, &assets)? {
        match outcome {
            rustev_release::tagged::Attached::PresentOther => println!(
                "::warning::{name} is already attached with other bytes; it is kept, never replaced"
            ),
            other => println!("{name}: {other:?}"),
        }
    }
    Ok(())
}

// Spec 060 3.4.2: the registry holds the manifest's image; a manifest that
// names none passes with nothing to check. `source` is a release directory
// or an `image.json` that `image-plan` wrote. `repository`, given only by
// hand (a scratch package), replaces the repository the registry is read
// from; the release workflow never passes it.
fn verify_image_cmd(source: &str, repository: Option<&str>) -> Result<(), String> {
    let path = Path::new(source);
    let mut image = if path.is_dir() {
        let m = release_manifest(path)?;
        let Some(image) = m.image else {
            println!("{}: the manifest names no image", m.tag);
            return Ok(());
        };
        image
    } else {
        let bytes = std::fs::read(path).map_err(|e| format!("{source}: {e}"))?;
        serde_json::from_slice::<rustev_release::image::ImageRelease>(&bytes)
            .map_err(|e| format!("{source}: {e}"))?
    };
    if let Some(r) = repository {
        image.repository = r.to_string();
    }
    let mut ghcr = rustev_release::image_registry::Ghcr::from_env();
    let problems = rustev_release::image_registry::verify(&mut ghcr, &image);
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    println!(
        "{}:{} names {} with the manifest's platform digests",
        image.repository, image.tag, image.index_digest
    );
    Ok(())
}

// Spec 060 3.3.2: the image entry and index bytes the manifest job would
// derive from two verified OCI archives, written to `<out>/image.json` and
// `<out>/index.json`, for a check by hand. Reads only the archives.
fn image_plan_cmd(amd64: &str, arm64: &str, tag: &str, out: &str) -> Result<(), String> {
    let a = std::fs::read(amd64).map_err(|e| format!("{amd64}: {e}"))?;
    let b = std::fs::read(arm64).map_err(|e| format!("{arm64}: {e}"))?;
    let image = rustev_release::image::release(tag, &[("linux/amd64", &a), ("linux/arm64", &b)])?;
    let out = Path::new(out);
    std::fs::write(
        out.join("image.json"),
        serde_json::to_vec_pretty(&image).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        out.join("index.json"),
        rustev_release::image::index_bytes(&image.platforms),
    )
    .map_err(|e| e.to_string())?;
    println!("{}", image.index_digest);
    Ok(())
}

// Spec 060 3.3.2 and 3.3.3: the index bytes to push, and whether the tag is
// absent (print `absent`), already the run's index (print `present`), or
// another index (fail; nothing is moved).
fn image_tag_cmd(dir: &str, index_out: &str) -> Result<(), String> {
    use rustev_release::image_registry::{Ghcr, TagState, tag_state};
    let m = release_manifest(Path::new(dir))?;
    let image = m
        .image
        .as_ref()
        .ok_or("060 3.3.2: the manifest names no image; nothing is pushed")?;
    std::fs::write(
        index_out,
        rustev_release::image::index_bytes(&image.platforms),
    )
    .map_err(|e| format!("{index_out}: {e}"))?;
    match tag_state(&mut Ghcr::from_env(), image)? {
        TagState::Absent => println!("absent"),
        TagState::Same => println!("present"),
        TagState::Other(d) => {
            return Err(format!(
                "060 3.3.3: {}:{} names {d}, not the run's index {}; nothing is moved",
                image.repository, image.tag, image.index_digest
            ));
        }
    }
    Ok(())
}

// Spec 058 3.4.2: qualification from the run's release, no instruction or journal.
fn qualify_cmd(dir: &str, evidence: &str) -> Result<(), String> {
    let m = release_manifest(Path::new(dir))?;
    let object = command_line("git", &["rev-parse", &format!("refs/tags/{}", m.tag)])?;
    let q = rustev_release::tagged::qualify(Path::new(dir), Path::new(evidence), &object)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&q).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut set = match ReleaseSet::parse(SET.as_bytes()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if args.first().is_some_and(|a| a == "--candidate") {
        let result = (|| {
            let tag = args.get(1).ok_or("053 3.2.4: missing candidate tag")?;
            if !matches!(
                args.get(2).map(String::as_str),
                Some(
                    "manifest"
                        | "run-manifest"
                        | "npm-audit"
                        | "main-sbom"
                        | "sbom-check"
                        | "compare-artifacts"
                )
            ) {
                return Err(
                    "053 3.2.3: --candidate applies only to artifact commands and manifest".into(),
                );
            }
            rustev_release::candidate::release_set(&set, tag)
        })();
        match result {
            Ok(candidate) => set = candidate,
            Err(e) => return verdict(Err(e)),
        }
        args.drain(..2);
    }
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["candidate-version", tag] => verdict(
            rustev_release::candidate::parse(tag, &set.version).map(|c| println!("{}", c.version)),
        ),
        [
            "compare-artifacts" | "npm-audit" | "sbom-check" | "main-sbom",
            ..,
        ] => artifact_cmd(&set, &args.iter().map(String::as_str).collect::<Vec<_>>()),
        ["manifests"] => manifests(&set),
        ["archives", dir] => archives(&set, dir),
        ["compare", a, b] => compare(&set, a, b),
        ["field", name] => field(&set, name),
        ["deps"] => deps(&set),
        ["manifest", dir] => manifest(&set, dir, None, None),
        ["manifest", dir, artifacts] => manifest(&set, dir, Some(artifacts), None),
        ["run-manifest", dir, artifacts, tag] => match run_tag_object(&set, tag) {
            Ok(object) => manifest(&set, dir, Some(artifacts), Some(object)),
            Err(e) => verdict(Err(e)),
        },
        ["tag", tag, main_ref, check_runs] => tag_cmd(tag, main_ref, check_runs),
        ["publish-crates", dir, record] => verdict(publish_cmd(dir, record, "crate")),
        ["publish-npm", dir, record] => verdict(publish_cmd(dir, record, "npm")),
        ["github-release", dir] => verdict(github_release_cmd(dir)),
        ["verify-assets", dir] => verdict(verify_assets_cmd(dir)),
        ["verify-image", source] => verdict(verify_image_cmd(source, None)),
        ["verify-image", source, repository] => verdict(verify_image_cmd(source, Some(repository))),
        ["image-plan", amd64, arm64, tag, out] => verdict(image_plan_cmd(amd64, arm64, tag, out)),
        ["image-tag", dir, index_out] => verdict(image_tag_cmd(dir, index_out)),
        ["observe-registries", manifest] => verdict(observe_registries(manifest)),
        ["qualify", dir, evidence] => verdict(qualify_cmd(dir, evidence)),
        ["attach-qualification", tag, dir] => verdict(attach_qualification_cmd(tag, dir)),
        ["exceptions", today] => exceptions(today),
        ["image-scan", today, ref reports @ ..] => verdict(image_scan(today, reports)),
        ["changelog", out] => changelog_cmd(&set, out, None),
        ["changelog", out, previous] => changelog_cmd(&set, out, Some(previous)),
        ["unpacked", dir, work] => unpacked(&set, dir, work, None),
        ["unpacked", dir, work, toolchain] => unpacked(&set, dir, work, Some(toolchain)),
        _ => {
            eprintln!(
                "usage: rustev-release [--candidate <tag>] manifest|npm-audit|main-sbom|sbom-check|compare-artifacts ... | candidate-version <tag> | manifests | archives <dir> | compare <dir-a> <dir-b> | field <name> | unpacked <dir> <work> [<toolchain>] | deps | exceptions <YYYY-MM-DD> | image-scan <YYYY-MM-DD> <platform>=<grype.json>... | changelog <out.md> [<previous tag>] | manifest <evidence-dir> [<artifacts-dir>] (PREVIOUS=<tag> after the first release) | tag <tag> <main-ref> <check-runs.json> | run-manifest <evidence-dir> <artifacts-dir> <tag> | publish-crates <release-dir> <publication.json> | publish-npm <release-dir> <publication.json> | github-release <release-dir> | verify-assets <release-dir> | verify-image <release-dir|image.json> [<repository>] | image-plan <amd64.oci.tar> <arm64.oci.tar> <tag> <out-dir> | image-tag <release-dir> <index-out> | observe-registries <manifest> | qualify <release-dir> <evidence-dir> | attach-qualification <tag> <assets-dir>"
            );
            ExitCode::from(2)
        }
    }
}
