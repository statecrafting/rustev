//! Spec 028, 3.5 and section 5: the projection's rows beyond the goldens:
//! timing, status, unregistered plans, records it does not know, event
//! and value bounds, and canaries in default-deny fields. SYNTHETIC only.

mod common;

use std::collections::BTreeMap;

use common::*;
use rustev_contract::execution::FailureClass;
use rustev_contract::judgment::{Notice, NoticeKind, OutValue, Outcome, Unresolved};
use rustev_contract::redaction::{Action, FieldClass, FieldOverride, RedactionPolicy, Redactor};
use rustev_contract::run::{AttemptEnd, CoreEvidence, RunRecord, Termination, Transition};
use rustev_contract::trace::{Mark, SpanKind, SpanStatus, TraceLine, TraceValue};
use rustev_otel::jsonl::{JsonlError, JsonlExporter, encode};
use rustev_otel::{Anchor, AnchorKind, Bindings, ProjectionInput, RootIds, SeededIds, project};

fn default_project(rec: &RunRecord, with_plan: bool) -> rustev_otel::Projected {
    let plan = plan("support");
    project_golden(
        rec,
        with_plan.then_some(&plan),
        &BTreeMap::new(),
        &Bindings::default(),
        RedactionPolicy::default(),
    )
}

fn attr<'a>(l: &'a TraceLine, k: &str) -> Option<&'a TraceValue> {
    l.attributes.get(k).map(|a| &a.v)
}

fn s(v: &str) -> TraceValue {
    TraceValue::Str(v.into())
}

fn evidence(rec: &mut RunRecord) -> &mut rustev_contract::evidence::EvidenceRecord {
    match &mut rec.core {
        CoreEvidence::Recorded(e) => e,
        CoreEvidence::NotProduced => panic!("no evidence"),
    }
}

#[test]
fn the_tree_has_root_steps_attempts_and_policy_last() {
    let p = default_project(&record("support"), true);
    let names: Vec<&str> = p.lines.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names[0], "rustev.decision");
    assert_eq!(*names.last().unwrap(), "rustev.policy");
    let root = &p.lines[0];
    assert!(root.resource.is_some() && root.parent_span_id.is_none());
    for l in &p.lines[1..] {
        assert!(l.resource.is_none());
        assert_eq!(l.trace_id, root.trace_id);
        if l.name == "rustev.attempt" {
            assert_ne!(l.parent_span_id.as_deref(), Some(root.span_id.as_str()));
        } else {
            assert_eq!(l.parent_span_id.as_deref(), Some(root.span_id.as_str()));
        }
    }
    // One step per evidence entry (7) and one attempt per attempt (3).
    assert_eq!(names.iter().filter(|n| **n == "rustev.step").count(), 7);
    assert_eq!(names.iter().filter(|n| **n == "rustev.attempt").count(), 3);
}

#[test]
fn attempts_and_semantic_steps_are_timed_and_the_rest_are_zero_length() {
    let mut rec = record("support");
    rec.timing.queued_ms = 2;
    rec.timing.elapsed_ms = 40;
    for (i, r) in rec.requests.iter_mut().enumerate() {
        for a in &mut r.attempts {
            a.dispatched_ms = 5 + i as u64;
            a.ended_ms = 20 + i as u64;
        }
    }
    let p = default_project(&rec, true);
    let ms = 1_000_000;
    let root = &p.lines[0];
    assert_eq!(root.start_unix_nanos, ANCHOR_NANOS + 2 * ms);
    assert_eq!(root.end_unix_nanos, ANCHOR_NANOS + 40 * ms);
    for l in &p.lines[1..] {
        let not_recorded = attr(l, "rustev.timing") == Some(&s("not_recorded"));
        let exact = attr(l, "rustev.step.kind") == Some(&s("exact"));
        if l.name == "rustev.policy" || exact {
            assert!(not_recorded, "{}", l.name);
            assert_eq!(l.start_unix_nanos, root.end_unix_nanos);
            assert_eq!(l.end_unix_nanos, root.end_unix_nanos);
        } else {
            assert!(!not_recorded);
            assert!(l.end_unix_nanos > l.start_unix_nanos);
        }
    }
    let topic_attempt = p.lines.iter().find(|l| l.name == "rustev.attempt").unwrap();
    assert_eq!(topic_attempt.start_unix_nanos, ANCHOR_NANOS + 5 * ms);
    assert_eq!(topic_attempt.end_unix_nanos, ANCHOR_NANOS + 20 * ms);
    assert_eq!(topic_attempt.kind, SpanKind::Internal);
}

#[test]
fn an_unregistered_plan_exports_unknown_step_kinds() {
    let p = default_project(&record("support"), false);
    for l in p.lines.iter().filter(|l| l.name == "rustev.step") {
        assert_eq!(attr(l, "rustev.step.kind"), Some(&s("unknown")));
        assert!(attr(l, "rustev.step.operator").is_none());
    }
}

#[test]
fn an_unresolved_outcome_is_an_answer_with_its_reason() {
    let mut rec = record("support");
    evidence(&mut rec).judgment.outcome = Outcome::Unresolved(Unresolved::invalid(
        ["ticket.message".to_string()],
        "CANARY-unresolved-detail",
    ));
    let p = default_project(&rec, true);
    let root = &p.lines[0];
    assert_eq!(root.status, SpanStatus::Unset);
    assert_eq!(attr(root, "rustev.outcome"), Some(&s("unresolved")));
    assert_eq!(
        attr(root, "rustev.outcome.unresolved_reason"),
        Some(&s("invalid_input"))
    );
    assert_eq!(
        attr(root, "rustev.outcome.unresolved_fields"),
        Some(&TraceValue::StrArray(vec!["ticket.message".into()]))
    );
    assert!(attr(root, "rustev.outcome.unresolved_detail").is_none());
    assert_eq!(
        p.facts.outcome_unresolved_reason.as_deref(),
        Some("invalid_input")
    );
    let text = String::from_utf8(encode(&p.lines).unwrap()).unwrap();
    assert!(!text.contains("CANARY"));
}

#[test]
fn a_failed_attempt_is_an_error_and_its_detail_is_withheld() {
    let mut rec = record("support");
    let r = &mut rec.requests[0];
    r.attempts[0].end = AttemptEnd::Failed {
        class: FailureClass::Overloaded,
        detail: "CANARY-failure-detail".into(),
    };
    r.transitions.push(Transition::Stop {
        after: 1,
        reason: "CANARY-stop-reason".into(),
    });
    r.transitions.push(Transition::Fallback {
        after: 1,
        class: FailureClass::Overloaded,
        to: 1,
    });
    let p = default_project(&rec, true);
    let a = p.lines.iter().find(|l| l.name == "rustev.attempt").unwrap();
    assert_eq!(a.status, SpanStatus::Error);
    assert_eq!(attr(a, "error.type"), Some(&s("overloaded")));
    assert_eq!(
        attr(a, "rustev.attempt.failure_class"),
        Some(&s("overloaded"))
    );
    assert!(attr(a, "rustev.attempt.failure_detail").is_none());
    let step = p
        .lines
        .iter()
        .find(|l| attr(l, "rustev.step.id") == Some(&s("topic")))
        .unwrap();
    assert_eq!(step.events.len(), 2);
    assert!(!step.events[0].attributes.contains_key("reason"));
    assert_eq!(p.facts.fallbacks, 1);
    let text = String::from_utf8(encode(&p.lines).unwrap()).unwrap();
    assert!(!text.contains("CANARY"), "{text}");
    assert!(text.contains("rustev.transition.reason"));
}

#[test]
fn canaries_in_default_deny_and_digest_slots_never_appear_raw() {
    let mut rec = record("support");
    rec.decision_id = "CANARY-decision".into();
    {
        let ev = evidence(&mut rec);
        if let rustev_contract::evidence::InputStatus::Resolved { source, .. } =
            &mut ev.inputs[0].status
        {
            *source = "CANARY-source".into();
        }
        if let Outcome::Propose { params, .. } = &mut ev.judgment.outcome {
            params.insert(
                "note".into(),
                rustev_contract::judgment::OutValue::Text("CANARY-param".into()),
            );
        }
    }
    let p = default_project(&rec, true);
    let text = String::from_utf8(encode(&p.lines).unwrap()).unwrap();
    assert!(!text.contains("CANARY"), "{text}");
    assert!(text.contains("hmac-sha256:"));
    assert!(text.contains("rustev.outcome.param.note"));
}

#[test]
fn a_record_it_does_not_know_is_projection_unknown() {
    let mut rec = record("support");
    rec.schema = "rustev.run/4".into();
    let redactor = Redactor::new(RedactionPolicy::default(), Some(test_key())).unwrap();
    let none = BTreeMap::new();
    let b = Bindings::default();
    let input = |rec| ProjectionInput {
        record: rec,
        plan: None,
        exchanges: &none,
        bindings: &b,
        anchor: Anchor {
            unix_nanos: ANCHOR_NANOS,
            kind: AnchorKind::Begin,
        },
        root: RootIds {
            trace_id: [1; 16],
            span_id: [2; 8],
            parent_span_id: Some([3; 8]),
        },
        value_bound: 4096,
    };
    let mut ids = SeededIds::new(b"x");
    assert!(project(&input(&rec), &redactor, &mut ids).is_err());
    // A step absent from the registered plan is unknown, not guessed.
    let mut rec = record("support");
    evidence(&mut rec).steps[0].step = "not_in_plan".into();
    let plan = plan("support");
    let mut i = input(&rec);
    i.plan = Some(&plan);
    assert!(project(&i, &redactor, &mut ids).is_err());
    // A host parent and the begin anchor are recorded.
    let rec = record("support");
    let p = project(&input(&rec), &redactor, &mut ids).unwrap();
    assert_eq!(
        p.lines[0].parent_span_id.as_deref(),
        Some("0303030303030303")
    );
    assert_eq!(attr(&p.lines[0], "rustev.time_anchor"), Some(&s("begin")));
}

#[test]
fn a_cancelled_decision_without_evidence_keeps_its_requests() {
    let mut rec = record("support");
    rec.termination = Termination::Cancelled;
    rec.core = CoreEvidence::NotProduced;
    let p = default_project(&rec, true);
    assert_eq!(
        attr(&p.lines[0], "rustev.outcome"),
        Some(&s("not_produced"))
    );
    assert_eq!(
        attr(&p.lines[0], "rustev.termination"),
        Some(&s("cancelled"))
    );
    assert_eq!(
        p.lines.iter().filter(|l| l.name == "rustev.step").count(),
        rec.requests.len()
    );
    assert_eq!(
        p.lines
            .iter()
            .filter(|l| l.name == "rustev.attempt")
            .count(),
        3
    );
}

#[test]
fn events_are_capped_at_128_per_span_and_values_at_the_bound() {
    let mut rec = record("support");
    {
        let ev = evidence(&mut rec);
        ev.judgment.notices = (0..200)
            .map(|i| Notice {
                screening: None,
                kind: NoticeKind::Truncation,
                subject: format!("s{i}"),
                reason: "r".into(),
                action: None,
            })
            .collect();
        if let Outcome::Propose { action, .. } = &mut ev.judgment.outcome {
            *action = "é".repeat(3000);
        }
    }
    let p = default_project(&rec, true);
    let root = &p.lines[0];
    assert_eq!(root.events.len(), 128);
    // 3 inputs and 200 notices.
    assert_eq!(attr(root, "rustev.events_cut"), Some(&TraceValue::Int(75)));
    assert_eq!(p.events_cut, 75);
    let a = &root.attributes["rustev.outcome.action"];
    assert_eq!(a.r, Mark::Truncated);
    assert_eq!(a.v.as_str().unwrap().len(), 4096);
    assert_eq!(p.attributes_cut, 1);
}

#[test]
fn a_field_allowed_by_name_is_exported() {
    let mut p = RedactionPolicy::default();
    p.fields.push(FieldOverride {
        field: "rustev.outcome.param.failed_payments_30d".into(),
        action: Action::Allow,
    });
    let out = project_golden(
        &record("support"),
        None,
        &BTreeMap::new(),
        &Bindings::default(),
        p,
    );
    assert_eq!(
        attr(&out.lines[0], "rustev.outcome.param.failed_payments_30d"),
        Some(&TraceValue::Int(2))
    );
}

#[test]
fn the_jsonl_exporter_appends_privately_and_stops_at_its_bound() {
    let dir = std::env::temp_dir().join(format!("rustev-otel-jsonl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("trace.jsonl");
    let lines = default_project(&record("support"), true).lines;
    let one = encode(&lines).unwrap().len() as u64;
    let x = JsonlExporter::open(&path, one * 2 + 1).unwrap();
    assert_eq!(x.export(&lines).unwrap(), one);
    assert_eq!(x.export(&lines).unwrap(), one);
    assert_eq!(x.export(&lines), Err(JsonlError::FileFull));
    assert_eq!(std::fs::read(&path).unwrap().len() as u64, one * 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // Reopening counts the bytes already there.
    let x = JsonlExporter::open(&path, one * 2 + 1).unwrap();
    assert_eq!(x.export(&lines), Err(JsonlError::FileFull));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn screening_units_survive_missing_core_evidence_and_accept_plan_v3() {
    use rustev_contract::schema;
    use rustev_contract::screening::{
        ScreenCache, ScreenChargedUnits, ScreenRequest, ScreenUnitBasis,
    };

    let mut rec = record("support");
    rec.schema = schema::RUN_V3.into();
    rec.core = CoreEvidence::NotProduced;
    rec.requests[0].screen = Some(ScreenRequest {
        cache: ScreenCache::Miss,
        units: ScreenChargedUnits {
            computed: Some(5),
            reported: Some(2),
            charged: 2,
            basis: ScreenUnitBasis::Reported,
            bound_violation: None,
        },
    });
    let mut p = plan("support");
    p.schema = schema::PLAN_V3.into();
    let projected = project_golden(
        &rec,
        Some(&p),
        &BTreeMap::new(),
        &Bindings::default(),
        RedactionPolicy::default(),
    );
    assert!(projected.facts.screening.is_empty());
    assert_eq!(projected.facts.screening_units, Some(2));
    assert_eq!(
        default_project(&record("support"), true)
            .facts
            .screening_units,
        None
    );
}

/// 3.5: attempts of one request: the retry index counts earlier attempts on
/// the same target, a deadline is an error, a cancelled attempt is not, the
/// step covers them all, and each transition keeps its members.
#[test]
fn retries_fallbacks_and_the_step_window_over_several_attempts() {
    let mut rec = record("support");
    rec.timing.elapsed_ms = 3_000;
    let r = &mut rec.requests[0];
    let first = r.attempts[0].clone();
    r.attempts = [
        (0, 10, 20, AttemptEnd::Deadline),
        (0, 30, 60, AttemptEnd::Cancelled),
        (1, 50, 55, AttemptEnd::Output),
        (0, 56, 57, AttemptEnd::Output),
    ]
    .map(|(target, from, to, end)| {
        let mut a = first.clone();
        (a.target, a.dispatched_ms, a.ended_ms, a.end) = (target, from, to, end);
        a
    })
    .to_vec();
    r.transitions = vec![
        Transition::Retry {
            after: 1,
            class: FailureClass::Transient,
            delay_ms: 7,
        },
        Transition::Fallback {
            after: 2,
            class: FailureClass::Overloaded,
            to: 1,
        },
    ];
    let p = default_project(&rec, true);
    let at = p
        .lines
        .iter()
        .position(|l| l.name == "rustev.attempt")
        .unwrap();
    let attempts = &p.lines[at..at + 4];
    let index: Vec<_> = attempts
        .iter()
        .map(|l| attr(l, "rustev.attempt.retry_index").cloned())
        .collect();
    assert_eq!(index, [0, 1, 0, 2].map(|n| Some(TraceValue::Int(n))));
    assert_eq!(attempts[0].status, SpanStatus::Error);
    assert_eq!(attr(&attempts[0], "error.type"), Some(&s("deadline")));
    for l in &attempts[1..] {
        assert_eq!(l.status, SpanStatus::Unset);
        assert!(attr(l, "error.type").is_none());
    }
    let step = &p.lines[at - 1];
    let ms = 1_000_000;
    assert_eq!(step.start_unix_nanos, ANCHOR_NANOS + 10 * ms);
    assert_eq!(step.end_unix_nanos, ANCHOR_NANOS + 60 * ms);
    let events: Vec<BTreeMap<&str, TraceValue>> = step
        .events
        .iter()
        .map(|e| {
            assert_eq!(e.time_unix_nanos, step.start_unix_nanos);
            e.attributes
                .iter()
                .map(|(k, a)| (k.as_str(), a.v.clone()))
                .collect()
        })
        .collect();
    let int = TraceValue::Int;
    assert_eq!(
        events,
        [
            BTreeMap::from([
                ("kind", s("retry")),
                ("class", s("transient")),
                ("after", int(1)),
                ("delay_ms", int(7))
            ]),
            BTreeMap::from([
                ("kind", s("fallback")),
                ("class", s("overloaded")),
                ("after", int(2)),
                ("to", int(1))
            ]),
        ]
    );
    // Past the 2 000 ms deadline nothing remains, and nothing wraps.
    assert_eq!(
        attr(&p.lines[0], "rustev.deadline.remaining_ms"),
        Some(&int(0))
    );
}

/// 3.5.4: a mapped provider with no exchange record discloses nothing, and
/// an unmapped backend is no GenAI client at all.
#[test]
fn a_mapped_provider_without_an_exchange_record_is_unknown() {
    let rec = record("support");
    for (bindings, mapped) in [(remote_bindings(), true), (Bindings::default(), false)] {
        let p = project_golden(
            &rec,
            None,
            &BTreeMap::new(),
            &bindings,
            RedactionPolicy::default(),
        );
        for l in p.lines.iter().filter(|l| l.name == "rustev.attempt") {
            let genai: Vec<&String> = l
                .attributes
                .keys()
                .filter(|k| k.starts_with("gen_ai."))
                .collect();
            if !mapped {
                assert_eq!(l.kind, SpanKind::Internal);
                assert!(genai.is_empty(), "{genai:?}");
                continue;
            }
            assert_eq!(l.kind, SpanKind::Client);
            assert_eq!(
                attr(l, "gen_ai.provider.name"),
                Some(&s("example-provider"))
            );
            assert_eq!(
                attr(l, "gen_ai.request.model"),
                attr(l, "rustev.attempt.artifact")
            );
            assert_eq!(attr(l, "gen_ai.response.model"), Some(&s("unknown")));
            assert_eq!(attr(l, "rustev.served.disclosure"), Some(&s("unknown")));
            assert!(
                !genai.iter().any(|k| k.starts_with("gen_ai.usage.")),
                "{genai:?}"
            );
        }
    }
}

/// 3.10.2: a line over 64 KiB loses events first, then long strings, and
/// says how much.
#[test]
fn an_oversized_line_is_cut_and_the_cut_is_counted() {
    let mut rec = record("support");
    evidence(&mut rec).judgment.notices = (0..100)
        .map(|_| Notice {
            screening: None,
            kind: NoticeKind::Truncation,
            subject: "s".repeat(4000),
            reason: "r".into(),
            action: None,
        })
        .collect();
    let p = default_project(&rec, true);
    let root = &p.lines[0];
    root.to_line().unwrap();
    let kept = root.events.len();
    assert!(kept > 3 && kept < 20, "{kept}");
    assert_eq!(root.events[0].name, "rustev.input");
    // 3 inputs and 100 notices.
    assert_eq!(p.events_cut, 103 - kept as u64);
    assert_eq!(
        attr(root, "rustev.events_cut"),
        Some(&TraceValue::Int(103 - kept as i64))
    );

    let mut rec = record("support");
    let mut policy = RedactionPolicy::default();
    let Outcome::Propose { params, .. } = &mut evidence(&mut rec).judgment.outcome else {
        panic!()
    };
    for i in 0..20 {
        params.insert(format!("p{i}"), OutValue::Text("x".repeat(4000)));
        policy.fields.push(FieldOverride {
            field: format!("rustev.outcome.param.p{i}"),
            action: Action::Allow,
        });
    }
    let p = project_golden(&rec, None, &BTreeMap::new(), &Bindings::default(), policy);
    let root = &p.lines[0];
    root.to_line().unwrap();
    assert!(root.events.is_empty());
    // 3 inputs and the record's own notice.
    assert_eq!((p.events_cut, p.attributes_cut), (4, 20));
    for i in 0..20 {
        let a = &root.attributes[&format!("rustev.outcome.param.p{i}")];
        assert_eq!((a.v.as_str().unwrap().len(), a.r), (256, Mark::Truncated));
    }
}

/// 3.3.2 and 3.5: a scalar parameter keeps its kind, a composite is its JSON,
/// and only a boolean or an enum is exported without its lineage's class.
#[test]
fn parameters_keep_their_kind_and_filters_are_counted() {
    use rustev_contract::judgment::{Excluded, Filtered, Shortlist};
    let excluded = |ids: &[&str]| -> Vec<Excluded> {
        ids.iter()
            .map(|id| Excluded {
                id: id.to_string(),
                reasons: vec!["rule".into()],
            })
            .collect()
    };
    let values = [
        ("bool", OutValue::Bool(true), TraceValue::Bool(true)),
        ("enum", OutValue::Enum("gold".into()), s("gold")),
        ("integer", OutValue::Integer(-3), TraceValue::Int(-3)),
        (
            "decimal",
            OutValue::Decimal(rustev_contract::Decimal::parse("1.5").unwrap()),
            s("1.5"),
        ),
        (
            "timestamp",
            OutValue::Timestamp(rustev_contract::time::Timestamp::from_ms(9).unwrap()),
            TraceValue::Int(9),
        ),
        (
            "duration",
            OutValue::Duration(rustev_contract::time::DurationMs(8)),
            TraceValue::Int(8),
        ),
        (
            "list",
            OutValue::List(vec![OutValue::Integer(1)]),
            s(r#"{"list":[{"integer":1}]}"#),
        ),
    ];
    let mut rec = record("support");
    let mut allow = RedactionPolicy::default();
    let Outcome::Propose { params, .. } = &mut evidence(&mut rec).judgment.outcome else {
        panic!()
    };
    for (name, value, _) in &values {
        params.insert(name.to_string(), value.clone());
        allow.fields.push(FieldOverride {
            field: format!("rustev.outcome.param.{name}"),
            action: Action::Allow,
        });
    }
    params.insert(
        "filtered".into(),
        OutValue::Filtered(Filtered {
            eligible: vec![],
            excluded: excluded(&["a", "b"]),
            counts: BTreeMap::new(),
        }),
    );
    params.insert(
        "shortlist".into(),
        OutValue::Shortlist(Shortlist {
            ids: vec![],
            truncated: 4,
            excluded: excluded(&["c"]),
        }),
    );
    let of = |policy| project_golden(&rec, None, &BTreeMap::new(), &Bindings::default(), policy);
    let (named, plain) = (of(allow), of(RedactionPolicy::default()));
    for (name, _, want) in &values {
        let field = format!("rustev.outcome.param.{name}");
        assert_eq!(attr(&named.lines[0], &field), Some(want), "{name}");
        let exported = attr(&plain.lines[0], &field).is_some();
        assert_eq!(exported, matches!(*name, "bool" | "enum"), "{name}");
    }
    let policy = plain.lines.last().unwrap();
    assert_eq!(
        attr(policy, "rustev.policy.excluded_count"),
        Some(&TraceValue::Int(3))
    );
    assert_eq!(
        attr(policy, "rustev.policy.truncated"),
        Some(&TraceValue::Int(4))
    );
    assert_eq!(policy.events.len(), 3);
}

// 3.3.2 with 036: an acquired value takes the class of its page.
#[test]
fn acquired_text_and_scores_take_the_class_of_their_page() {
    let digest = format!("sha256:{}", "1".repeat(64));
    let recorded = |provenance: &str, inputs: Vec<String>| {
        let mut rec = record("lodging");
        let ev = evidence(&mut rec);
        ev.acquisitions = Some(vec![
            serde_json::from_value(serde_json::json!({
                "step": "lookup", "kind": "acquire", "outcome": "resolved",
                "stopped_by": "exhausted", "truncated": 0, "request_constructed": false,
                "items": [{"digest": digest, "meta": {"grade": "cached",
                    "provenance": [provenance], "sources": ["catalog"],
                    "as_of_ms": {"ms": 900}, "basis": {"acquired": {"step": "lookup"}}}}],
                "tiers": [{"name": "lookup", "outcome": "ok", "relaxation": 0,
                    "source": "catalog", "operation": "search", "request_constructed": false,
                    "items_received": 1, "unique_items_added": 1, "duplicates": 0,
                    "pages": []}]}))
            .unwrap(),
        ]);
        for i in &mut ev.inputs {
            if let rustev_contract::evidence::InputStatus::Resolved { provenance, .. } =
                &mut i.status
            {
                *provenance = rustev_contract::definition::ProvenanceClass::SystemOfRecord;
            }
        }
        ev.judgment.lineage.inputs = inputs;
        ev.judgment.lineage.steps = vec!["lookup".into()];
        let Outcome::Propose { params, .. } = &mut ev.judgment.outcome else {
            panic!("a proposal")
        };
        params.insert("note".into(), OutValue::Text("SYNTHETIC-PAGE-TEXT".into()));
        params.insert("count".into(), OutValue::Integer(271_828));
        rec
    };
    let input = |rec: &mut RunRecord| evidence(rec).inputs[0].field.clone();
    let field = input(&mut record("lodging"));
    let mut allow = RedactionPolicy::default();
    allow
        .classes
        .insert(FieldClass::SystemOfRecord, Action::Allow);
    for (provenance, inputs, shown) in [
        ("third-party", vec![], false),
        ("third-party", vec![field.clone()], false),
        ("system-of-record", vec![field], true),
    ] {
        let rec = recorded(provenance, inputs);
        let p = project_golden(
            &rec,
            None,
            &BTreeMap::new(),
            &Bindings::default(),
            allow.clone(),
        );
        let text = String::from_utf8(encode(&p.lines).unwrap()).unwrap();
        assert_eq!(text.contains("SYNTHETIC-PAGE-TEXT"), shown, "{provenance}");
        assert_eq!(text.contains("271828"), shown, "{provenance}");
        assert_eq!(
            text.contains(r#""score":{"r":"allow""#),
            shown,
            "{provenance}"
        );
        // Withheld by name, never left out in silence.
        assert!(text.contains("rustev.outcome.param"));
    }
}
