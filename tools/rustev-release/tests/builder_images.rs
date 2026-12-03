//! Spec 075 3.1 and 3.2.1: the Linux builder images follow the toolchain
//! pin. Every `rust:` image reference in `bindings.yml`, `artifacts.sh` and
//! the service image's Dockerfile is `rust:<pin>-bookworm` or
//! `rust:<pin>-alpine3.22` with an index digest, where `<pin>` is the
//! `channel` of `rust-toolchain.toml`; the files agree on one reference per
//! distribution; and each container build runs `builder-check.sh` (3.2.2)
//! before it compiles. Read as text, offline: that a digest is the one the
//! registry serves is established when it is written and by the pull.

use std::collections::BTreeSet;

const TOOLCHAIN: &str = include_str!("../../../rust-toolchain.toml");
const BINDINGS: &str = include_str!("../../../.github/workflows/bindings.yml");
const ARTIFACTS: &str = include_str!("../artifacts.sh");
const DOCKERFILE: &str = include_str!("../../../integrations/rustev-serve/image/Dockerfile");

const BINDINGS_NAME: &str = ".github/workflows/bindings.yml";
const ARTIFACTS_NAME: &str = "tools/rustev-release/artifacts.sh";
const DOCKERFILE_NAME: &str = "integrations/rustev-serve/image/Dockerfile";
const CHECK: &str = "sh tools/rustev-release/builder-check.sh";

/// 3.1.1: the pin, a full release `X.Y.Z`.
fn pin(toolchain: &str) -> Result<String, String> {
    let channels: Vec<&str> = toolchain
        .lines()
        .filter_map(|line| line.strip_prefix("channel = \"")?.strip_suffix('"'))
        .collect();
    let [channel] = channels[..] else {
        return Err(format!(
            "rust-toolchain.toml names {} channels",
            channels.len()
        ));
    };
    let parts: Vec<&str> = channel.split('.').collect();
    let numeric = |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    if parts.len() != 3 || !parts.iter().all(numeric) {
        return Err(format!(
            "the pin `{channel}` is not a full release X.Y.Z (spec 075 3.1.1)"
        ));
    }
    Ok(channel.to_owned())
}

/// Every `rust:` image reference outside comments: the text from `rust:`
/// up to the quote, space or line end that closes it.
fn references(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        let mut rest = line;
        while let Some(at) = rest.find("rust:") {
            let boundary = rest[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '/'));
            let tail = &rest[at..];
            let end = tail
                .find(|c: char| c == '"' || c == '\'' || c.is_whitespace())
                .unwrap_or(tail.len());
            if boundary {
                out.push(&tail[..end]);
            }
            rest = &tail[end..];
        }
    }
    out
}

/// 3.1.2: one of the two forms at the pin, with a 64-digit lowercase
/// digest. Returns the distribution.
fn distribution<'a>(file: &str, reference: &'a str, pin: &str) -> Result<&'a str, String> {
    let fail = |why: &str| {
        Err(format!(
            "{file}: `{reference}` {why}; the pin is {pin} (spec 075 3.1)"
        ))
    };
    let Some((tag, digest)) = reference.split_once("@sha256:") else {
        return fail("is not pinned by digest");
    };
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return fail("has no 64-digit lowercase sha256 digest");
    }
    let Some(distribution) = tag
        .strip_prefix("rust:")
        .and_then(|t| t.strip_prefix(pin))
        .and_then(|t| t.strip_prefix('-'))
    else {
        return fail("does not name the pinned release");
    };
    if distribution != "bookworm" && distribution != "alpine3.22" {
        return fail("names a distribution other than bookworm or alpine3.22");
    }
    Ok(distribution)
}

/// 3.2.2: every container build runs the check before it compiles. A
/// container build is a `docker run` whose script follows on the next
/// lines, or the Dockerfile's builder stage; in each, the check comes
/// before the first `cargo`.
fn check_precedes_cargo(file: &str, text: &str) -> Result<(), String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut builds = 0;
    for (i, line) in lines.iter().enumerate() {
        let starts = line.contains("docker run") && line.contains("sh -euc '")
            || line.starts_with("FROM rust:");
        if !starts {
            continue;
        }
        builds += 1;
        let script = lines[i + 1..]
            .iter()
            .take_while(|l| l.trim() != "'" && !l.starts_with("FROM "));
        let mut checked = false;
        for l in script {
            let l = l.trim();
            if l.starts_with('#') {
                continue;
            }
            if l.contains(CHECK) {
                checked = true;
            }
            if l.contains("cargo ") && !checked {
                return Err(format!(
                    "{file}: the container build at line {} compiles before `{CHECK}` (spec 075 3.2.2)",
                    i + 1
                ));
            }
        }
        if !checked {
            return Err(format!(
                "{file}: the container build at line {} never runs `{CHECK}` (spec 075 3.2.2)",
                i + 1
            ));
        }
    }
    if builds == 0 {
        return Err(format!("{file}: no container build found"));
    }
    Ok(())
}

/// The whole rule over the pin and the three files.
fn judge(toolchain: &str, bindings: &str, artifacts: &str, dockerfile: &str) -> Result<(), String> {
    let pin = pin(toolchain)?;
    let mut glibc = BTreeSet::new();
    let mut musl = BTreeSet::new();
    for (file, text, wants) in [
        (BINDINGS_NAME, bindings, &["bookworm", "alpine3.22"][..]),
        (ARTIFACTS_NAME, artifacts, &["bookworm", "alpine3.22"][..]),
        (DOCKERFILE_NAME, dockerfile, &["bookworm"][..]),
    ] {
        let mut seen = BTreeSet::new();
        for reference in references(text) {
            let d = distribution(file, reference, &pin)?;
            if !wants.contains(&d) {
                return Err(format!(
                    "{file}: `{reference}` is not an image this file builds with"
                ));
            }
            seen.insert(d);
            if d == "bookworm" {
                &mut glibc
            } else {
                &mut musl
            }
            .insert(reference);
        }
        // 3.2.1: a file that stops naming its image cannot pass by being empty.
        for d in wants {
            if !seen.contains(d) {
                return Err(format!("{file}: names no rust:{pin}-{d} builder image"));
            }
        }
        check_precedes_cargo(file, text)?;
    }
    // 3.1.3: one glibc reference and one musl reference, byte for byte.
    for (name, set) in [("glibc", &glibc), ("musl", &musl)] {
        if set.len() != 1 {
            return Err(format!(
                "the files name {} different {name} builder images: {set:?} (spec 075 3.1.3)",
                set.len()
            ));
        }
    }
    Ok(())
}

fn judged(toolchain: &str, bindings: &str, artifacts: &str, dockerfile: &str) -> String {
    judge(toolchain, bindings, artifacts, dockerfile)
        .expect_err("the altered inputs must be refused")
}

/// The committed glibc and musl references.
fn committed() -> (String, String) {
    let all = references(ARTIFACTS);
    let find = |d: &str| {
        all.iter()
            .find(|r| r.contains(d))
            .unwrap_or_else(|| panic!("artifacts.sh names no {d} image"))
            .to_string()
    };
    (find("-bookworm@"), find("-alpine3.22@"))
}

#[test]
fn the_committed_files_follow_the_pin() {
    judge(TOOLCHAIN, BINDINGS, ARTIFACTS, DOCKERFILE).unwrap();
    // Four matrix legs, two images in artifacts.sh, one builder stage.
    assert_eq!(references(BINDINGS).len(), 4);
    assert_eq!(references(ARTIFACTS).len(), 2);
    assert_eq!(references(DOCKERFILE).len(), 1);
}

#[test]
fn a_moved_pin_refuses_every_file_that_stayed() {
    let pin = pin(TOOLCHAIN).unwrap();
    let moved = TOOLCHAIN.replace(&format!("\"{pin}\""), "\"9.9.9\"");
    assert_ne!(moved, TOOLCHAIN);
    let error = judged(&moved, BINDINGS, ARTIFACTS, DOCKERFILE);
    assert!(
        error.contains(BINDINGS_NAME) && error.contains("9.9.9"),
        "{error}"
    );
    // Each file alone left behind is named.
    let at = |text: &str| text.replace(&format!("rust:{pin}-"), "rust:9.9.9-");
    for (stale, error) in [
        (
            ARTIFACTS_NAME,
            judged(&moved, &at(BINDINGS), ARTIFACTS, &at(DOCKERFILE)),
        ),
        (
            DOCKERFILE_NAME,
            judged(&moved, &at(BINDINGS), &at(ARTIFACTS), DOCKERFILE),
        ),
    ] {
        assert!(error.contains(stale), "{error}");
    }
    judge(&moved, &at(BINDINGS), &at(ARTIFACTS), &at(DOCKERFILE)).unwrap();
}

#[test]
fn a_moving_channel_or_a_short_version_is_no_pin() {
    let pin = pin(TOOLCHAIN).unwrap();
    for channel in ["stable", "1.100", "1.100.x", "nightly-2026-12-01", ""] {
        let toolchain = TOOLCHAIN.replace(&format!("\"{pin}\""), &format!("\"{channel}\""));
        let error = judged(&toolchain, BINDINGS, ARTIFACTS, DOCKERFILE);
        assert!(error.contains("3.1.1"), "{channel}: {error}");
    }
    let none = TOOLCHAIN.replace("channel = ", "profile2 = ");
    assert!(judged(&none, BINDINGS, ARTIFACTS, DOCKERFILE).contains("0 channels"));
}

#[test]
fn a_reference_without_its_digest_or_by_a_moving_tag_is_refused() {
    let (glibc, musl) = committed();
    let pin = pin(TOOLCHAIN).unwrap();
    let tag = glibc.split('@').next().unwrap();
    let digest = glibc.split("@sha256:").nth(1).unwrap();
    for (altered, why) in [
        (tag.to_owned(), "not pinned by digest"),
        (format!("{tag}@sha256:{}", &digest[..63]), "64-digit"),
        (
            format!("{tag}@sha256:{}", digest.to_uppercase()),
            "64-digit",
        ),
        (format!("rust:1-bookworm@sha256:{digest}"), "pinned release"),
        (format!("rust:{pin}@sha256:{digest}"), "pinned release"),
        (format!("rust:{pin}-trixie@sha256:{digest}"), "distribution"),
        (
            format!("rust:{pin}-alpine3.23@sha256:{digest}"),
            "distribution",
        ),
    ] {
        let error = judged(
            TOOLCHAIN,
            BINDINGS,
            &ARTIFACTS.replace(&glibc, &altered),
            DOCKERFILE,
        );
        assert!(
            error.contains(ARTIFACTS_NAME) && error.contains(why),
            "{altered}: {error}"
        );
    }
    // The Dockerfile builds with glibc only.
    let error = judged(
        TOOLCHAIN,
        BINDINGS,
        ARTIFACTS,
        &DOCKERFILE.replace(&glibc, &musl),
    );
    assert!(error.contains(DOCKERFILE_NAME), "{error}");
}

#[test]
fn the_files_must_agree_byte_for_byte() {
    let (glibc, musl) = committed();
    let other = |reference: &str| {
        let (tag, digest) = reference.split_once("@sha256:").unwrap();
        let flipped = if digest.starts_with('0') { "1" } else { "0" };
        format!("{tag}@sha256:{flipped}{}", &digest[1..])
    };
    let error = judged(
        TOOLCHAIN,
        BINDINGS,
        ARTIFACTS,
        &DOCKERFILE.replace(&glibc, &other(&glibc)),
    );
    assert!(
        error.contains("glibc") && error.contains("3.1.3"),
        "{error}"
    );
    let error = judged(
        TOOLCHAIN,
        &BINDINGS.replace(&musl, &other(&musl)),
        ARTIFACTS,
        DOCKERFILE,
    );
    assert!(error.contains("musl") && error.contains("3.1.3"), "{error}");
    // One leg of the matrix alone is enough.
    let error = judged(
        TOOLCHAIN,
        &BINDINGS.replacen(&glibc, &other(&glibc), 1),
        ARTIFACTS,
        DOCKERFILE,
    );
    assert!(error.contains("glibc"), "{error}");
}

#[test]
fn a_file_that_names_no_image_is_refused() {
    let (glibc, musl) = committed();
    let error = judged(
        TOOLCHAIN,
        BINDINGS,
        ARTIFACTS,
        &DOCKERFILE.replace(&glibc, "scratch"),
    );
    assert!(
        error.contains(DOCKERFILE_NAME) && error.contains("names no"),
        "{error}"
    );
    let error = judged(
        TOOLCHAIN,
        &BINDINGS.replace(&musl, "alpine:3.22"),
        ARTIFACTS,
        DOCKERFILE,
    );
    assert!(
        error.contains(BINDINGS_NAME) && error.contains("alpine3.22"),
        "{error}"
    );
    let error = judged(
        TOOLCHAIN,
        BINDINGS,
        &ARTIFACTS.replace(&glibc, "debian:bookworm"),
        DOCKERFILE,
    );
    assert!(
        error.contains(ARTIFACTS_NAME) && error.contains("bookworm"),
        "{error}"
    );
}

#[test]
fn every_container_build_checks_the_image_before_compiling() {
    for (file, text) in [
        (BINDINGS_NAME, BINDINGS),
        (ARTIFACTS_NAME, ARTIFACTS),
        (DOCKERFILE_NAME, DOCKERFILE),
    ] {
        let builds = text.matches(CHECK).count();
        assert!(builds >= 1, "{file}");
        // Without any one of its checks the file is refused.
        for n in 0..builds {
            let mut seen = 0;
            let altered: String = text
                .split_inclusive('\n')
                .filter(|line| {
                    if !line.contains(CHECK) || line.trim_start().starts_with('#') {
                        return true;
                    }
                    seen += 1;
                    seen - 1 != n
                })
                .collect();
            let error =
                check_precedes_cargo(file, &altered).expect_err("a build without its check");
            assert!(error.contains("3.2.2"), "{file} #{n}: {error}");
        }
    }
    // Four builds in the bindings job, one in artifacts.sh, one stage.
    assert_eq!(BINDINGS.matches(CHECK).count(), 4);
    assert_eq!(ARTIFACTS.matches(CHECK).count(), 1);
    assert_eq!(DOCKERFILE.matches(CHECK).count(), 1);
}

#[test]
fn the_check_script_compares_the_images_release_with_the_pin() {
    let script = include_str!("../builder-check.sh");
    assert!(script.contains("rust-toolchain.toml"));
    assert!(script.contains(r#"[ "${RUST_VERSION:-}" != "$pin" ]"#));
    assert!(script.contains("exit 1"));
}
