//! Spec 007 3.1.3, 3.1.4 and 3.2: the embedded documents are exactly what
//! the builder and the generator emit, and the definition document is
//! byte-identical to spec 002's golden. `RUSTEV_BLESS=1` rewrites `data/`.

mod common;

use common::*;
use rustev_contract::Document;
use rustev_contract::definition::{
    CalibrationRef, Cond, Definition, RequiredKind, StepBody, UncalibratedThreshold,
};
use rustev_contract::eval_report::DatasetProvenance;
use rustev_contract::snapshot::Snapshot;
use rustev_eval::dataset::DatasetManifest;
use rustev_pkg_support_routing as pkg;

#[test]
fn the_data_documents_are_what_the_generator_emits() {
    let docs = data_documents();
    if std::env::var_os("RUSTEV_BLESS").is_some() {
        for (path, bytes) in &docs {
            let p = data_dir().join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, bytes).unwrap();
        }
        return;
    }
    for (path, bytes) in &docs {
        let committed = std::fs::read(data_dir().join(path))
            .unwrap_or_else(|_| panic!("missing data/{path}; run with RUSTEV_BLESS=1"));
        assert!(
            committed == *bytes,
            "data/{path} differs from the generator"
        );
    }
    let embedded: Vec<(&str, &[u8])> = vec![
        ("support-routing.definition.json", pkg::DEFINITION),
        (
            "support-routing.topic-calibration.json",
            pkg::REFERENCE_TOPIC_CALIBRATION,
        ),
        ("queue.adapter.json", pkg::QUEUE.adapter),
        ("queue.config.json", pkg::QUEUE.config),
        ("queue.dataset.json", pkg::QUEUE.dataset),
        ("priority.adapter.json", pkg::PRIORITY.adapter),
        ("priority.config.json", pkg::PRIORITY.config),
        ("priority.dataset.json", pkg::PRIORITY.dataset),
    ];
    for (path, bytes) in embedded {
        let generated = &docs.iter().find(|(p, _)| p == path).unwrap().1;
        assert!(generated == bytes, "{path} is not the embedded copy");
    }
    let ids: Vec<&str> = CASES.iter().map(|c| c.id).collect();
    assert_eq!(pkg::CASES, &ids[..]);
    for c in &CASES {
        let s = Snapshot::parse(pkg::snapshot(c.id).unwrap()).unwrap();
        assert_eq!(s, snapshot_of(c));
    }
    assert!(pkg::snapshot("sr-unknown").is_none());
}

#[test]
fn the_definition_document_is_spec_002s_golden_byte_for_byte() {
    assert!(
        pkg::DEFINITION == core_golden_definition().as_slice(),
        "the package's definition differs from crates/rustev-core/tests/golden/support-routing.definition.json"
    );
}

#[test]
fn the_builder_and_the_parsed_document_are_one_representation() {
    let built = pkg::definition(&pkg::Params::reference().unwrap()).unwrap();
    let parsed = Definition::parse(pkg::DEFINITION).unwrap();
    assert_eq!(built, parsed);
    assert_eq!(built.canonical().unwrap(), pkg::DEFINITION);
}

#[test]
fn a_changed_threshold_changes_the_definition_bytes() {
    let mut p = pkg::Params::reference().unwrap();
    p.topic_threshold = dec("0.65");
    assert_ne!(
        pkg::definition(&p).unwrap().canonical().unwrap(),
        pkg::DEFINITION
    );
}

/// The three deployment thresholds, each at the one place it is read: the
/// `ambiguous` rule and the two arms of the `urgency` adjustment.
fn thresholds(d: &mut Definition) -> [&mut rustev_contract::decimal::Decimal; 3] {
    let rule = d.policy.rules.iter_mut().find(|r| r.id == "ambiguous");
    let Cond::TopMassBelow { threshold, .. } = &mut rule.unwrap().when else {
        panic!("ambiguous reads no top mass")
    };
    let urgency = d.policy.adjustments.iter_mut().find(|a| a.id == "urgency");
    let Cond::Any(arms) = &mut urgency.unwrap().when else {
        panic!("urgency has no arms")
    };
    let [
        Cond::ExpectationAtLeast { value, .. },
        Cond::MassAtLeast {
            threshold: mass, ..
        },
    ] = &mut arms[..]
    else {
        panic!("urgency reads other values")
    };
    [threshold, value, mass]
}

#[test]
fn each_threshold_reaches_only_its_own_condition() {
    // Spec 007, 3.1.2: the thresholds are what a deployment sets.
    type Pick = fn(&mut pkg::Params) -> &mut rustev_contract::decimal::Decimal;
    let picks: [Pick; 3] = [
        |p| &mut p.topic_threshold,
        |p| &mut p.frustration_expectation,
        |p| &mut p.deadline_threshold,
    ];
    for (i, pick) in picks.into_iter().enumerate() {
        let mut params = pkg::Params::reference().unwrap();
        *pick(&mut params) = dec("0.85");
        let mut expected = pkg::definition(&pkg::Params::reference().unwrap()).unwrap();
        *thresholds(&mut expected)[i] = dec("0.85");
        assert_eq!(pkg::definition(&params).unwrap(), expected, "threshold {i}");
    }
}

#[test]
fn an_uncalibrated_topic_changes_only_how_topic_is_read() {
    // Spec 007, 3.1.2 and spec 016, 3.1: everything else stays fixed.
    let reason = "SYNTHETIC: not calibrated".to_string();
    let uncalibrated = pkg::TopicCalibration::Uncalibrated {
        reason: reason.clone(),
    };
    let mut expected = pkg::definition(&pkg::Params::reference().unwrap()).unwrap();
    let topic = expected.steps.iter_mut().find(|s| s.id == "topic").unwrap();
    let StepBody::Semantic(decl) = &mut topic.body else {
        panic!("topic is not semantic")
    };
    decl.requires = RequiredKind::Distribution;
    decl.calibration = CalibrationRef::None;
    let rule = expected
        .policy
        .rules
        .iter_mut()
        .find(|r| r.id == "ambiguous");
    let Cond::TopMassBelow {
        uncalibrated_threshold,
        ..
    } = &mut rule.unwrap().when
    else {
        panic!("ambiguous reads no top mass")
    };
    *uncalibrated_threshold = UncalibratedThreshold::Declared { reason };
    assert_eq!(
        pkg::definition(&pkg::Params::with_topic(uncalibrated)).unwrap(),
        expected
    );
}

#[test]
fn both_datasets_are_synthetic_with_one_split_membership() {
    let q = DatasetManifest::parse(pkg::QUEUE.dataset).unwrap();
    let p = DatasetManifest::parse(pkg::PRIORITY.dataset).unwrap();
    for d in [&q, &p] {
        assert!(matches!(d.provenance, DatasetProvenance::Synthetic { .. }));
    }
    let key = |d: &DatasetManifest| {
        d.cases
            .iter()
            .map(|c| (c.id.clone(), c.snapshot.clone(), c.split))
            .collect::<Vec<_>>()
    };
    assert_eq!(key(&q), key(&p));
}
