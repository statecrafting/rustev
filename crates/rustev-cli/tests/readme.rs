//! Spec 006: the README's quick start does what it says. The test takes the
//! commands and the sample outputs from `README.md` itself, runs the commands
//! on the files the README downloads, and compares. SYNTHETIC inputs only.

mod common;

use std::path::PathBuf;

use common::*;
use serde_json::Value as Json;

fn root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn readme() -> String {
    std::fs::read_to_string(root().join("README.md")).unwrap()
}

/// The text of the section `heading`, up to the next `## ` heading.
fn section(text: &str, heading: &str) -> String {
    text.lines()
        .skip_while(|l| *l != heading)
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// The fenced blocks of `lang`, in order.
fn blocks(text: &str, lang: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut open = false;
    for l in text.lines() {
        if open && l == "```" {
            open = false;
        } else if open {
            let b = out.last_mut().unwrap();
            b.push_str(l);
            b.push('\n');
        } else if l == format!("```{lang}") {
            open = true;
            out.push(String::new());
        }
    }
    assert!(!open, "an unclosed block");
    out
}

/// The commands of a shell block: comments dropped, continued lines joined.
fn commands(block: &str) -> Vec<Vec<String>> {
    block
        .replace("\\\n", " ")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split_whitespace().map(String::from).collect())
        .collect()
}

/// A sample, whose shortened numbers (`0.588…`) are not JSON until quoted.
fn sample(block: &str) -> Json {
    let mut out = String::new();
    let mut quoted = false;
    let mut number = String::new();
    for c in block.chars() {
        if !quoted && (c.is_ascii_digit() || c == '.') {
            number.push(c);
            continue;
        }
        if !number.is_empty() {
            if c == '…' {
                out.push_str(&format!("\"{number}…\""));
                number.clear();
                continue;
            }
            out.push_str(&number);
            number.clear();
        }
        quoted ^= c == '"';
        out.push(c);
    }
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"))
}

/// Whether `actual` is what the sample shows. In a sample, `…` ends a
/// shortened value, and stands for the members or items left out.
fn check(at: &str, shown: &Json, actual: &Json) {
    match (shown, actual) {
        (Json::Object(s), Json::Object(a)) => {
            for (k, v) in s.iter().filter(|(k, _)| *k != "…") {
                let got = a
                    .get(k)
                    .unwrap_or_else(|| panic!("{at}: no `{k}` in {actual}"));
                check(&format!("{at}.{k}"), v, got);
            }
        }
        (Json::Array(s), Json::Array(a)) if s.last() == Some(&Json::from("…")) => {
            for v in &s[..s.len() - 1] {
                assert!(a.contains(v), "{at}: {v} is not in {actual}");
            }
        }
        (Json::Array(s), Json::Array(a)) => {
            assert_eq!(s.len(), a.len(), "{at}: {actual}");
            for (i, (s, a)) in s.iter().zip(a).enumerate() {
                check(&format!("{at}[{i}]"), s, a);
            }
        }
        (Json::String(s), _) if s.ends_with('…') => {
            let got = match actual {
                Json::String(a) => a.clone(),
                other => other.to_string(),
            };
            let prefix = s.trim_end_matches('…');
            assert!(
                got.starts_with(prefix),
                "{at}: README.md shows {s}, got {got}"
            );
        }
        _ => assert_eq!(shown, actual, "{at}"),
    }
}

#[test]
fn the_quick_start_runs_and_prints_what_the_readme_shows() {
    let text = section(&readme(), "## Quick start");
    let s = Scratch::new("readme-quick-start");
    let mut ran = vec![];
    let mut downloads = 0;
    for argv in blocks(&text, "sh").iter().flat_map(|b| commands(b)) {
        match argv[0].as_str() {
            "curl" => {
                let url = argv.last().unwrap().trim_matches('"');
                let rel = url
                    .strip_prefix("$REF/")
                    .expect("a file of the release tag");
                let bytes = std::fs::read(root().join(rel))
                    .unwrap_or_else(|e| panic!("the README downloads {rel}: {e}"));
                s.write(rel.rsplit('/').next().unwrap(), &bytes);
                downloads += 1;
            }
            "rustev" => {
                let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
                let r = s.rustev(&args);
                assert_eq!(r.code, 0, "{argv:?}: {} {}", r.stdout_str(), r.stderr);
                ran.push(r.json());
            }
            // `V=` and `REF=` name the installed version's files.
            other => assert!(
                other.starts_with("V=") || other.starts_with("REF="),
                "a command this test does not run: {argv:?}"
            ),
        }
    }
    assert_eq!(downloads, 3);
    let shown = blocks(&text, "json");
    assert_eq!(ran.len(), 3, "compile, run, run again later");
    assert_eq!(shown.len(), ran.len(), "one sample for each command");
    for (i, (shown, actual)) in shown.iter().zip(&ran).enumerate() {
        check(&format!("sample {}", i + 1), &sample(shown), actual);
    }
}

#[test]
fn every_relative_link_of_the_readme_names_a_file() {
    let text = readme();
    let links: Vec<&str> = text
        .split("](")
        .skip(1)
        .filter_map(|t| t.split_once(')').map(|(l, _)| l))
        .filter(|l| !l.starts_with("http") && !l.starts_with('#'))
        .collect();
    assert!(links.len() >= 5, "{links:?}");
    for l in links {
        let path = l.split('#').next().unwrap();
        assert!(root().join(path).exists(), "README.md links to {l}");
    }
}

#[test]
fn the_readme_lists_the_facades_features() {
    let toml = std::fs::read_to_string(root().join("integrations/rustev/Cargo.toml")).unwrap();
    // Each feature turns on its own crate and nothing else.
    let mut declared: Vec<String> = toml
        .lines()
        .skip_while(|l| *l != "[features]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .filter_map(|l| l.split_once(" = "))
        .filter(|(name, _)| *name != "default")
        .map(|(name, on)| {
            assert!(
                on.starts_with("[\"dep:") && on.matches('"').count() == 2,
                "the README says no feature implies another: {name} = {on}"
            );
            name.to_string()
        })
        .collect();
    let text = section(&readme(), "## Install");
    let mut listed: Vec<String> = text
        .lines()
        .filter_map(|l| {
            l.strip_prefix("| `")?
                .split_once('`')
                .map(|(n, _)| n.to_string())
        })
        .collect();
    declared.sort();
    listed.sort();
    assert!(!declared.is_empty());
    assert_eq!(listed, declared);
}
