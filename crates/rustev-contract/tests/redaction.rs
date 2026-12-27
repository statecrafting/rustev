//! Spec 028, 3.3, 3.4 and 3.10.1: the redaction policy document, its
//! validation and evaluation, the keyed digest and the span line document.

use std::collections::BTreeMap;

use rustev_contract::Document;
use rustev_contract::definition::ProvenanceClass;
use rustev_contract::evidence::EvidenceRecord;
use rustev_contract::judgment::OutValue;
use rustev_contract::redaction::{
    Action, Applied, DigestKey, FieldClass, FieldOverride, KeyError, PolicyError, REDACTION,
    RedactionPolicy, Redactor, RedactorError, ValueShape, View, lineage_class, value_classes,
};
use rustev_contract::trace::{
    Mark, SpanKind, SpanStatus, TRACE, TraceAttr, TraceEvent, TraceLine, TraceLineError,
    TraceResource, TraceScope, TraceValue,
};
use rustev_contract::trace_fields::{self, SCHEMA_URL, fixed, span};
use serde_json::{Value, json};

/// Assert `v` fits the emitted JSON Schema of `version` (spec 027, 3.2.2;
/// R-46 added this document to the emission).
fn fits_emitted_schema(v: &serde_json::Value, version: &str) {
    let file = format!("{}.schema.json", version.replace('/', "-"));
    let s = rustev_contract::schema_emit::document_schemas()
        .into_iter()
        .find(|s| s.file == file)
        .unwrap_or_else(|| panic!("{file} is emitted"));
    let schema: serde_json::Value = serde_json::from_slice(&s.bytes).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let errors: Vec<String> = validator
        .iter_errors(v)
        .take(3)
        .map(|e| format!("{e} at {}", e.instance_path()))
        .collect();
    assert!(errors.is_empty(), "{version}: {errors:?}");
}

fn key() -> DigestKey {
    DigestKey::new("test", &(0u8..32).collect::<Vec<u8>>()).unwrap()
}

fn policy(json: &str) -> Result<RedactionPolicy, PolicyError> {
    RedactionPolicy::parse_validated(json.as_bytes())
}

fn s(v: &str) -> TraceValue {
    TraceValue::Str(v.to_string())
}

// 3.4.3: the default policy.

#[test]
fn the_default_policy_denies_text_digests_ids_and_allows_the_rest() {
    let p = RedactionPolicy::default();
    p.validate().unwrap();
    use FieldClass::*;
    for c in [
        UserSupplied,
        ThirdParty,
        AttributedClaim,
        GeneratedText,
        FreeTextDetail,
        AuthenticatedAppField,
        SystemOfRecord,
        ModelDerived,
    ] {
        assert_eq!(p.class_action(c), Action::Drop, "{c}");
    }
    for c in [Id, ContentDigest] {
        assert_eq!(p.class_action(c), Action::Digest, "{c}");
    }
    for c in [Enum, Number, PlanMetadata, ModelIdentity] {
        assert_eq!(p.class_action(c), Action::Allow, "{c}");
    }
    assert!(p.content_events.is_empty());
    // An explicit empty document is the same policy, with the same id.
    let parsed = policy(r#"{"schema":"rustev.redaction/1"}"#).unwrap();
    assert_eq!(parsed, p);
    assert_eq!(parsed.policy_id(), p.policy_id());
    assert!(p.policy_id().as_str().starts_with("sha256:"));
}

#[test]
fn the_policy_id_is_the_digest_of_canonical_bytes() {
    let a = policy(
        r#"{"schema":"rustev.redaction/1","classes":{"number":"drop","id":"allow"},"fields":[{"field":"rustev.decision.id","action":"digest"}]}"#,
    )
    .unwrap();
    let b = policy(
        r#"{ "fields":[{"action":"digest","field":"rustev.decision.id"}], "classes":{"id":"allow","number":"drop"}, "schema":"rustev.redaction/1" }"#,
    )
    .unwrap();
    assert_eq!(a.policy_id(), b.policy_id());
    assert_ne!(a.policy_id(), RedactionPolicy::default().policy_id());
}

// 3.4.2: every refusal, naming the entry.

#[test]
fn a_class_wide_grant_to_a_deny_class_is_refused() {
    for class in [
        "user-supplied",
        "third-party",
        "attributed-claim",
        "generated-text",
        "free-text-detail",
    ] {
        for action in [r#""allow""#, r#"{"truncate":{"bytes":16}}"#] {
            let e = policy(&format!(
                r#"{{"schema":"rustev.redaction/1","classes":{{"{class}":{action}}}}}"#
            ))
            .unwrap_err();
            assert!(
                matches!(&e, PolicyError::ClassGrant { class: c, .. } if c.name() == class),
                "{class} {action}: {e:?}"
            );
            assert!(e.to_string().contains(class));
        }
        // A digest or drop is not a grant.
        policy(&format!(
            r#"{{"schema":"rustev.redaction/1","classes":{{"{class}":"digest"}}}}"#
        ))
        .unwrap();
    }
    // The other default-drop classes may be granted class-wide.
    for class in [
        "authenticated-app-field",
        "system-of-record",
        "model-derived",
    ] {
        policy(&format!(
            r#"{{"schema":"rustev.redaction/1","classes":{{"{class}":"allow"}}}}"#
        ))
        .unwrap();
    }
}

#[test]
fn a_deny_field_may_be_allowed_by_name() {
    let p = policy(
        r#"{"schema":"rustev.redaction/1","fields":[{"field":"rustev.attempt.failure_detail","action":"allow"},{"field":"rustev.outcome.param.amount","action":{"truncate":{"bytes":8}}}]}"#,
    )
    .unwrap();
    assert_eq!(
        p.action("rustev.attempt.failure_detail", FieldClass::FreeTextDetail),
        Action::Allow
    );
    assert_eq!(
        p.action("rustev.outcome.param.amount", FieldClass::UserSupplied),
        Action::Truncate { bytes: 8 }
    );
    assert_eq!(
        p.action("rustev.outcome.param.other", FieldClass::UserSupplied),
        Action::Drop
    );
}

#[test]
fn an_unknown_or_repeated_field_is_refused() {
    let e = policy(
        r#"{"schema":"rustev.redaction/1","fields":[{"field":"rustev.nope","action":"allow"}]}"#,
    )
    .unwrap_err();
    assert_eq!(
        e,
        PolicyError::UnknownField {
            field: "rustev.nope".into()
        }
    );
    let e = policy(
        r#"{"schema":"rustev.redaction/1","fields":[{"field":"rustev.step.id","action":"allow"},{"field":"rustev.step.id","action":"drop"}]}"#,
    )
    .unwrap_err();
    assert_eq!(
        e,
        PolicyError::DuplicateField {
            field: "rustev.step.id".into()
        }
    );
    // A template's bare prefix or a two-segment instance is no field.
    for bad in [
        "rustev.outcome.param.",
        "rustev.outcome.param.a.b",
        "rustev.exchange.extra.*",
    ] {
        let e = policy(&format!(
            r#"{{"schema":"rustev.redaction/1","fields":[{{"field":"{bad}","action":"allow"}}]}}"#
        ))
        .unwrap_err();
        assert!(matches!(e, PolicyError::UnknownField { .. }), "{bad}");
    }
}

#[test]
fn a_fixed_field_cannot_be_overridden() {
    for f in [
        fixed::POLICY_ID,
        fixed::KEY_ID,
        fixed::WITHHELD,
        fixed::SCHEMA_VERSION,
    ] {
        let e = policy(&format!(
            r#"{{"schema":"rustev.redaction/1","fields":[{{"field":"{f}","action":"drop"}}]}}"#
        ))
        .unwrap_err();
        assert_eq!(e, PolicyError::FixedField { field: f.into() });
    }
}

#[test]
fn bounds_are_refused() {
    for bytes in [0u32, 4097] {
        let e = policy(&format!(
            r#"{{"schema":"rustev.redaction/1","classes":{{"plan-metadata":{{"truncate":{{"bytes":{bytes}}}}}}}}}"#
        ))
        .unwrap_err();
        assert!(matches!(e, PolicyError::TruncateBytes { bytes: b, .. } if b == bytes));
        let e = policy(&format!(
            r#"{{"schema":"rustev.redaction/1","fields":[{{"field":"rustev.step.id","action":{{"truncate":{{"bytes":{bytes}}}}}}}]}}"#
        ))
        .unwrap_err();
        assert!(
            matches!(&e, PolicyError::TruncateBytes { entry, .. } if entry == "fields.rustev.step.id")
        );
    }
    let mut p = RedactionPolicy {
        fields: (0..513)
            .map(|i| FieldOverride {
                field: format!("rustev.outcome.param.p{i}"),
                action: Action::Allow,
            })
            .collect(),
        ..RedactionPolicy::default()
    };
    assert_eq!(p.validate(), Err(PolicyError::TooManyFields { count: 513 }));
    p.fields.truncate(512);
    p.validate().unwrap();
}

#[test]
fn content_events_name_only_content_fields() {
    // No catalogue content field exists until #76 B5 or B6 (3.5.7).
    let e = policy(r#"{"schema":"rustev.redaction/1","content_events":["rustev.step.id"]}"#)
        .unwrap_err();
    assert_eq!(
        e,
        PolicyError::NotContentField {
            field: "rustev.step.id".into()
        }
    );
}

#[test]
fn unknown_members_classes_actions_and_schemas_are_refused() {
    for bad in [
        r#"{"schema":"rustev.redaction/1","extra":1}"#,
        r#"{"schema":"rustev.redaction/2"}"#,
        r#"{"schema":"rustev.redaction/1","classes":{"secret":"allow"}}"#,
        r#"{"schema":"rustev.redaction/1","classes":{"id":"hash"}}"#,
        r#"{"schema":"rustev.redaction/1","fields":[{"field":"rustev.step.id","action":"allow","why":1}]}"#,
    ] {
        assert!(matches!(policy(bad), Err(PolicyError::Parse(_))), "{bad}");
    }
}

// 3.4.4: effective action.

#[test]
fn the_effective_action_is_override_then_class_then_default() {
    let p = policy(
        r#"{"schema":"rustev.redaction/1","classes":{"plan-metadata":"digest"},"fields":[{"field":"rustev.step.id","action":"allow"}]}"#,
    )
    .unwrap();
    assert_eq!(
        p.action("rustev.step.id", FieldClass::PlanMetadata),
        Action::Allow
    );
    assert_eq!(
        p.action("rustev.plan.id", FieldClass::PlanMetadata),
        Action::Digest
    );
    assert_eq!(p.action("rustev.outcome", FieldClass::Enum), Action::Allow);
    // A fixed field is always allowed, whatever its value's class.
    assert_eq!(
        p.action(fixed::POLICY_ID, FieldClass::UserSupplied),
        Action::Allow
    );
}

// 3.4.5: the keyed digest.

#[test]
fn committed_digest_vectors() {
    // Computed independently with Python's `hmac` over the same message
    // layout; key bytes 0x00 to 0x1f.
    let k = key();
    let cases = [
        (
            FieldClass::Id,
            s("dec-0001"),
            "dd8ed86e5f7f74ababc41d3ec247d3ed13980671c7d04f8ea546e2d0500d2734",
        ),
        (
            FieldClass::Id,
            s("attempt-7"),
            "017a14aff9f8f7e13745395270bb1d56bc3ea1212cee4f463962da86df7db51d",
        ),
        (
            FieldClass::ContentDigest,
            s("sha256:abababababababababababababababababababababababababababababababab"),
            "ef88504eef75bc2ba7065f40ee4b75c09b946bc89533bd390441d99333d9aad9",
        ),
        (
            FieldClass::Number,
            TraceValue::Int(42),
            "a2a9d1e7461e98d00b389dc7feff250f3923c4036aa1273b7a9de23ecfe8fd43",
        ),
        (
            FieldClass::PlanMetadata,
            TraceValue::StrArray(vec!["a".into(), "b".into()]),
            "03adde733e07f605e53d884bc4b8f2e927dedff18366f8c7f897353c2ddfe597",
        ),
    ];
    for (class, value, want) in cases {
        assert_eq!(k.digest(class, &value), format!("hmac-sha256:{want}"));
    }
    let k2 = DigestKey::new("other", &[0x42; 48]).unwrap();
    assert_eq!(
        k2.digest(FieldClass::Id, &s("dec-0001")),
        "hmac-sha256:4645724ab54304653241a065045aa3ea9e03f25cea71ade7b207856c3805fd8d"
    );
}

#[test]
fn the_same_id_in_two_fields_of_one_class_digests_alike_and_a_key_changes_it() {
    let r = Redactor::new(RedactionPolicy::default(), Some(key())).unwrap();
    let a = r.apply("rustev.decision.id", FieldClass::Id, &s("x-1"));
    let b = r.apply("rustev.attempt.id", FieldClass::Id, &s("x-1"));
    assert_eq!(a, b);
    let Applied::Kept(TraceAttr { v, r: mark }) = &a else {
        panic!("digested")
    };
    assert_eq!(*mark, Mark::Digest);
    assert!(v.as_str().unwrap().starts_with("hmac-sha256:"));
    // Another class is another domain.
    let c = r.apply("rustev.snapshot.id", FieldClass::ContentDigest, &s("x-1"));
    assert_ne!(a, c);
    let r2 = Redactor::new(
        RedactionPolicy::default(),
        Some(DigestKey::new("test", &[7; 32]).unwrap()),
    )
    .unwrap();
    assert_ne!(a, r2.apply("rustev.decision.id", FieldClass::Id, &s("x-1")));
}

#[test]
fn a_digest_without_a_key_refuses_construction() {
    assert_eq!(
        Redactor::new(RedactionPolicy::default(), None).unwrap_err(),
        RedactorError::DigestWithoutKey
    );
    let no_digest = policy(
        r#"{"schema":"rustev.redaction/1","classes":{"id":"drop","content-digest":"drop"}}"#,
    )
    .unwrap();
    let r = Redactor::new(no_digest.clone(), None).unwrap();
    assert_eq!(r.key_id(), "none");
    let mut with_field = no_digest;
    with_field.fields.push(FieldOverride {
        field: "rustev.step.id".into(),
        action: Action::Digest,
    });
    assert_eq!(
        Redactor::new(with_field, None).unwrap_err(),
        RedactorError::DigestWithoutKey
    );
}

#[test]
fn key_bounds() {
    assert_eq!(
        DigestKey::new("k", &[0; 31]).unwrap_err(),
        KeyError::KeyLength { len: 31 }
    );
    assert_eq!(
        DigestKey::new("k", &[0; 65]).unwrap_err(),
        KeyError::KeyLength { len: 65 }
    );
    assert_eq!(
        DigestKey::new("", &[0; 32]).unwrap_err(),
        KeyError::KeyIdLength { len: 0 }
    );
    assert!(DigestKey::new(&"k".repeat(65), &[0; 64]).is_err());
    DigestKey::new(&"k".repeat(64), &[0; 64]).unwrap();
}

#[test]
fn application_drops_truncates_and_allows() {
    let p = policy(
        r#"{"schema":"rustev.redaction/1","fields":[{"field":"rustev.plan.id","action":{"truncate":{"bytes":4}}}]}"#,
    )
    .unwrap();
    let r = Redactor::new(p, Some(key())).unwrap();
    assert_eq!(
        r.apply(
            "rustev.attempt.failure_detail",
            FieldClass::FreeTextDetail,
            &s("secret")
        ),
        Applied::Dropped
    );
    assert_eq!(
        r.apply("rustev.plan.id", FieldClass::PlanMetadata, &s("sha256:abc")),
        Applied::Kept(TraceAttr {
            v: s("sha2"),
            r: Mark::Truncated
        })
    );
    assert_eq!(
        r.apply("rustev.plan.id", FieldClass::PlanMetadata, &s("abc")),
        Applied::Kept(TraceAttr {
            v: s("abc"),
            r: Mark::Allow
        })
    );
    assert_eq!(
        r.apply(
            "rustev.attempt.ordinal",
            FieldClass::Number,
            &TraceValue::Int(3)
        ),
        Applied::Kept(TraceAttr {
            v: TraceValue::Int(3),
            r: Mark::Allow
        })
    );
    // An array of ids is digested element by element.
    let Applied::Kept(a) = r.apply(
        "rustev.excluded.candidate",
        FieldClass::Id,
        &TraceValue::StrArray(vec!["c1".into(), "c2".into()]),
    ) else {
        panic!()
    };
    let TraceValue::StrArray(items) = a.v else {
        panic!()
    };
    assert_eq!(items[0], key().digest(FieldClass::Id, &s("c1")));
}

// 3.3.2: the lineage rule.

#[test]
fn a_number_copied_from_a_user_input_is_dropped_by_default() {
    let class = lineage_class(false, [ProvenanceClass::UserSupplied]);
    let r = Redactor::new(RedactionPolicy::default(), Some(key())).unwrap();
    assert_eq!(
        r.apply("rustev.outcome.param.amount", class, &TraceValue::Int(1200)),
        Applied::Dropped
    );
    let class = lineage_class(false, []);
    assert!(matches!(
        r.apply("rustev.outcome.param.amount", class, &TraceValue::Int(1200)),
        Applied::Kept(_)
    ));
}

// 3.3.2 with 036: everything a value was made from decides its class.

fn meta(provenance: &[&str]) -> Value {
    json!({"grade": "ungraded", "provenance": provenance, "sources": [],
           "as_of_ms": "none", "basis": "computed"})
}

fn made_from(inputs: Value, steps: Value, acquisitions: Value) -> EvidenceRecord {
    let id = format!("sha256:{}", "0".repeat(64));
    let mut v = json!({
        "schema": "rustev.evidence/2", "decision_id": "d", "plan_id": id,
        "definition_id": id, "snapshot_id": id, "evaluation_time_ms": 0,
        "inputs": inputs, "steps": steps,
        "judgment": {"schema": "rustev.judgment/1", "plan_id": id, "snapshot_id": id,
            "evaluation_time_ms": 0, "outcome": {"escalate": {"reason": "r"}},
            "derivation": "exact-derived", "lineage": {"inputs": [], "steps": []},
            "notices": [], "trace": []},
    });
    if acquisitions != Value::Null {
        v["acquisitions"] = acquisitions;
    }
    serde_json::from_value(v).unwrap()
}

fn input(field: &str, provenance: &str) -> Value {
    json!({"field": field, "status": {"resolved":
        {"provenance": provenance, "as_of_ms": 0, "source": "host"}}})
}

fn row(step: &str, derivation: &str) -> Value {
    json!({"step": step, "instance": [],
           "status": {"resolved": {"kind": "text", "derivation": derivation}}})
}

fn acquired(step: &str, outcome: Value, items: Vec<Value>) -> Value {
    let digest = format!("sha256:{}", "1".repeat(64));
    let items: Vec<Value> = items
        .into_iter()
        .map(|meta| json!({"digest": digest, "meta": meta}))
        .collect();
    json!({"step": step, "kind": "acquire", "outcome": outcome, "stopped_by": "exhausted",
        "truncated": 0, "request_constructed": false, "items": items,
        "tiers": [{"name": step, "outcome": "ok", "relaxation": 0, "source": "catalog",
            "operation": "search", "request_constructed": false, "items_received": 1,
            "unique_items_added": 1, "duplicates": 0, "pages": []}]})
}

fn classes(
    e: &EvidenceRecord,
    shape: ValueShape,
    inputs: &[&str],
    steps: &[&str],
) -> Vec<FieldClass> {
    value_classes(shape, e, inputs.iter().copied(), steps.iter().copied())
        .into_iter()
        .collect()
}

#[test]
fn an_acquired_value_takes_the_provenance_its_items_state() {
    use FieldClass::*;
    let mut nested = meta(&[]);
    nested["fields"] = json!({"title": meta(&["user-supplied"])});
    let e = made_from(
        json!([input("policy", "system-of-record")]),
        json!([
            row("lookup", "exact-derived"),
            row("filter", "exact-derived")
        ]),
        json!([acquired(
            "lookup",
            json!("resolved"),
            vec![meta(&["third-party"]), nested]
        )]),
    );
    for steps in [&["lookup"][..], &["filter", "lookup"]] {
        assert_eq!(
            classes(&e, ValueShape::Text, &[], steps),
            [UserSupplied, ThirdParty]
        );
    }
    // With an input, both count.
    assert_eq!(
        classes(&e, ValueShape::Other, &["policy"], &["lookup"]),
        [UserSupplied, ThirdParty, SystemOfRecord]
    );
    // A closed value stays `enum`; another step's page does not count.
    assert_eq!(
        classes(&e, ValueShape::Closed, &["policy"], &["lookup"]),
        [Enum]
    );
    assert_eq!(
        classes(&e, ValueShape::Text, &["policy"], &["filter"]),
        [SystemOfRecord]
    );
}

#[test]
fn a_source_the_record_does_not_establish_is_the_most_restrictive() {
    use FieldClass::*;
    let failed = json!({"unresolved": {"missing_evidence": {"fields": []}}});
    let e = made_from(
        json!([{"field": "gone", "status": {"unresolved": {"missing_evidence": {"fields": ["gone"]}}}}]),
        json!([row("literal", "exact-derived")]),
        json!([
            acquired(
                "silent",
                json!("resolved"),
                vec![meta(&["system-of-record"]), meta(&[])]
            ),
            acquired("empty", json!("resolved"), vec![]),
            acquired("failed", failed, vec![]),
            acquired("guarded", json!({"skipped": {"guard": "g"}}), vec![]),
        ]),
    );
    for (inputs, steps, expected) in [
        (&["gone"][..], &[][..], vec![AttributedClaim]),
        (&["not-recorded"], &[], vec![AttributedClaim]),
        (&[], &["not-recorded"], vec![AttributedClaim]),
        (&[], &["silent"], vec![AttributedClaim, SystemOfRecord]),
        (&[], &["empty"], vec![AttributedClaim]),
        (&[], &["failed"], vec![AttributedClaim]),
        // No page was read, and a literal has no source.
        (&[], &["guarded"], vec![PlanMetadata]),
        (&[], &["literal"], vec![PlanMetadata]),
        (&[], &[], vec![PlanMetadata]),
    ] {
        assert_eq!(
            classes(&e, ValueShape::Text, inputs, steps),
            expected,
            "{inputs:?} {steps:?}"
        );
    }
}

#[test]
fn a_model_step_adds_its_own_class_and_its_text_is_generated() {
    use FieldClass::*;
    let id = format!("sha256:{}", "0".repeat(64));
    let mut graded = row("claim", "exact-derived");
    graded["meta"] = meta(&["user-supplied"]);
    let mut e = made_from(
        json!([input("message", "authenticated-app-field")]),
        json!([
            row("score", "model-derived"),
            row("read", "model-derived"),
            graded
        ]),
        Value::Null,
    );
    e.extraction = Some(vec![
        serde_json::from_value(
            json!({"step": "read", "template_id": id, "schema_digest": id,
            "artifact": id, "fallback": "none",
            "request_outcome": "succeeded", "fields": []}),
        )
        .unwrap(),
    ]);
    // A model's text is generated; its number, and another model's, are not.
    for step in ["read", "read/note"] {
        assert_eq!(
            classes(&e, ValueShape::Text, &["message"], &[step]),
            [AuthenticatedAppField, ModelDerived, GeneratedText]
        );
    }
    for (shape, step) in [(ValueShape::Other, "read"), (ValueShape::Text, "score")] {
        assert_eq!(
            classes(&e, shape, &["message"], &[step]),
            [AuthenticatedAppField, ModelDerived]
        );
    }
    assert_eq!(
        classes(&e, ValueShape::Text, &[], &["claim"]),
        [UserSupplied]
    );
}

#[test]
fn the_strictest_class_is_the_one_the_policy_withholds_most() {
    use FieldClass::*;
    let mut p = RedactionPolicy::default();
    // Equal actions: the order of 3.3.2, a model's text first.
    assert_eq!(
        p.strictest_class([SystemOfRecord, ThirdParty, GeneratedText]),
        GeneratedText
    );
    assert_eq!(
        p.strictest_class([UserSupplied, ThirdParty, AttributedClaim]),
        AttributedClaim
    );
    assert_eq!(
        p.strictest_class([SystemOfRecord, ModelDerived]),
        ModelDerived
    );
    assert_eq!(p.strictest_class([]), PlanMetadata);
    // The policy decides first, whatever the order.
    p.classes.insert(GeneratedText, Action::Digest);
    assert_eq!(
        p.strictest_class([GeneratedText, UserSupplied]),
        UserSupplied
    );
    p.classes.insert(ModelDerived, Action::Allow);
    assert_eq!(
        p.strictest_class([SystemOfRecord, ModelDerived]),
        SystemOfRecord
    );
    p.classes
        .insert(ModelDerived, Action::Truncate { bytes: 9 });
    p.classes
        .insert(SystemOfRecord, Action::Truncate { bytes: 8 });
    assert_eq!(
        p.strictest_class([ModelDerived, SystemOfRecord]),
        SystemOfRecord
    );
}

#[test]
fn a_value_is_text_when_any_part_of_it_can_be() {
    use OutValue::*;
    let text = || Text("t".into());
    let attributed = |v| Attributed {
        value: Box::new(v),
        derivation: rustev_contract::judgment::Derivation::ModelDerived,
        origin: rustev_contract::extraction_results::AcceptedOrigin::Extracted,
    };
    for (v, shape) in [
        (Bool(true), ValueShape::Closed),
        (Enum("a".into()), ValueShape::Closed),
        (Integer(1), ValueShape::Other),
        (List(vec![Integer(1), Enum("a".into())]), ValueShape::Other),
        (attributed(Enum("a".into())), ValueShape::Other),
        (text(), ValueShape::Text),
        (attributed(text()), ValueShape::Text),
        (List(vec![Integer(1), text()]), ValueShape::Text),
        (
            Record([("k".to_string(), List(vec![text()]))].into()),
            ValueShape::Text,
        ),
        (
            Filtered(rustev_contract::judgment::Filtered {
                eligible: vec![],
                excluded: vec![],
                counts: Default::default(),
            }),
            ValueShape::Text,
        ),
    ] {
        assert_eq!(ValueShape::from(&v), shape, "{v:?}");
    }
}

#[test]
fn a_reader_withholds_a_judgment_value_that_a_model_may_have_written() {
    let mut p = RedactionPolicy::default();
    for c in FieldClass::ALL {
        p.classes.insert(c, Action::Digest);
    }
    let field = "rustev.outcome.param.note";
    assert_eq!(p.reader_action(field), Some(Action::Digest));
    p.classes.remove(&FieldClass::GeneratedText);
    assert_eq!(p.reader_action(field), Some(Action::Drop));
}

// 3.11.3: what a keyless reader shows.

fn attr(v: &str, r: Mark) -> TraceAttr {
    TraceAttr { v: s(v), r }
}

#[test]
fn a_reader_never_shows_more_than_its_policy() {
    let d = RedactionPolicy::default();
    // A field the reader's policy drops is withheld even when written raw.
    assert_eq!(
        d.view("rustev.attempt.failure_detail", &attr("x", Mark::Allow)),
        View::Withheld
    );
    // A digest field written raw is withheld; written as a digest, shown.
    assert_eq!(
        d.view("rustev.decision.id", &attr("dec-1", Mark::Allow)),
        View::Withheld
    );
    let dg = attr("hmac-sha256:00", Mark::Digest);
    assert_eq!(d.view("rustev.decision.id", &dg), View::Shown(dg.clone()));
    // Allowed fields show as written.
    let a = attr("propose", Mark::Allow);
    assert_eq!(d.view("rustev.outcome", &a), View::Shown(a.clone()));
    // Outside the catalogue: never shown.
    assert_eq!(d.view("user.email", &a), View::NotInCatalogue);
    // Fixed fields always show.
    let w = TraceAttr {
        v: TraceValue::StrArray(vec![]),
        r: Mark::Allow,
    };
    assert_eq!(d.view(fixed::WITHHELD, &w), View::Shown(w.clone()));
}

#[test]
fn a_reader_truncate_cuts_raw_values_and_keeps_digests() {
    let p = policy(
        r#"{"schema":"rustev.redaction/1","classes":{"plan-metadata":{"truncate":{"bytes":3}},"id":{"truncate":{"bytes":3}}}}"#,
    )
    .unwrap();
    assert_eq!(
        p.view("rustev.step.id", &attr("triage", Mark::Allow)),
        View::Shown(attr("tri", Mark::Truncated))
    );
    assert_eq!(
        p.view("rustev.step.id", &attr("triag", Mark::Truncated)),
        View::Shown(attr("tri", Mark::Truncated))
    );
    let dg = attr("hmac-sha256:abcdef", Mark::Digest);
    assert_eq!(p.view("rustev.decision.id", &dg), View::Shown(dg.clone()));
}

#[test]
fn a_reader_applies_the_strictest_class_to_a_lineage_field() {
    // The reader cannot know a parameter's lineage, so a parameter is
    // withheld unless the policy allows it by name.
    let d = RedactionPolicy::default();
    let v = attr("1200", Mark::Allow);
    assert_eq!(d.view("rustev.outcome.param.amount", &v), View::Withheld);
    assert_eq!(d.view("rustev.position.score", &v), View::Withheld);
    let p = policy(
        r#"{"schema":"rustev.redaction/1","fields":[{"field":"rustev.outcome.param.amount","action":"allow"}]}"#,
    )
    .unwrap();
    assert_eq!(
        p.view("rustev.outcome.param.amount", &v),
        View::Shown(v.clone())
    );
}

// 3.10.1: the span line document.

fn withheld(names: &[&str]) -> TraceAttr {
    TraceAttr {
        v: TraceValue::StrArray(names.iter().map(|n| n.to_string()).collect()),
        r: Mark::Allow,
    }
}

fn root() -> TraceLine {
    let mut attributes = BTreeMap::new();
    attributes.insert(
        fixed::WITHHELD.to_string(),
        withheld(&["rustev.snapshot.id"]),
    );
    attributes.insert(
        "rustev.outcome".to_string(),
        attr("unresolved", Mark::Allow),
    );
    attributes.insert(
        "rustev.position.score".to_string(),
        TraceAttr {
            v: TraceValue::Double(0.1 + 0.2),
            r: Mark::Allow,
        },
    );
    let mut ev = BTreeMap::new();
    ev.insert("field".to_string(), attr("amount", Mark::Allow));
    let mut resource = BTreeMap::new();
    resource.insert(
        fixed::SCHEMA_VERSION.to_string(),
        TraceAttr {
            v: TraceValue::Int(1),
            r: Mark::Allow,
        },
    );
    TraceLine {
        schema: TRACE.to_string(),
        schema_version: 1,
        trace_id: "0af7651916cd43dd8448eb211c80319c".into(),
        span_id: "b7ad6b7169203331".into(),
        parent_span_id: None,
        name: span::DECISION.into(),
        kind: SpanKind::Internal,
        start_unix_nanos: 1_700_000_000_000_000_000,
        end_unix_nanos: 1_700_000_000_005_000_000,
        status: SpanStatus::Unset,
        attributes,
        events: vec![TraceEvent {
            name: "rustev.input".into(),
            time_unix_nanos: 1_700_000_000_000_000_000,
            attributes: ev,
        }],
        resource: Some(TraceResource {
            attributes: resource,
            schema_url: SCHEMA_URL.into(),
            scope: TraceScope {
                name: "rustev-otel".into(),
                version: "0.1.0".into(),
                schema_url: SCHEMA_URL.into(),
            },
        }),
    }
}

#[test]
fn a_line_round_trips_compact_and_sorted() {
    let line = root();
    let bytes = line.to_line().unwrap();
    assert!(!bytes.contains(&b'\n') && !bytes.contains(&b' '));
    let text = String::from_utf8(bytes.clone()).unwrap();
    // Keys sorted: `attributes` first, `trace_id` last.
    assert!(text.starts_with(r#"{"attributes":"#), "{text}");
    assert!(text.contains(r#""v":0.30000000000000004"#));
    let back = TraceLine::parse_line(&bytes).unwrap();
    assert_eq!(back, line);
    assert_eq!(back.to_line().unwrap(), bytes);
    assert_eq!(TraceLine::SCHEMA, TRACE);
}

#[test]
fn bad_lines_are_refused() {
    let mut l = root();
    l.trace_id = "0".repeat(32);
    assert!(matches!(l.to_line(), Err(TraceLineError::Invalid { .. })));
    // A span schema version other than 1, written or read.
    let mut l = root();
    l.schema_version = 2;
    assert_eq!(
        l.to_line(),
        Err(TraceLineError::Invalid {
            what: "schema_version".into()
        })
    );
    let good = String::from_utf8(root().to_line().unwrap()).unwrap();
    let v2 = good.replacen("\"schema_version\":1,", "\"schema_version\":2,", 1);
    assert_ne!(v2, good);
    assert_eq!(
        TraceLine::parse_line(v2.as_bytes()),
        Err(TraceLineError::Invalid {
            what: "schema_version".into()
        })
    );
    let mut l = root();
    l.span_id = "B7AD6B7169203331".into();
    assert!(matches!(l.to_line(), Err(TraceLineError::Invalid { .. })));
    let mut l = root();
    l.name = "rustev.secret".into();
    assert!(matches!(l.to_line(), Err(TraceLineError::Invalid { .. })));
    let mut l = root();
    l.resource = None;
    assert!(matches!(l.to_line(), Err(TraceLineError::Invalid { .. })));
    let mut l = root();
    l.attributes.remove(fixed::WITHHELD);
    assert!(matches!(l.to_line(), Err(TraceLineError::Invalid { .. })));
    let mut l = root();
    l.end_unix_nanos = 0;
    assert!(matches!(l.to_line(), Err(TraceLineError::Invalid { .. })));
    let mut l = root();
    l.attributes.insert(
        "rustev.position.score".into(),
        TraceAttr {
            v: TraceValue::Double(f64::NAN),
            r: Mark::Allow,
        },
    );
    assert!(matches!(l.to_line(), Err(TraceLineError::Invalid { .. })));
    // Over 64 KiB.
    let mut l = root();
    for i in 0..40 {
        l.attributes.insert(
            format!("rustev.outcome.param.p{i}"),
            attr(&"x".repeat(4096), Mark::Allow),
        );
    }
    assert!(matches!(l.to_line(), Err(TraceLineError::TooLong { .. })));
    // Wrong schema and unknown members.
    let text = String::from_utf8(root().to_line().unwrap()).unwrap();
    assert!(matches!(
        TraceLine::parse_line(text.replace("rustev.trace/1", "rustev.trace/2").as_bytes()),
        Err(TraceLineError::Parse(_))
    ));
    assert!(matches!(
        TraceLine::parse_line(text.replacen('{', r#"{"extra":1,"#, 1).as_bytes()),
        Err(TraceLineError::Parse(_))
    ));
    let big = format!("{}{}", text, " ".repeat(65 * 1024));
    assert!(matches!(
        TraceLine::parse_line(big.as_bytes()),
        Err(TraceLineError::Parse(_))
    ));
}

#[test]
fn every_catalogue_name_resolves_and_redaction_is_its_own_document() {
    for e in trace_fields::CATALOGUE {
        let name = if e.template {
            format!("{}x", e.name)
        } else {
            e.name.to_string()
        };
        assert_eq!(trace_fields::lookup(&name).map(|f| f.name), Some(e.name));
    }
    assert_eq!(RedactionPolicy::SCHEMA, REDACTION);
}

#[test]
fn policies_fit_the_emitted_redaction_schema() {
    let default = serde_json::to_value(RedactionPolicy::default()).unwrap();
    fits_emitted_schema(&default, rustev_contract::redaction::REDACTION);
    let rich = serde_json::json!({
        "schema": "rustev.redaction/1",
        "classes": {"enum": "allow", "system-of-record": {"truncate": {"bytes": 64}}},
        "fields": [{"field": "rustev.step.id", "action": "digest"}],
        "content_events": []
    });
    policy(&rich.to_string()).unwrap();
    fits_emitted_schema(&rich, rustev_contract::redaction::REDACTION);
}

/// Spec 082, 3.6.5: the names it adds, each with the class it states.
#[test]
fn the_outcome_fields_of_spec_082_are_in_the_catalogue() {
    use FieldClass::{Enum, Number, PlanMetadata};
    for (name, class) in [
        ("addressed_to", Enum),
        ("causes", Enum),
        ("computed_party", Enum),
        ("needs_input.fields", PlanMetadata),
        ("needs_input.questions", PlanMetadata),
        ("override", Enum),
        ("refusal.addressed_to", Enum),
        ("refusal.check", PlanMetadata),
        ("refusal.remediation", PlanMetadata),
        ("refusal.subject", PlanMetadata),
        ("refusal.transient", Enum),
        ("refusals", Number),
        ("remediation", PlanMetadata),
        ("transient", Enum),
    ] {
        let name = format!("rustev.outcome.{name}");
        let f = trace_fields::lookup(&name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(f.rule, trace_fields::ClassRule::Class(class), "{name}");
    }
}

/// Spec 080, 3.8: the names its tables add, each with the class they state.
/// A policy may name each one, and a reader shows it under the default
/// policy when its class allows it.
#[test]
fn the_generation_fields_of_spec_080_are_in_the_catalogue() {
    use FieldClass::{Enum, Id, Number, PlanMetadata};
    use rustev_contract::generation_result::TextReason;
    let mut want: Vec<(String, FieldClass)> = [
        ("rustev.generation.count.absent", Number),
        ("rustev.generation.count.backstop", Number),
        ("rustev.generation.count.generated", Number),
        ("rustev.generation.count.repaired", Number),
        ("rustev.generation.items", Number),
        ("rustev.generation.notices", Number),
        ("rustev.generation.skip_reason", Enum),
        ("rustev.generation.state", Enum),
        ("rustev.generation.text_origin", Enum),
        ("rustev.notice.kind", Enum),
        ("rustev.notice.step", PlanMetadata),
        ("rustev.text.field.byte_length", Number),
        ("rustev.text.field.field", PlanMetadata),
        ("rustev.text.field.item", Id),
        ("rustev.text.field.origin", Enum),
        ("rustev.text.field.reason", Enum),
        ("rustev.text.field.source", Enum),
        ("rustev.text.field.truncated", Enum),
        ("rustev.text_origin", Enum),
    ]
    .map(|(n, c)| (n.to_string(), c))
    .to_vec();
    // One name per reason: a new reason does not compile until it is here.
    use TextReason::*;
    for r in [
        ScreenBlocked,
        ScreenUnavailable,
        Deadline,
        RetriesExhausted,
        InvalidOutput,
        BackendUnavailable,
        BudgetExhausted,
        NotAttempted,
    ] {
        match r {
            ScreenBlocked | ScreenUnavailable | Deadline | RetriesExhausted | InvalidOutput
            | BackendUnavailable | BudgetExhausted | NotAttempted => {}
        }
        let r = serde_json::to_value(r).unwrap();
        want.push((
            format!("rustev.generation.count.reason.{}", r.as_str().unwrap()),
            Number,
        ));
    }
    catalogued(want);
    assert!(trace_fields::event::ALL.contains(&trace_fields::event::TEXT_FIELD));
}

/// Each name is a catalogue entry of its class, a policy may name it, and a
/// reader shows it under the default policy when its class allows it.
fn catalogued(want: Vec<(String, FieldClass)>) {
    for (name, class) in want {
        let e = trace_fields::lookup(&name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(e.rule, trace_fields::ClassRule::Class(class), "{name}");
        assert!(!e.content && !e.template, "{name}");
        let mut p = RedactionPolicy::default();
        p.fields.push(FieldOverride {
            field: name.clone(),
            action: Action::Drop,
        });
        p.validate().unwrap();
        assert_eq!(
            RedactionPolicy::default().reader_action(&name),
            Some(class.default_action()),
            "{name}"
        );
    }
}

/// Spec 081, 3.9.
#[test]
fn the_step_kind_fields_of_spec_081_are_in_the_catalogue() {
    use FieldClass::{Enum, Number, PlanMetadata};
    catalogued(
        [
            ("rustev.acceptance.cause", Enum),
            ("rustev.acceptance.field", PlanMetadata),
            ("rustev.acceptance.origin", Enum),
            ("rustev.acceptance.outcome", Enum),
            ("rustev.acceptance.validation", Enum),
            ("rustev.acquisition.attempt.cancellation", Enum),
            ("rustev.acquisition.attempt.charge_kind", Enum),
            ("rustev.acquisition.attempt.charge_units", Number),
            ("rustev.acquisition.attempt.end", Enum),
            ("rustev.acquisition.attempt.remote_state", Enum),
            ("rustev.acquisition.attempts", Number),
            ("rustev.acquisition.guard", PlanMetadata),
            ("rustev.acquisition.items", Number),
            ("rustev.acquisition.result", Enum),
            ("rustev.corroboration.count.contradicts", Number),
            ("rustev.corroboration.count.no_evidence", Number),
            ("rustev.corroboration.count.supports", Number),
            ("rustev.corroboration.grade_after", Enum),
            ("rustev.corroboration.grade_before", Enum),
            ("rustev.corroboration.outcome", Enum),
            ("rustev.extraction.count.absent", Number),
            ("rustev.extraction.count.extracted", Number),
            ("rustev.extraction.count.fallback", Number),
            ("rustev.extraction.fallback", Enum),
            ("rustev.extraction.field.derivation", Enum),
            ("rustev.extraction.field.field", PlanMetadata),
            ("rustev.extraction.field.origin", Enum),
            ("rustev.extraction.field.reason", Enum),
            ("rustev.extraction.field.rejected", Number),
            ("rustev.extraction.request_outcome", Enum),
            ("rustev.extraction.request_reason", Enum),
            ("rustev.ranking.comparisons", Number),
            ("rustev.ranking.count.dropped", Number),
            ("rustev.ranking.count.pool", Number),
            ("rustev.ranking.count.ranked", Number),
            ("rustev.ranking.count.unranked", Number),
            ("rustev.ranking.cyclic_triples", Number),
            ("rustev.ranking.inconsistent_pairs", Number),
            ("rustev.ranking.mode", Enum),
            ("rustev.ranking.partial", Enum),
            ("rustev.ranking.score_disagreements", Number),
            ("rustev.screening.count.blocked", Number),
            ("rustev.screening.count.empty", Number),
            ("rustev.screening.count.pass", Number),
            ("rustev.screening.count.unavailable", Number),
            ("rustev.screening.entry", PlanMetadata),
            ("rustev.screening.result.consequence", Enum),
            ("rustev.screening.result.field", PlanMetadata),
            ("rustev.screening.result.verdict", Enum),
            ("rustev.selection.backfill", Enum),
            ("rustev.selection.count.backfill", Number),
            ("rustev.selection.count.model", Number),
            ("rustev.selection.k", Number),
            ("rustev.selection.model", Enum),
            ("rustev.selection.shortfall", Number),
            ("rustev.widen.tier.duplicates", Number),
            ("rustev.widen.tier.items_received", Number),
            ("rustev.widen.tier.operation", PlanMetadata),
            ("rustev.widen.tier.outcome", Enum),
            ("rustev.widen.tier.pages", Number),
            ("rustev.widen.tier.relaxation", Number),
            ("rustev.widen.tier.source", PlanMetadata),
            ("rustev.widen.tier.tier", PlanMetadata),
            ("rustev.widen.tier.unique_items_added", Number),
        ]
        .map(|(n, c)| (n.to_string(), c))
        .to_vec(),
    );
    for e in [
        trace_fields::event::SCREENING_RESULT,
        trace_fields::event::EXTRACTION_FIELD,
        trace_fields::event::WIDEN_TIER,
        trace_fields::event::ACQUISITION_ATTEMPT,
    ] {
        assert!(trace_fields::event::ALL.contains(&e));
    }
}

/// 3.3.2: among mixed lineage the more restrictive class wins, in the stated
/// order, whatever order the inputs come in.
#[test]
fn mixed_lineage_takes_the_first_class_of_the_stated_order() {
    use ProvenanceClass::*;
    let order = [
        AttributedClaim,
        ThirdParty,
        UserSupplied,
        ModelDerived,
        AuthenticatedAppField,
        SystemOfRecord,
    ];
    for (i, strict) in order.iter().enumerate() {
        for other in &order[i..] {
            let want = FieldClass::from(*strict);
            assert_eq!(lineage_class(false, [*strict, *other]), want, "{other:?}");
            assert_eq!(lineage_class(false, [*other, *strict]), want, "{other:?}");
        }
    }
}

/// 3.3 and 3.5: the catalogue's text, third-party and identifying fields are
/// in the classes the default policy withholds or digests.
#[test]
fn catalogue_fields_that_can_carry_text_or_identity_have_their_class() {
    use FieldClass::*;
    for (class, names) in [
        (
            FreeTextDetail,
            &[
                "rustev.transition.reason",
                "rustev.attempt.failure_detail",
                "rustev.exchange.member_detail",
                "rustev.outcome.unresolved_detail",
            ][..],
        ),
        (
            ThirdParty,
            &[
                "rustev.exchange.retry_after",
                "rustev.exchange.extra.anything",
            ],
        ),
        (
            ContentDigest,
            &[
                "rustev.exchange.request_digest",
                "rustev.exchange.response_digest",
                "rustev.snapshot.id",
            ],
        ),
        (
            Id,
            &[
                "rustev.decision.id",
                "rustev.attempt.id",
                "rustev.step.instance",
                "rustev.input.source",
                "rustev.position.candidate",
                "rustev.excluded.candidate",
                "rustev.batch.id",
            ],
        ),
        (
            ModelIdentity,
            &["gen_ai.request.model", "rustev.exchange.route"],
        ),
    ] {
        for name in names {
            assert_eq!(
                trace_fields::lookup(name).map(|e| e.rule),
                Some(trace_fields::ClassRule::Class(class)),
                "{name}"
            );
        }
    }
}

/// 3.10.1: a parent id is a span id, and only the decision span carries the
/// resource.
#[test]
fn a_line_with_a_bad_parent_or_a_misplaced_resource_is_refused() {
    let refused = |l: &TraceLine, what: &str| {
        assert_eq!(
            l.to_line(),
            Err(TraceLineError::Invalid { what: what.into() })
        );
    };
    for parent in [
        "",
        "b7ad6b716920333",
        "B7AD6B7169203331",
        "0000000000000000",
    ] {
        let mut l = root();
        l.parent_span_id = Some(parent.into());
        refused(&l, "parent_span_id");
    }
    let mut l = root();
    l.parent_span_id = Some("00f067aa0ba902b7".into());
    l.to_line().unwrap();
    l.name = span::STEP.into();
    refused(&l, "resource");
    l.resource = None;
    l.to_line().unwrap();
}
