//! A refused document's error names the place and the kind of error, and
//! repeats none of the document's text. SYNTHETIC documents only.

use rustev_contract::Document;
use rustev_contract::bounded::{parse_bounded, refusal_text};
use rustev_contract::definition::Definition;
use rustev_contract::ids::PlanId;
use rustev_contract::limits::DEFINITION_V1;
use rustev_contract::redaction::RedactionPolicy;

const MARK: &str = "SYNTHETIC-MARK";

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
#[allow(dead_code)]
struct Shape {
    count: Option<u64>,
    kind: Option<Kind>,
    id: Option<PlanId>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    First,
    Second,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Bare {}

fn shape(text: &str) -> String {
    let e = parse_bounded::<Shape>(text.as_bytes(), &DEFINITION_V1).unwrap_err();
    e.to_string()
}

#[test]
fn a_refusal_names_the_kind_and_the_place_only() {
    let cases = [
        (
            format!(r#"{{"{MARK}":1}}"#),
            "unknown field, expected one of `count`, `kind`, `id` at line 1 column 17",
        ),
        (
            format!(r#"{{"kind":"{MARK}"}}"#),
            "unknown variant, expected `first` or `second` at line 1 column 24",
        ),
        (
            format!(r#"{{"count":"{MARK}"}}"#),
            "invalid type: string, expected u64 at line 1 column 25",
        ),
        (
            r#"{"count":-77123}"#.to_string(),
            "invalid value: integer, expected u64 at line 1 column 15",
        ),
        (
            format!(r#"{{"id":"{MARK}"}}"#),
            "not an identity (`sha256:` and 64 lowercase hex digits) at line 1 column 23",
        ),
        (
            format!(r#"{{"{MARK}":1,"{MARK}":2}}"#),
            "duplicate key at byte 20",
        ),
    ];
    for (text, expected) in cases {
        let got = shape(&text);
        assert!(got.ends_with(expected), "{text}: {got}");
        assert!(!got.contains(MARK) && !got.contains("77123"), "{got}");
    }
}

#[test]
fn text_that_looks_like_an_expectation_is_left_out() {
    for text in [
        format!(r#"{{"count":"a, expected {MARK}"}}"#),
        format!(r#"{{"kind":"a`, expected `{MARK}"}}"#),
        format!(r#"{{"a`, expected `{MARK}":1}}"#),
    ] {
        let got = shape(&text);
        assert!(!got.contains(MARK), "{got}");
        assert!(got.contains(", expected "), "{got}");
    }
    let bare = format!(r#"{{"a, expected {MARK}":1}}"#);
    let e = serde_json::from_str::<Bare>(&bare).unwrap_err();
    let got = refusal_text(&e);
    assert!(!got.contains(MARK), "{got}");
    assert!(
        got.starts_with("unknown field, there are no fields at line 1"),
        "{got}"
    );
}

#[test]
fn a_missing_field_and_a_syntax_error_keep_their_text() {
    let e = Definition::parse(br#"{"schema":"rustev.definition/1"}"#).unwrap_err();
    assert!(e.to_string().contains("missing field `"), "{e}");
    let e = parse_bounded::<Shape>(b"{\"count\":", &DEFINITION_V1).unwrap_err();
    assert!(e.to_string().contains("at byte 9"), "{e}");
}

#[test]
fn a_value_parsed_without_a_position_is_left_out_too() {
    let e = serde_json::from_value::<Shape>(serde_json::json!({ MARK: 1 })).unwrap_err();
    assert_eq!(
        refusal_text(&e),
        "unknown field, expected one of `count`, `kind`, `id`"
    );
}

#[test]
fn the_schema_text_of_a_refused_document_is_left_out() {
    let policy = |v: serde_json::Value| {
        RedactionPolicy::parse_validated(v.to_string().as_bytes())
            .unwrap_err()
            .to_string()
    };
    let base = serde_json::json!({
        "schema": "rustev.redaction/1"
    });
    let mut v = base.clone();
    v["schema"] = MARK.into();
    let got = policy(v);
    assert!(!got.contains(MARK), "{got}");
    assert!(got.contains("rustev.redaction/1"), "{got}");
    let mut v = base.clone();
    v["fields"] = serde_json::json!([{ "field": MARK, "action": "drop" }]);
    let got = policy(v);
    assert!(!got.contains(MARK) && got.contains("fields"), "{got}");
    let mut v = base;
    v["content_events"] = serde_json::json!([MARK]);
    let got = policy(v);
    assert!(
        !got.contains(MARK) && got.contains("content_events"),
        "{got}"
    );
}
