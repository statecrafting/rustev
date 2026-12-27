#![cfg(feature = "parameterized")]

//! Synthetic spec 034 edges: declaration limits, value bounds, base profiles,
//! recorded instantiations and the parameters of a refused `limits`.
mod common;
use common::*;
use rustev_contract::{
    parameter::ParameterDecl,
    plan::{ParameterSource, Plan, ProfileChain},
};
use rustev_core::{
    Compiled, LoadError, compile_profiled,
    instantiate::{InstantiationCode as C, *},
};
use serde_json::{Value, json};

fn template() -> Value {
    serde_json::from_str(include_str!("golden/parameterized.template.json")).unwrap()
}
fn profile(name: &str, extends: &str) -> Value {
    json!({"schema":"rustev.profile/1","profile":name,"version":"1.0.0",
        "definition":{"name":"parameterized","version":">=2.0.0 <3.0.0"},
        "extends":extends,"values":{}})
}
fn bytes(v: &Value) -> Vec<u8> {
    rustev_contract::canonical::canonical_bytes(v).unwrap()
}
fn compiled(t: &Value, p: &Value, bases: &[Value]) -> Result<Compiled, ProfiledRefusal> {
    let bases: Vec<_> = bases.iter().map(bytes).collect();
    compile_profiled(
        &[&bytes(t)],
        Some(&bytes(p)),
        &bases.iter().map(Vec::as_slice).collect::<Vec<_>>(),
        Some("interactive"),
        None,
        &descriptors(),
        &[],
    )
}
#[track_caller]
fn refused(r: Result<Compiled, ProfiledRefusal>) -> InstantiationRefusal {
    match r.unwrap_err() {
        ProfiledRefusal::Instantiate(e) => e,
        e => panic!("{e}"),
    }
}

/// Whether a template with `parameters`, and `refer` for its reference
/// sites, passes the declaration stage.
fn admitted(parameters: Vec<Value>, refer: impl Fn(&mut Value)) -> bool {
    let mut t: Value = template();
    t["parameters"] = json!([]);
    t.as_object_mut().unwrap().remove("variants");
    let step = t["steps"][0].as_object_mut().unwrap();
    step.remove("enabled");
    step.remove("only_in");
    t["steps"][0]["body"]["exact"]["args"]["unit_ms"] = json!(1000);
    t["limits"]["max_semantic_requests"] = json!(10);
    t["policy"]["rules"] = json!([{"id":"always","when":"always",
        "then":{"propose":{"action":"synthetic","params":[]}}}]);
    t["parameters"] = json!(parameters);
    refer(&mut t);
    let t = parse_template(&bytes(&t)).unwrap_or_else(|e| panic!("{e}"));
    match check_declarations(&t) {
        Ok(_) => true,
        Err(e) => {
            assert_eq!((e.stage, e.code), (2, C::InvalidParameterization), "{e}");
            false
        }
    }
}
fn free(name: &str, ty: Value) -> Value {
    json!({"name":name,"type":ty,"lock":"free","bounds":"none","default":"none"})
}
fn bounded(ty: Value, bounds: Value) -> Value {
    json!({"name":"p","type":ty,"lock":"bounded","bounds":bounds,"default":"none"})
}
fn fixed(ty: Value, value: Value) -> Value {
    json!({"name":"p","type":ty,"lock":"fixed","bounds":"none","default":{"value":value}})
}

#[test]
fn parameter_and_site_counts_have_admitted_neighbours() {
    let text = || json!({"text":{"max_bytes":1}});
    for (count, ok) in [(256, true), (257, false)] {
        let all = (0..count).map(|i| free(&format!("p{i}"), text())).collect();
        assert_eq!(admitted(all, |_| ()), ok, "{count} parameters");
    }
    for (count, ok) in [(4096, true), (4097, false)] {
        // Over two rules, since one list holds at most 4096 members.
        let refer = |t: &mut Value| {
            let rule = t["policy"]["rules"][0].clone();
            t["policy"]["rules"] = json!([rule.clone(), rule]);
            t["policy"]["rules"][1]["id"] = json!("other");
            for (rule, sites) in [(0, 0..2048), (1, 2048..count)] {
                t["policy"]["rules"][rule]["then"]["propose"]["params"] = sites
                    .map(|i| json!({"name":format!("a{i}"),"value":{"param":"p"}}))
                    .collect();
            }
        };
        assert_eq!(
            admitted(vec![free("p", text())], refer),
            ok,
            "{count} sites"
        );
    }
}

#[test]
fn type_limits_have_admitted_neighbours() {
    let text = |n: usize| json!({"text":{"max_bytes":n}});
    let options = |n: usize| {
        let all: Vec<_> = (0..n).map(|i| format!("o{i}")).collect();
        json!({"enum":{"options":all}})
    };
    let record = |n: usize| {
        let all: Vec<_> = (0..n)
            .map(|i| json!({"name":format!("f{i}"),"type":"bool"}))
            .collect();
        json!({"record":{"fields":all}})
    };
    for (ty, ok) in [
        (text(0), false),
        (text(1), true),
        (text(65_536), true),
        (text(65_537), false),
        (options(0), false),
        (options(256), true),
        (options(257), false),
        (record(0), false),
        (record(64), true),
        (record(65), false),
        // A limit holds inside another type too.
        (json!({"list":{"item":text(65_536),"max_items":1}}), true),
        (json!({"list":{"item":text(65_537),"max_items":1}}), false),
    ] {
        assert_eq!(admitted(vec![free("p", ty.clone())], |_| ()), ok, "{ty}");
    }
}

fn list_type() -> Value {
    json!({"list":{"item":"integer","max_items":4}})
}
fn set_type() -> Value {
    json!({"set":{"item":{"enum":{"options":["a","b","c","d"]}},"max_items":3}})
}
fn list_bounds(min: usize, max: usize) -> Value {
    json!({"list":{"item":"none","min_items":min,"max_items":max,"unique_items":false}})
}
fn set_bounds(min: usize, max: usize, include: &[&str]) -> Value {
    json!({"set":{"min_items":min,"max_items":max,"must_include":include}})
}

#[test]
fn a_bounds_form_fits_its_type() {
    let record =
        json!({"record":{"fields":[{"name":"x","type":"integer"},{"name":"y","type":"integer"}]}});
    let fields = |names: &[&str]| {
        let all: Vec<_> = names
            .iter()
            .map(|n| json!({"name":n,"bounds":{"range":[0,1]}}))
            .collect();
        json!({"record":{"fields":all}})
    };
    for (ty, bounds, ok) in [
        (list_type(), list_bounds(0, 4), true),
        (list_type(), list_bounds(2, 2), true),
        (list_type(), list_bounds(0, 5), false),
        (list_type(), list_bounds(3, 2), false),
        (list_type(), set_bounds(0, 2, &[]), false),
        (set_type(), set_bounds(0, 3, &[]), true),
        (set_type(), set_bounds(0, 4, &[]), false),
        (set_type(), set_bounds(3, 2, &[]), false),
        (set_type(), set_bounds(0, 2, &["a", "b"]), true),
        (set_type(), set_bounds(0, 1, &["a", "b"]), false),
        (set_type(), set_bounds(0, 2, &["unknown"]), false),
        (set_type(), list_bounds(0, 2), false),
        (record.clone(), fields(&["x", "y"]), true),
        (record.clone(), fields(&["y", "x"]), false),
        (record, fields(&["x"]), false),
        (json!("integer"), json!({"range":[1,1]}), true),
        (json!("integer"), json!({"range":[2,1]}), false),
        (json!("integer"), json!({"range":["1","2"]}), false),
        (json!("integer"), json!({"one_of":[1]}), false),
    ] {
        assert_eq!(
            admitted(vec![bounded(ty.clone(), bounds.clone())], |_| ()),
            ok,
            "{ty} {bounds}"
        );
    }
}

#[test]
fn item_counts_are_inclusive() {
    let declaration =
        |ty, bounds| -> ParameterDecl { serde_json::from_value(bounded(ty, bounds)).unwrap() };
    let list = declaration(list_type(), list_bounds(2, 3));
    let set = declaration(set_type(), set_bounds(1, 2, &[]));
    for (d, value, violated) in [
        (&list, json!([1]), Some("min_items")),
        (&list, json!([1, 1]), None),
        (&list, json!([1, 1, 1]), None),
        (&list, json!([1, 1, 1, 1]), Some("max_items")),
        (&set, json!([]), Some("min_items")),
        (&set, json!(["a"]), None),
        (&set, json!(["a", "b"]), None),
        (&set, json!(["a", "b", "c"]), Some("max_items")),
    ] {
        let checked = check_value(d, &value).unwrap();
        match (check_bounds(d, &checked), violated) {
            (Ok(()), None) => {}
            (Err(ValueError::OutOfBounds(e)), Some(name)) => {
                assert!(e.starts_with(&format!("bounds.{name}: ")), "{value}: {e}");
            }
            (other, _) => panic!("{value}: {other:?}"),
        }
    }
}

#[test]
fn a_numeric_site_admits_only_declarations_whose_every_value_fits() {
    const TOLERANCE: &str = "/limits/distribution_tolerance";
    const REQUESTS: &str = "/limits/max_semantic_requests";
    const DEADLINE: &str = "/limits/deadline_ms";
    const THRESHOLD: &str = "/policy/rules/0/when/mass_at_least/threshold";
    let range = |ty: &str, a: Value, b: Value| bounded(json!(ty), json!({"range":[a, b]}));
    let decimals = |a: &str, b: &str| range("decimal", json!(a), json!(b));
    for (site, declaration, ok) in [
        (TOLERANCE, decimals("0.000001", "0.1"), true),
        (TOLERANCE, decimals("0", "0.1"), false),
        (TOLERANCE, decimals("0.01", "0.11"), false),
        (TOLERANCE, fixed(json!("decimal"), json!("0.1")), true),
        (TOLERANCE, fixed(json!("decimal"), json!("0")), false),
        (TOLERANCE, free("p", json!("decimal")), false),
        (THRESHOLD, decimals("0", "1"), true),
        (THRESHOLD, decimals("-0.1", "1"), false),
        (THRESHOLD, decimals("0", "1.1"), false),
        (THRESHOLD, range("integer", json!(0), json!(1)), false),
        (REQUESTS, fixed(json!("integer"), json!(0)), true),
        (REQUESTS, fixed(json!("integer"), json!(-1)), false),
        (REQUESTS, range("integer", json!(0), json!(9)), true),
        (REQUESTS, range("integer", json!(-1), json!(9)), false),
        (REQUESTS, range("duration_ms", json!(0), json!(9)), false),
        (DEADLINE, range("integer", json!(0), json!(9)), true),
        (DEADLINE, range("duration_ms", json!(0), json!(9)), true),
        (DEADLINE, free("p", json!("duration_ms")), true),
        (DEADLINE, free("p", json!("integer")), false),
    ] {
        let refer = |t: &mut Value| {
            t["policy"]["rules"][0]["when"] = json!({"mass_at_least":{"step":"score","option":"a",
                "threshold":"0.5","uncalibrated_threshold":{"declared":{"reason":"synthetic"}}}});
            *t.pointer_mut(site).unwrap() = json!({"param":"p"});
        };
        assert_eq!(
            admitted(vec![declaration.clone()], refer),
            ok,
            "{site} {declaration}"
        );
    }
}

#[test]
fn at_most_64_base_profiles_are_supplied() {
    let t = template();
    let bases: Vec<_> = (0..65).map(|i| profile(&format!("b{i}"), "none")).collect();
    let leaf = profile("leaf", "b0@1.0.0");
    assert!(compiled(&t, &leaf, &bases[..64]).is_ok());
    let e = refused(compiled(&t, &leaf, &bases));
    assert_eq!((e.stage, e.code), (3, C::InvalidProfile), "{e}");
    assert_eq!(e.subject, "profile:leaf@1.0.0");
}

#[test]
fn a_base_profile_admits_the_definition_by_name() {
    let t = template();
    let leaf = profile("leaf", "base@1.0.0");
    let mut base = profile("base", "none");
    assert!(compiled(&t, &leaf, std::slice::from_ref(&base)).is_ok());
    base["definition"]["name"] = json!("other");
    let e = refused(compiled(&t, &leaf, &[base]));
    assert_eq!(e.code, C::DefinitionUnsatisfied, "{e}");
    assert_eq!(e.subject, "profile:base@1.0.0");
}

#[test]
fn a_refused_limit_names_the_parameters_of_limits() {
    let t = template();
    let mut p = profile("leaf", "none");
    p["values"]["requests"] = json!(1);
    assert!(compiled(&t, &p, &[]).is_ok());
    let mut t = t;
    t["parameters"][3]["bounds"] = json!({"range":[0, 100]});
    p["values"]["requests"] = json!(0);
    match compiled(&t, &p, &[]).unwrap_err() {
        ProfiledRefusal::Compile {
            refusal,
            parameters,
        } => {
            assert_eq!(refusal.subject, "limits", "{refusal}");
            assert_eq!(parameters, ["requests"]);
        }
        e => panic!("{e}"),
    }
}

/// Why loading `plan` is refused.
#[track_caller]
fn mismatch(plan: &Plan) -> String {
    match Compiled::load_checked(plan, &descriptors(), &[]) {
        Err(LoadError::PlanMismatch { refusal: Some(r) }) => r.detail,
        other => panic!("expected an explained mismatch: {other:?}"),
    }
}

#[test]
fn a_recorded_value_is_checked_against_its_declaration() {
    // Each plan is compiled from another declaration, so that its record and
    // its definition agree; only the declaration it then names differs.
    let t = template();
    let p = profile("leaf", "none");
    let named = compiled(&t, &p, &[]).unwrap().plan.instantiation.unwrap();
    let swapped = |other: &Value, p: &Value| {
        let mut plan = compiled(other, p, &[]).unwrap().plan;
        let record = plan.instantiation.as_mut().unwrap();
        record.template = named.template.clone();
        record.template_id = named.template_id.clone();
        plan
    };
    let same = swapped(&t, &p);
    assert!(Compiled::load_checked(&same, &descriptors(), &[]).is_ok());
    for (index, default) in [(4, json!(2000)), (3, json!(11)), (0, json!(3))] {
        let mut other = t.clone();
        other["parameters"][index]["default"]["value"] = default;
        let detail = mismatch(&swapped(&other, &p));
        assert!(detail.contains("value differs from default"), "{detail}");
    }
    let mut wider = t.clone();
    wider["parameters"][3]["bounds"] = json!({"range":[1, 101]});
    let mut q = p.clone();
    q["values"]["requests"] = json!(100);
    let edge = swapped(&wider, &q);
    assert!(Compiled::load_checked(&edge, &descriptors(), &[]).is_ok());
    q["values"]["requests"] = json!(101);
    let detail = mismatch(&swapped(&wider, &q));
    assert!(detail.contains("bounds.range"), "{detail}");
}

#[test]
fn a_recorded_profile_chain_is_checked() {
    let mut leaf = profile("leaf", "base@1.0.0");
    leaf["values"]["cutoff"] = json!(2);
    let plan = compiled(&template(), &leaf, &[profile("base", "none")])
        .unwrap()
        .plan;
    assert!(Compiled::load_checked(&plan, &descriptors(), &[]).is_ok());
    let ProfileChain::Chain(chain) = &plan.instantiation.as_ref().unwrap().profile else {
        panic!("a chain")
    };
    assert_eq!(chain.len(), 2);
    let changed = |edit: &dyn Fn(&mut Vec<_>)| {
        let mut plan = plan.clone();
        let mut chain = chain.clone();
        edit(&mut chain);
        plan.instantiation.as_mut().unwrap().profile = ProfileChain::Chain(chain);
        plan
    };
    let longer = |n: usize| {
        changed(&move |c| {
            for i in c.len()..n {
                let mut entry = c[0].clone();
                entry.profile = format!("b{i}");
                c.push(entry);
            }
        })
    };
    assert!(Compiled::load_checked(&longer(8), &descriptors(), &[]).is_ok());
    for (plan, expected) in [
        (longer(9), "chain length"),
        (changed(&|c| c.clear()), "chain length"),
        (changed(&|c| c[0] = c[1].clone()), "chain identity"),
        (
            changed(&|c| c[0].profile = "Not a name".into()),
            "chain identity",
        ),
        (changed(&|c| c[0].version = "1".into()), "chain identity"),
        (changed(&|c| c.truncate(1)), "unknown source profile"),
        (
            changed(&|c| c[1].version = "1.0.1".into()),
            "unknown source profile",
        ),
    ] {
        let detail = mismatch(&plan);
        assert!(detail.contains(expected), "{expected}: {detail}");
    }
    let mut other = plan.clone();
    other.instantiation.as_mut().unwrap().parameters[0].source =
        ParameterSource::Profile("other@1.0.0".into());
    let detail = mismatch(&other);
    assert!(detail.contains("unknown source profile"), "{detail}");
}
