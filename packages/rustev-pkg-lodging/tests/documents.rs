//! Canonical document and identity checks for spec 008 sections 3.5 and 4.1.

mod common;

use common::*;
use rustev_contract::Document;
use rustev_contract::definition::{
    ArtifactPin, BackendReq, BindingChoice, CalibrationRef, Definition, Determinism, StepBody,
};
use rustev_contract::eval_report::DatasetProvenance;
use rustev_contract::ids::{ArtifactId, CalibrationId};
use rustev_contract::snapshot::Snapshot;
use rustev_eval::dataset::DatasetManifest;
use rustev_pkg_lodging as pkg;

#[test]
fn data_documents_are_generated_canonical_documents() {
    let docs = data_documents();
    if std::env::var_os("RUSTEV_BLESS").is_some() {
        for (path, bytes) in docs {
            let target = data_dir().join(path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, bytes).unwrap();
        }
        return;
    }
    for (path, bytes) in &docs {
        assert_eq!(
            std::fs::read(data_dir().join(path)).unwrap(),
            *bytes,
            "data/{path} differs from its generator"
        );
    }
    for case in &CASES {
        assert_eq!(
            Snapshot::parse(pkg::snapshot(case.id).unwrap()).unwrap(),
            snapshot_of(case)
        );
    }
    assert!(pkg::snapshot("unknown").is_none());
}

#[test]
fn the_definition_is_the_core_reference_plan_with_the_price_and_rate_rules() {
    // Spec 008, 3.1: the shape of spec 002's reference plan, except for the
    // budget comparison, the price floor and the budget's rate (3.2), the
    // answer when no candidate is ranked (3.4), and the version.
    let mut own: serde_json::Value = serde_json::from_slice(pkg::DEFINITION).unwrap();
    let mut core: serde_json::Value = serde_json::from_slice(&core_golden_definition()).unwrap();
    let without = |list: &mut serde_json::Value, key: &str, value: &str| {
        let list = list.as_array_mut().unwrap();
        let before = list.len();
        list.retain(|x| x[key] != value);
        assert_eq!(list.len() + 1, before, "{value}");
    };
    without(&mut own["steps"], "id", "budget_rate");
    without(
        &mut own["policy"]["on_unresolved"],
        "target",
        "step:budget_rate",
    );
    fn rules(d: &mut serde_json::Value) -> &mut serde_json::Value {
        let steps = d["steps"].as_array_mut().unwrap();
        let eligible = steps.iter_mut().find(|s| s["id"] == "eligible").unwrap();
        &mut eligible["body"]["exact"]["args"]["rules"]
    }
    without(rules(&mut own), "name", "non_negative_price");
    without(&mut own["policy"]["rules"], "id", "none_ranked");
    assert_eq!(own["version"].take(), pkg::VERSION);
    core["version"].take();
    for d in [&mut own, &mut core] {
        let rules = rules(d).as_array_mut().unwrap();
        let budget = rules.iter_mut().find(|r| r["name"] == "within_budget");
        budget.unwrap()["predicate"].take();
    }
    assert_eq!(own, core);
}

#[test]
fn builder_and_document_are_one_representation() {
    let built = pkg::definition(&pkg::Params::reference()).unwrap();
    let parsed = Definition::parse(pkg::DEFINITION).unwrap();
    assert_eq!(built, parsed);
    assert_eq!(built.canonical().unwrap(), pkg::DEFINITION);
}

#[test]
fn represented_parameter_changes_change_definition_identity() {
    let reference = pkg::Params::reference();
    let baseline = pkg::definition(&reference).unwrap().canonical().unwrap();
    let mut variants = vec![];

    let mut p = reference.clone();
    p.shortlist_size = 4;
    variants.push(p);
    let mut p = reference.clone();
    p.max_semantic_requests = 127;
    variants.push(p);
    let mut p = reference;
    p.preference_weight = dec("0.4");
    p.price_weight = dec("0.3");
    variants.push(p);

    for variant in variants {
        assert_ne!(
            pkg::definition(&variant).unwrap().canonical().unwrap(),
            baseline
        );
    }
}

#[test]
fn each_semantic_parameter_reaches_only_its_own_step() {
    // Spec 008, 3.1 and section 7: a host's backend constraints, binding and
    // calibration reference are in the definition, on the task they name.
    let digest = |c: &str| format!("sha256:{}", c.repeat(64));
    let backend = BackendReq {
        min_determinism: Determinism::Bitwise,
        artifact: ArtifactPin::Pinned(ArtifactId::parse(&digest("b")).unwrap()),
        binding: BindingChoice::Backend("SYNTHETIC-only-this".into()),
    };
    let calibration = CalibrationRef::Id(CalibrationId::parse(&digest("c")).unwrap());
    type Pick = fn(&mut pkg::Params) -> &mut pkg::SemanticParams;
    let tasks: [(&str, Pick); 3] = [
        ("trip_intent", |p| &mut p.intent),
        ("supports_preference", |p| &mut p.preference),
        ("suitability", |p| &mut p.suitability),
    ];
    for (step, pick) in tasks {
        let mut params = pkg::Params::reference();
        pick(&mut params).backend = backend.clone();
        pick(&mut params).calibration = calibration.clone();

        let mut expected = pkg::definition(&pkg::Params::reference()).unwrap();
        let declared = expected.steps.iter_mut().find(|s| s.id == step).unwrap();
        let StepBody::Semantic(decl) = &mut declared.body else {
            panic!("{step} is not semantic")
        };
        decl.backend = backend.clone();
        decl.calibration = calibration.clone();
        assert_eq!(pkg::definition(&params).unwrap(), expected, "{step}");
    }
}

#[test]
fn each_weight_reaches_only_its_own_component() {
    // Spec 008, 3.1: every component weight is a parameter of its own.
    type Pick = fn(&mut pkg::Params) -> &mut rustev_contract::decimal::Decimal;
    let weights: [(&str, Pick); 3] = [
        ("preference", |p| &mut p.preference_weight),
        ("suitability", |p| &mut p.suitability_weight),
        ("price", |p| &mut p.price_weight),
    ];
    for (name, pick) in weights {
        let mut params = pkg::Params::reference();
        *pick(&mut params) = dec("0.9");

        let mut expected = pkg::definition(&pkg::Params::reference()).unwrap();
        let ranking = expected.steps.iter_mut().find(|s| s.id == "ranking");
        let StepBody::Exact(decl) = &mut ranking.unwrap().body else {
            panic!("ranking is not exact")
        };
        let components = decl.args["components"].as_array_mut().unwrap();
        let component = components.iter_mut().find(|c| c["name"] == name).unwrap();
        component["weight"] = "0.9".into();
        assert_eq!(pkg::definition(&params).unwrap(), expected, "{name}");
    }
}

#[test]
fn evaluation_documents_bind_synthetic_mechanics() {
    let manifest = DatasetManifest::parse(pkg::DATASET).unwrap();
    assert!(matches!(
        manifest.provenance,
        DatasetProvenance::Synthetic { .. }
    ));
    assert_eq!(manifest.cases.len(), pkg::CASES.len());
    assert_eq!(pkg::ADAPTER, &data_documents()[1].1);
    assert_eq!(pkg::CONFIG, &data_documents()[2].1);
}
