//! Spec 040, 3.7, 3.10 and 3.11: which recorded member a difference, a
//! descriptor, a pool or a tie is explained by. Synthetic records.
mod common;
mod explain_support;
use common::{WALL, embedded, scope, wall};
use explain_support::{
    PARAMS, answer, check, excluded, fact, order, record, record_value, records, retained_bundle,
    support, value,
};
use rustev_contract::{
    Document, Identified, canonical::record_canonical_bytes, definition::ProvenanceClass,
    explanation::*, judgment::Derivation, run::RunRecord,
};
use rustev_eval::{
    explain::{Evidence, ExplainOptions, explain_diff},
    resolve::NoExternal,
};
use serde_json::{Value, json};

const JUDGMENT: &str = "/core/recorded/judgment";

/// `run` with `edit` applied to its JSON form.
fn edited(run: &RunRecord, edit: impl FnOnce(&mut Value)) -> RunRecord {
    let mut v = serde_json::from_slice(&run.record_canonical().unwrap()).unwrap();
    edit(&mut v);
    RunRecord::parse(&record_canonical_bytes(&v).unwrap()).unwrap()
}
/// The one difference between the two records: its subject, and its reason.
#[track_caller]
fn only(a: &RunRecord, b: &RunRecord) -> (String, Divergence) {
    let e = records(a, b, None, &ExplainOptions::default());
    let Answer::Diff(DiffAnswer::Diverged {
        first, why, total, ..
    }) = &e.answer
    else {
        panic!("{:?}", e.answer)
    };
    assert_eq!(*total, 1, "{:?}", e.facts);
    let f = e.facts.iter().find(|f| f.id == first.0).unwrap();
    (f.value["subject"].as_str().unwrap().into(), *why)
}

#[tokio::test]
async fn a_changed_member_has_its_own_reason() {
    let r = support(false).await;
    let topic = |v: &Value, list: &str| {
        v.pointer(list)
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .position(|s| s["step"] == "topic")
            .unwrap()
    };
    let unresolved = json!({"unresolved":{"missing_evidence":{"fields":["ticket.message"]}}});
    type Edit = Box<dyn Fn(&mut Value)>;
    let table: Vec<(Edit, &str, Divergence)> = vec![
        (
            Box::new(|v| {
                let other = json!(format!("sha256:{}", "e".repeat(64)));
                v["core"]["recorded"]["snapshot_id"] = other.clone();
                v["core"]["recorded"]["judgment"]["snapshot_id"] = other;
            }),
            "snapshot_id",
            Divergence::SnapshotChanged,
        ),
        (
            Box::new(|v| {
                let later = json!(
                    v["core"]["recorded"]["evaluation_time_ms"]
                        .as_i64()
                        .unwrap()
                        + 1
                );
                v["core"]["recorded"]["evaluation_time_ms"] = later.clone();
                v["core"]["recorded"]["judgment"]["evaluation_time_ms"] = later;
            }),
            "evaluation_time_ms",
            Divergence::EvaluationTimeChanged,
        ),
        (
            Box::new(move |v| {
                let i = topic(v, "/requests");
                v["requests"][i]["result"] = json!("not_supplied");
            }),
            "step:topic#",
            Divergence::RequestResultChanged,
        ),
        (
            Box::new(move |v| {
                let i = topic(v, "/core/recorded/steps");
                v["core"]["recorded"]["steps"][i]["status"] = unresolved.clone();
            }),
            "step:topic#",
            Divergence::StepChanged,
        ),
        (
            Box::new(|v| {
                v["core"]["recorded"]["judgment"]["outcome"] =
                    json!({"escalate":{"reason":"synthetic"}});
            }),
            "judgment",
            Divergence::OutcomeChanged,
        ),
    ];
    for (edit, subject, why) in table {
        let b = edited(&r.run, edit);
        assert_eq!(only(&r.run, &b), (subject.to_owned(), why));
    }
}

#[tokio::test]
async fn every_member_of_a_judgment_is_compared() {
    let r = support(false).await;
    for member in ["outcome", "derivation", "lineage", "notices", "trace"] {
        let b = edited(&r.run, |v| {
            let j = v.pointer_mut(JUDGMENT).unwrap();
            j[member] = match member {
                "outcome" => json!({"escalate":{"reason":"synthetic"}}),
                "derivation" => {
                    let other = ["mixed-derived", "model-derived"];
                    json!(other[usize::from(j[member] == other[0])])
                }
                "lineage" => json!({"inputs":["synthetic"],"steps":[]}),
                "notices" => json!([{"kind":"truncation","subject":"limits",
                    "reason":"synthetic","action":null}]),
                _ => json!(["rule:synthetic"]),
            };
        });
        let e = records(&r.run, &b, None, &ExplainOptions::default());
        let path = format!("a.record:{JUDGMENT}/{member}");
        assert_eq!(
            only(&r.run, &b),
            ("judgment".into(), Divergence::OutcomeChanged),
            "{member}"
        );
        assert!(
            fact(&e, Claim::Difference)
                .cites
                .iter()
                .any(|c| c.as_str() == path),
            "{path}"
        );
    }
}

#[tokio::test]
async fn an_attempt_names_the_descriptor_of_its_own_target() {
    let r = support(true).await;
    let plan = serde_json::to_value(r.fixture.plan()).unwrap();
    let step = plan["steps"]
        .as_array()
        .unwrap()
        .iter()
        .position(|s| s["id"] == "topic")
        .unwrap();
    let paths = [
        format!("/steps/{step}/detail/semantic/descriptor"),
        "/execution/declared/fallbacks/0/descriptor".to_owned(),
    ];
    let of = |target: usize| plan.pointer(&paths[target]).unwrap();
    assert_ne!(of(0), of(1));
    let e = record(&r, true, Query::Models, None);
    for (target, path) in paths.iter().enumerate() {
        let attempts: Vec<_> = e
            .facts
            .iter()
            .filter(|f| {
                f.claim == Claim::Attempt
                    && f.value["target"] == target
                    && f.value["attempt_id"].as_str().unwrap().contains("/topic/")
            })
            .collect();
        assert!(!attempts.is_empty(), "target {target}");
        for f in attempts {
            assert_eq!(&f.value["descriptor"], of(target));
            let cite = format!("plan:{path}");
            assert!(f.cites.iter().any(|c| c.as_str() == cite), "{cite}");
        }
    }
}

#[tokio::test]
async fn a_pool_is_derived_as_its_snapshot_entry_is() {
    for (provenance, class) in [
        (None, Derivation::ExactDerived),
        (
            Some(ProvenanceClass::ModelDerived),
            Derivation::MixedDerived,
        ),
    ] {
        let mut r = explain_support::lodging().await;
        if let Some(p) = provenance {
            // The same run over the edited snapshot's identity.
            r.snapshot
                .entries
                .iter_mut()
                .find(|e| e.field == "inventory.candidates")
                .unwrap()
                .provenance = p;
            let id = json!(r.snapshot.id().unwrap());
            r.run = edited(&r.run, |v| {
                v["core"]["recorded"]["snapshot_id"] = id.clone();
                v["core"]["recorded"]["judgment"]["snapshot_id"] = id;
            });
        }
        let e = retained_bundle(&r, excluded("absent"), None);
        let f = fact(&e, Claim::Pool);
        assert_eq!(f.value, json!({"in_pool":false}));
        assert_eq!(f.derivation.as_ref().unwrap().class, class);
    }
}

#[tokio::test]
async fn positions_against_a_tie_disagree_with_the_tie_break() {
    let r = explain_support::lodging().await;
    let mut v = value(&r);
    let entries = v
        .pointer_mut(&format!("{PARAMS}/ranking/ranking/entries"))
        .and_then(Value::as_array_mut)
        .unwrap();
    let at =
        |id: &str, entries: &[Value]| entries.iter().position(|e| e["candidate"] == id).unwrap();
    let (one, two) = (at("c-1", entries), at("c-2", entries));
    entries[one]["score"] = entries[two]["score"].clone();
    // By byte order c-1 comes first; the record places c-2 before it.
    entries[one]["position"] = json!(2);
    entries[two]["position"] = json!(1);
    let e = record_value(&r, &v, true, order("c-1", "c-2"), None);
    let s = &answer(&e)["scopes"][0];
    assert_eq!(s["first"], "c-2");
    assert_eq!(s["by"], "position");
    assert_eq!(s["consistent"], false);
    assert_eq!(s["disagrees_with"], "tie_break");
}

#[tokio::test]
async fn outputs_of_different_backends_are_a_changed_backend() {
    let r = support(false).await;
    let step = r.run.requests[0].step.clone();
    let subject = format!("step:{step}#{}", r.run.requests[0].instance.join(","));
    let bytes = embedded(&r).record_canonical().unwrap();
    let scope = scope();
    let bundle = Evidence::Bundle {
        bundle: &bytes,
        scope: &scope,
        now_ms: wall(WALL + 1),
        resolver: &NoExternal,
    };
    for (backend, changed) in [(None, false), (Some("different-backend"), true)] {
        let run = edited(&r.run, |v| {
            if let Some(b) = backend {
                let attempts = v["requests"][0]["attempts"].as_array_mut().unwrap();
                attempts.last_mut().unwrap()["backend_id"] = json!(b);
            }
        });
        let bytes = run.record_canonical().unwrap();
        let side = Evidence::Record {
            record: &bytes,
            plan: None,
        };
        let e = explain_diff(&side, &bundle, &ExplainOptions::default()).unwrap();
        check(&e, [&side, &bundle]);
        let not_compared = e
            .facts
            .iter()
            .any(|f| f.claim == Claim::OutputNotCompared && f.value["subject"] == subject);
        assert_eq!(not_compared, !changed);
        let why = match &e.answer {
            Answer::Diff(DiffAnswer::Diverged { why, .. }) => Some(*why),
            _ => None,
        };
        assert_eq!(why, changed.then_some(Divergence::BackendChanged));
    }
}
