//! Spec 031 3.6.2 and section 5: which lines declare a superseded version,
//! and which releases break its support window.
use std::collections::BTreeSet;

use rustev_release::superseded::{
    Declaration, Release, check, declarations, family_version, is_approved, schema_version,
};

const LINE: &str = "Superseded: `rustev.a/1` by `rustev.a/2`, readable until 2028-06-30.";

fn declared(version: &str, end: &str) -> Declaration {
    let (name, _) = version.split_once('/').unwrap();
    Declaration {
        version: version.into(),
        successor: format!("{name}/9"),
        end: end.into(),
    }
}

fn release(version: &str, date: &str, declared: &[Declaration]) -> Release {
    Release {
        version: family_version(version).unwrap(),
        date: date.into(),
        declared: declared.to_vec(),
    }
}

fn names(v: &[&str]) -> BTreeSet<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// `check` with no schema dropped.
fn window(earlier: &[Release], now: &Release) -> Result<Vec<(String, String)>, Vec<String>> {
    check(earlier, now, &names(&[]), &names(&[]))
}

/// The one error of a refused release.
fn refused(r: Result<Vec<(String, String)>, Vec<String>>) -> String {
    let e = r.unwrap_err();
    assert_eq!(e.len(), 1, "{e:?}");
    e[0].clone()
}

#[test]
fn a_declaration_is_one_exact_line_of_requirement_text() {
    let found = declarations(&format!("## 3. Rules\n\ntext\n\n   {LINE}\n")).unwrap();
    assert_eq!(
        found,
        [Declaration {
            version: "rustev.a/1".into(),
            successor: "rustev.a/2".into(),
            end: "2028-06-30".into(),
        }]
    );
    assert_eq!(
        declarations("A superseded version stays readable.\n"),
        Ok(vec![])
    );
}

#[test]
fn an_example_in_a_fenced_block_declares_nothing() {
    for (open, close) in [("```text", "```"), ("~~~", "~~~"), ("   ````", "   `````")] {
        let text = format!("{open}\n{LINE}\n{close}\n");
        assert_eq!(declarations(&text), Ok(vec![]), "{text}");
        // The block ends where it is closed, not at the end of the text.
        assert_eq!(
            declarations(&format!("{text}{LINE}\n")).unwrap().len(),
            1,
            "{text}"
        );
    }
    // A shorter or another fence inside a block does not close it.
    for inner in ["```", "~~~~", "```` text"] {
        let text = format!("````\n{inner}\n{LINE}\n````\n");
        assert_eq!(declarations(&text), Ok(vec![]), "{text}");
    }
}

#[test]
fn the_implementation_record_declares_nothing() {
    for title in ["## Implementation record", "### 3.2 Implementation record"] {
        let level = title.split(' ').next().unwrap();
        let text = format!("{title}\n\n{level}# Part\n\n{LINE}\n");
        assert_eq!(declarations(&text), Ok(vec![]), "{text}");
        let after = format!("{text}\n{level} Next\n\n{LINE}\n");
        assert_eq!(declarations(&after).unwrap().len(), 1, "{after}");
    }
    let other = format!("## 3.10 Changelog from implementation records\n\n{LINE}\n");
    assert_eq!(declarations(&other).unwrap().len(), 1);
}

#[test]
fn a_line_that_only_resembles_a_declaration_is_refused() {
    for bad in [
        "Superseded: `rustev.a/1` by `rustev.a/2`, readable until 2028-06-30",
        "Superseded: `rustev.a/1` by `rustev.a/2`, readable until 2028-13-30.",
        "Superseded: `rustev.a/1` by `rustev.a/2`, readable until June 2028.",
        "Superseded: `rustev.a/1` by `rustev.a/1`, readable until 2028-06-30.",
        "Superseded: `rustev.a/1`, readable until 2028-06-30.",
        "Superseded: `rustev.a` by `rustev.a/2`, readable until 2028-06-30.",
        "Superseded: `rustev.a/01` by `rustev.a/2`, readable until 2028-06-30.",
        "Superseded: `other.a/1` by `rustev.a/2`, readable until 2028-06-30.",
        "superseded: `rustev.a/1` by `rustev.a/2`, readable until 2028-06-30.",
        "- Superseded: `rustev.a/1` by `rustev.a/2`, readable until 2028-06-30.",
        "**Superseded:** `rustev.a/1` by `rustev.a/2`, readable until 2028-06-30.",
        "> Superseded : `rustev.a/1` by `rustev.a/2`, readable until 2028-06-30.",
    ] {
        let e = declarations(&format!("one\n{bad}\n")).unwrap_err();
        assert!(e.starts_with("line 2: ") && e.contains(bad), "{bad}: {e}");
    }
}

#[test]
fn only_an_approved_spec_declares() {
    assert!(is_approved("---\nid: \"x\"\nstatus: approved\n---\n"));
    assert!(is_approved("---\nstatus: \"approved\"\n---\n"));
    assert!(!is_approved("---\nstatus: draft\n---\nstatus: approved\n"));
    assert!(!is_approved("status: approved\n"));
}

/// Every declaration of this repository's specs has the exact form, and the
/// example that spec 031 gives of it declares nothing.
#[test]
fn the_specs_of_this_repository_are_readable() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../specs");
    let mut seen = 0;
    for dir in std::fs::read_dir(root).unwrap() {
        let dir = dir.unwrap();
        let path = dir.path().join("spec.md");
        let text = std::fs::read_to_string(&path).unwrap();
        let found = declarations(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if dir.file_name().to_string_lossy().starts_with("031-") {
            assert!(text.contains("   Superseded: `rustev.example/1` by"));
            assert!(
                !found
                    .iter()
                    .any(|d| d.version.starts_with("rustev.example/"))
            );
        }
        seen += 1;
    }
    assert!(seen > 80, "{seen}");
}

#[test]
fn a_schema_file_names_its_document_version() {
    for (file, version) in [
        ("rustev.plan-3.schema.json", Some("rustev.plan/3")),
        (
            "rustev.plan-bundle-signature-1.schema.json",
            Some("rustev.plan-bundle-signature/1"),
        ),
        (
            "rustev.definition-2.template.schema.json",
            Some("rustev.definition/2"),
        ),
        (
            "rustev.remote-infer-1.request.schema.json",
            Some("rustev.remote-infer/1"),
        ),
        ("README.md", None),
        ("rustev.plan.schema.json", None),
    ] {
        assert_eq!(schema_version(file).as_deref(), version, "{file}");
    }
}

#[test]
fn a_family_version_is_three_canonical_numbers() {
    assert_eq!(family_version("0.10.0"), Some((0, 10, 0)));
    assert_eq!(family_version("0.10.0-rc.2"), Some((0, 10, 0)));
    for bad in ["0.10", "0.10.0.1", "0.010.0", "0.+1.0", "v0.1.0", ""] {
        assert_eq!(family_version(bad), None, "{bad}");
    }
}

#[test]
fn the_notes_repeat_the_end_date_until_it_passes() {
    let a = declared("rustev.a/1", "2028-01-10");
    let listed = Ok(vec![("rustev.a/1".to_string(), "2028-01-10".to_string())]);
    let first = release("0.2.0", "2027-01-10", std::slice::from_ref(&a));
    // The first release that carries it, then every later one up to that day.
    assert_eq!(window(&[], &first), listed);
    let at = |date: &str| {
        let now = release("0.3.0", date, std::slice::from_ref(&a));
        window(std::slice::from_ref(&first), &now)
    };
    assert_eq!(at("2027-02-01"), listed);
    assert_eq!(at("2028-01-10"), listed);
    assert_eq!(at("2028-01-11"), Ok(vec![]));
}

#[test]
fn an_end_date_is_at_least_twelve_months_after_the_first_release() {
    let on = |end: &str, date: &str| {
        window(&[], &release("0.2.0", date, &[declared("rustev.a/1", end)]))
    };
    assert!(
        refused(on("2028-01-09", "2027-01-10"))
            .contains("less than twelve months after 2027-01-10")
    );
    assert!(on("2028-01-10", "2027-01-10").is_ok());
    assert!(on("2029-02-28", "2028-02-29").is_err());
    assert!(on("2029-03-01", "2028-02-29").is_ok());
    // The first release that carries it counts, not an earlier one.
    let earlier = [release("0.1.0", "2026-01-01", &[])];
    let now = release(
        "0.2.0",
        "2027-01-10",
        &[declared("rustev.a/1", "2027-06-01")],
    );
    assert!(refused(window(&earlier, &now)).contains("less than twelve months"));
}

#[test]
fn a_stated_end_date_moves_later_and_never_earlier() {
    let first = [release(
        "0.2.0",
        "2027-01-10",
        &[declared("rustev.a/1", "2028-06-30")],
    )];
    let now = |end: &str| release("0.3.0", "2027-03-01", &[declared("rustev.a/1", end)]);
    assert!(refused(window(&first, &now("2028-06-29"))).contains("moves from 2028-06-30"));
    assert_eq!(
        window(&first, &now("2029-01-01")),
        Ok(vec![("rustev.a/1".into(), "2029-01-01".into())])
    );
}

/// The window is the longer of the end date and two later minor releases.
#[test]
fn a_superseded_version_is_dropped_only_after_its_window() {
    let a = [declared("rustev.a/1", "2028-01-10")];
    let first = release("0.2.0", "2027-01-10", &a);
    let patch = release("0.2.1", "2027-02-01", &a);
    let one = release("0.3.0", "2027-03-01", &a);
    let two = release("0.4.0", "2027-04-01", &a);
    let schema = names(&["rustev.a/1"]);
    let none = names(&[]);
    let drop = |earlier: &[Release], version: &str, date: &str, keep: bool| {
        let now = release(version, date, if keep { &a } else { &[] });
        check(earlier, &now, &schema, &none)
    };
    let all = [first.clone(), patch.clone(), one.clone(), two];
    // Both conditions met: the version and its declaration may go.
    assert_eq!(drop(&all, "0.5.0", "2028-01-11", false), Ok(vec![]));
    // Its last readable day has not passed.
    assert!(
        refused(drop(&all, "0.5.0", "2028-01-10", true)).contains("dropped before its window ends")
    );
    // Only one later minor release; a patch release is none.
    let few = [first, patch, one];
    assert!(
        refused(drop(&few, "0.4.0", "2029-01-01", true)).contains("dropped before its window ends")
    );
    // Dropping the declaration as well hides neither.
    let e = drop(&all, "0.5.0", "2027-06-01", false).unwrap_err();
    assert_eq!(e.len(), 2, "{e:?}");
    assert!(
        e[0].contains("the declaration of `rustev.a/1` is gone before its window ends"),
        "{e:?}"
    );
}

/// The notes of the release that drops a version never call it readable: a
/// later end date declared in that same release keeps the window open.
#[test]
fn an_end_date_moved_later_holds_the_version_in_the_same_release() {
    let old = [declared("rustev.a/1", "2028-01-10")];
    let earlier = [
        release("0.2.0", "2027-01-10", &old),
        release("0.3.0", "2027-03-01", &old),
        release("0.4.0", "2027-04-01", &old),
    ];
    let schema = names(&["rustev.a/1"]);
    let drop = |end: &str| {
        let now = release("0.5.0", "2028-02-01", &[declared("rustev.a/1", end)]);
        check(&earlier, &now, &schema, &names(&[]))
    };
    for later in ["2028-02-01", "2029-01-01"] {
        let e = refused(drop(later));
        assert!(e.contains("dropped before its window ends"), "{e}");
        assert!(e.contains(&format!("readable until {later}")), "{e}");
    }
    // Kept with its old date, or moved to one that has passed too, the
    // declaration does not hold the version, and the notes list nothing.
    assert_eq!(drop("2028-01-10"), Ok(vec![]));
    assert_eq!(drop("2028-01-31"), Ok(vec![]));
}

#[test]
fn a_version_no_release_declared_superseded_is_not_dropped() {
    let earlier = [release("0.1.0", "2026-01-01", &[])];
    let before = names(&["rustev.a/1", "rustev.a/2"]);
    let after = names(&["rustev.a/2"]);
    let now = release("0.2.0", "2030-01-01", &[]);
    assert!(
        refused(check(&earlier, &now, &before, &after))
            .contains("`rustev.a/1` is dropped and no earlier release declares it superseded")
    );
    // A declaration made in the release that drops it is too late.
    let now = release(
        "0.2.0",
        "2030-01-01",
        &[declared("rustev.a/1", "2032-01-01")],
    );
    assert!(check(&earlier, &now, &before, &after).is_err());
    // A newer version beside it changes nothing.
    let now = release("0.2.0", "2030-01-01", &[]);
    assert_eq!(check(&earlier, &now, &after, &before), Ok(vec![]));
}

#[test]
fn a_declaration_names_one_version_once_and_a_successor_that_exists() {
    let twice = [
        declared("rustev.a/1", "2029-01-01"),
        declared("rustev.a/1", "2030-01-01"),
    ];
    let now = release("0.2.0", "2027-01-01", &twice);
    assert!(refused(window(&[], &now)).contains("`rustev.a/1` is declared superseded twice"));
    let now = release("0.2.0", "2027-01-01", &twice[..1]);
    let old = names(&["rustev.a/1"]);
    assert!(
        refused(check(&[], &now, &old, &old))
            .contains("`rustev.a/9`, which has no published schema")
    );
    let both = names(&["rustev.a/1", "rustev.a/9"]);
    assert!(check(&[], &now, &old, &both).is_ok());
}
