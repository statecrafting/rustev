//! Spec 006, 3.4: `plan check`, `compile` and `show` on both reference
//! plans, one refusal per category 1 to 12, load diagnostics, and golden
//! stdout. SYNTHETIC inputs only (R-04).

mod common;

use common::*;
use rustev_contract::Document;
use rustev_contract::definition::{
    BindingChoice, CalibrationRef, Cond, Definition, ExactDecl, Fallback, RequiredKind, StepBody,
    StepDecl, UncalibratedThreshold,
};
use rustev_contract::execution::{CostPolicy, Delay, FailureClass};
use rustev_contract::plan::Plan;
use rustev_core::builder::e;
use rustev_core::ops::{Arith, CountWhere, OpArgs};

fn semantic_mut<'a>(
    def: &'a mut Definition,
    id: &str,
) -> &'a mut rustev_contract::definition::SemanticDecl {
    match &mut def.steps.iter_mut().find(|s| s.id == id).unwrap().body {
        StepBody::Semantic(d) => d,
        StepBody::Exact(_)
        | StepBody::Corroborate(_)
        | StepBody::Acquire(_)
        | StepBody::Widen(_)
        | StepBody::Generate(_)
        | StepBody::Extract(_)
        | StepBody::AcceptModelDerived(_)
        | StepBody::Rank(_)
        | StepBody::Select(_) => panic!("{id} is not semantic"),
    }
}

fn exact_step(id: &str, args: OpArgs) -> StepDecl {
    let (op, version) = args.op();
    StepDecl {
        id: id.into(),
        body: StepBody::Exact(ExactDecl {
            op: op.into(),
            version,
            args: args.to_json(),
        }),
    }
}

const SUPPORT_DEPS: [&str; 4] = [
    "--rules",
    "support.rules.json",
    "--calibration",
    "topic.calibration.json",
];

fn with<'a>(head: &[&'a str], tail: &[&'a str]) -> Vec<&'a str> {
    head.iter().chain(tail).copied().collect()
}

#[test]
fn both_reference_plans_check_compile_and_show_with_golden_output() {
    let s = Scratch::new("plan-golden");
    reference_inputs(&s);
    for (task, deps) in [
        ("support", &SUPPORT_DEPS[..]),
        ("lodging", &["--rules", "lodging.rules.json"][..]),
    ] {
        let def = format!("{task}.definition.json");
        let r = s.rustev(&with(&["plan", "check", "--definition", &def], deps));
        let j = r.expect(0, "ok");
        cli_golden(&format!("{task}.check.json"), &r.stdout);

        let out = format!("{task}.plan.json");
        let r = s.rustev(&with(
            &["plan", "compile", "--definition", &def, "--out", &out],
            deps,
        ));
        let c = r.expect(0, "compiled");
        cli_golden(&format!("{task}.compile.json"), &r.stdout);
        assert_eq!(c["plan_id"], j["plan_id"]);
        // The written plan is the canonical document with that identity.
        let plan = Plan::parse(&s.read(&out)).unwrap();
        assert_eq!(plan.canonical().unwrap(), s.read(&out));
        use rustev_contract::Identified;
        assert_eq!(plan.id().unwrap().to_string(), j["plan_id"]);

        let r = s.rustev(&with(&["plan", "show", "--plan", &out], deps));
        let shown = r.expect(0, "ok");
        cli_golden(&format!("{task}.show.json"), &r.stdout);
        assert_eq!(shown["plan_id"], j["plan_id"]);

        // Compile never overwrites.
        let again = s.rustev(&with(
            &["plan", "compile", "--definition", &def, "--out", &out],
            deps,
        ));
        again.expect(3, "io_error");
    }
}

/// The refusal fixtures: one definition (or execution policy) per category.
fn refusal_inputs(s: &Scratch) -> Vec<(u8, Vec<String>)> {
    let (base, cal) = support_definition();
    let mut cases: Vec<(u8, Definition)> = vec![];
    // 2: an unknown operator version.
    let mut d = base.clone();
    if let StepBody::Exact(x) = &mut d.steps[1].body {
        x.version = 2;
    }
    cases.push((2, d));
    // 3: count_where over a text input.
    let mut d = base.clone();
    d.steps[1] = exact_step(
        "failed_payments_30d",
        OpArgs::CountWhere(CountWhere {
            list: "input:ticket.message".into(),
            predicate: e::all(vec![]),
        }),
    );
    cases.push((3, d));
    // 4: a cycle.
    let mut d = base.clone();
    d.steps.push(exact_step(
        "a",
        OpArgs::Arith(Arith {
            expr: e::sub(e::r("step:b"), e::int(1)),
        }),
    ));
    d.steps.push(exact_step(
        "b",
        OpArgs::Arith(Arith {
            expr: e::sub(e::r("step:a"), e::int(1)),
        }),
    ));
    cases.push((4, d));
    // 5: a named backend no program provides.
    let mut d = base.clone();
    semantic_mut(&mut d, "frustration").backend.binding = BindingChoice::Backend("nope".into());
    cases.push((5, d));
    // 6: a mass threshold without a declared uncalibrated reason.
    let mut d = base.clone();
    if let Cond::Any(cs) = &mut d.policy.adjustments[0].when
        && let Cond::MassAtLeast {
            uncalibrated_threshold,
            ..
        } = &mut cs[1]
    {
        *uncalibrated_threshold = UncalibratedThreshold::NotDeclared;
    }
    cases.push((6, d));
    // 7: three requests against a ceiling of two.
    let d = support_routing_builder(&cal)
        .limits(limits(2))
        .build()
        .unwrap();
    cases.push((7, d));
    // 8: the frustration handler removed.
    let mut d = base.clone();
    d.policy
        .on_unresolved
        .retain(|h| h.target != "step:frustration");
    cases.push((8, d));
    // 9: a fallback kind a mass threshold cannot accept.
    let mut d = base.clone();
    semantic_mut(&mut d, "explicit_deadline").fallback = Fallback::Kind {
        requires: RequiredKind::Label,
        reason: "labels only".into(),
    };
    cases.push((9, d));
    // 10: a calibrated probability with no calibration named.
    let mut d = base.clone();
    semantic_mut(&mut d, "topic").calibration = CalibrationRef::None;
    cases.push((10, d));
    // 11: a duplicate step id.
    let mut d = base.clone();
    d.steps[1].id = d.steps[0].id.clone();
    cases.push((11, d));

    let deps: Vec<String> = SUPPORT_DEPS.iter().map(|x| x.to_string()).collect();
    let mut out = vec![];
    // 1: a duplicate key in the definition bytes.
    let text = String::from_utf8(canonical(&base)).unwrap();
    let dup = text.replacen("{\"inputs\":", "{\"name\":\"x\",\"inputs\":", 1);
    s.write("cat-01.definition.json", dup.as_bytes());
    out.push((
        1,
        [
            &["--definition".to_string(), "cat-01.definition.json".into()][..],
            &deps,
        ]
        .concat(),
    ));
    for (c, d) in cases {
        let name = format!("cat-{c:02}.definition.json");
        s.write(&name, &canonical(&d));
        out.push((c, [&["--definition".to_string(), name][..], &deps].concat()));
    }
    // 12: an execution policy naming a step the plan does not have.
    s.write("support.definition.json", &canonical(&base));
    let policy = execution(
        CostPolicy::Unlimited,
        vec![step_exec(
            "no_such_step",
            2,
            &[FailureClass::Transient],
            Delay::Fixed { ms: 0 },
            &[],
            &[],
        )],
    );
    s.write("cat-12.execution.json", &canonical(&policy));
    out.push((
        12,
        [
            &[
                "--definition".to_string(),
                "support.definition.json".into(),
                "--execution".into(),
                "cat-12.execution.json".into(),
            ][..],
            &deps,
        ]
        .concat(),
    ));
    out
}

/// The README shows the lodging package's compile output with a shortened
/// plan id: the id this version compiles from the package's definition.
#[test]
fn the_readme_shows_the_lodging_plan_id_this_version_compiles() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let read = |rel: &str| std::fs::read(format!("{root}/{rel}")).unwrap();
    let readme = String::from_utf8(read("README.md")).unwrap();
    let samples: Vec<serde_json::Value> = readme
        .lines()
        .filter(|l| l.starts_with(r#"{"command":"plan compile""#))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(samples.len(), 1, "one `plan compile` sample in README.md");
    let shown = samples[0]["plan_id"].as_str().unwrap();
    let prefix = shown.strip_suffix('…').expect("a shortened plan id");
    assert_eq!(prefix.len(), "sha256:".len() + 8, "{shown}");

    let s = Scratch::new("readme-plan-id");
    s.write(
        "definition.json",
        &read("packages/rustev-pkg-lodging/data/lodging-recommendation.definition.json"),
    );
    s.write(
        "rules.json",
        &read("backends/rustev-backend-rules/tests/fixtures/lodging.rules.json"),
    );
    let r = s.rustev(&[
        "plan",
        "compile",
        "--definition",
        "definition.json",
        "--rules",
        "rules.json",
        "--out",
        "plan.json",
    ]);
    assert_eq!(r.code, 0, "{} {}", r.stdout_str(), r.stderr);
    let compiled = r.json();
    let plan_id = compiled["plan_id"].as_str().unwrap();
    assert!(
        plan_id.starts_with(prefix),
        "README.md shows {shown}, but this version compiles {plan_id}"
    );
}

#[test]
fn one_refusal_per_category_with_golden_output() {
    let s = Scratch::new("plan-refusals");
    reference_inputs(&s);
    let cases = refusal_inputs(&s);
    assert_eq!(
        cases.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
        (1..=12).collect::<Vec<u8>>()
    );
    for (category, args) in cases {
        let argv: Vec<&str> = ["plan", "check"]
            .into_iter()
            .chain(args.iter().map(String::as_str))
            .collect();
        let r = s.rustev(&argv);
        let j = r.expect(5, "refused");
        assert_eq!(j["category"], category, "{}", r.stdout_str());
        cli_golden(&format!("refusal-{category:02}.json"), &r.stdout);
        // Compile refuses the same way and writes nothing.
        let mut argv = argv.clone();
        argv[1] = "compile";
        argv.extend(["--out", "refused.plan.json"]);
        let r = s.rustev(&argv);
        assert_eq!(r.json()["category"], category);
        assert!(!s.exists("refused.plan.json"));
    }
}

#[test]
fn malformed_dependencies_are_category_1_naming_the_file() {
    let s = Scratch::new("plan-deps");
    reference_inputs(&s);
    s.write("bad.descriptor.json", b"{\"schema\":\"rustev.backend/1\"");
    s.write("bad.calibration.json", b"[]");
    s.write("bad.execution.json", b"{}");
    s.write("bad.rules.json", b"{\"schema\":\"rustev.rules/1\"}");
    for (flag, file, subject) in [
        (
            "--descriptor",
            "bad.descriptor.json",
            "descriptor:bad.descriptor.json",
        ),
        (
            "--calibration",
            "bad.calibration.json",
            "calibration:bad.calibration.json",
        ),
        (
            "--execution",
            "bad.execution.json",
            "execution:bad.execution.json",
        ),
    ] {
        let r = s.rustev(&with(
            &[
                "plan",
                "check",
                "--definition",
                "support.definition.json",
                flag,
                file,
            ],
            &SUPPORT_DEPS,
        ));
        let j = r.expect(5, "refused");
        assert_eq!(
            (j["category"].as_u64(), j["subject"].as_str()),
            (Some(1), Some(subject))
        );
    }
    let r = s.rustev(&[
        "plan",
        "check",
        "--definition",
        "support.definition.json",
        "--rules",
        "bad.rules.json",
    ]);
    let j = r.expect(4, "invalid_input");
    assert_eq!(j["input"], "bad.rules.json");
}

#[test]
fn show_reports_load_diagnostics_and_never_prints_an_unreproducible_plan() {
    let s = Scratch::new("plan-show");
    reference_inputs(&s);
    s.rustev(&with(
        &[
            "plan",
            "compile",
            "--definition",
            "support.definition.json",
            "--out",
            "p.json",
        ],
        &SUPPORT_DEPS,
    ))
    .expect(0, "compiled");
    let plan = Plan::parse(&s.read("p.json")).unwrap();

    // Without the calibration.
    let r = s.rustev(&[
        "plan",
        "show",
        "--plan",
        "p.json",
        "--rules",
        "support.rules.json",
    ]);
    assert_eq!(r.expect(5, "refused")["load_error"], "missing_calibration");
    // Without the program.
    let r = s.rustev(&[
        "plan",
        "show",
        "--plan",
        "p.json",
        "--calibration",
        "topic.calibration.json",
    ]);
    assert_eq!(r.expect(5, "refused")["load_error"], "missing_descriptor");
    // An edited embedded definition.
    let mut edited = plan.clone();
    edited.definition.version = "1.0.1".into();
    s.write("edited.json", &edited.canonical().unwrap());
    let r = s.rustev(&with(
        &["plan", "show", "--plan", "edited.json"],
        &SUPPORT_DEPS,
    ));
    assert_eq!(r.expect(5, "refused")["load_error"], "plan_mismatch");
    // Another compiler.
    let mut other = plan.clone();
    other.compiler = "rustev-core/9.9.9".into();
    s.write("other.json", &other.canonical().unwrap());
    let r = s.rustev(&with(
        &["plan", "show", "--plan", "other.json"],
        &SUPPORT_DEPS,
    ));
    let j = r.expect(5, "refused");
    assert_eq!(j["load_error"], "compiler_changed");
    assert_eq!(j["identities"]["recorded_compiler"], "rustev-core/9.9.9");
    // A malformed plan document is a category 1 refusal.
    s.write("junk.json", b"{");
    let r = s.rustev(&with(
        &["plan", "show", "--plan", "junk.json"],
        &SUPPORT_DEPS,
    ));
    let j = r.expect(5, "refused");
    assert_eq!(
        (j["category"].as_u64(), j["subject"].as_str()),
        (Some(1), Some("plan:junk.json"))
    );
}

/// 3.4.4: `show` prints the policy id, each declared runtime fallback and
/// whether a step took its capability fallback.
#[test]
fn show_prints_the_policy_and_both_kinds_of_fallback() {
    use rustev_contract::Identified;
    let s = Scratch::new("plan-show-fallbacks");
    reference_inputs(&s);
    let mut second: serde_json::Value =
        serde_json::from_slice(&rules_fixture("support-routing.rules.json")).unwrap();
    second["backend_id"] = "synthetic-rules-fallback".into();
    s.write("second.rules.json", second.to_string().as_bytes());
    let (mut def, _) = support_definition();
    for step in ["topic", "frustration", "explicit_deadline"] {
        semantic_mut(&mut def, step).backend.binding =
            BindingChoice::Backend("synthetic-rules-support".into());
    }
    // The program offers no label, so this step binds with its fallback;
    // nothing else reads the step.
    def.policy.adjustments.clear();
    def.policy
        .on_unresolved
        .retain(|h| h.target != "step:explicit_deadline");
    let d = semantic_mut(&mut def, "explicit_deadline");
    d.requires = RequiredKind::Label;
    d.fallback = Fallback::Kind {
        requires: RequiredKind::Distribution,
        reason: "SYNTHETIC: a distribution is enough".into(),
    };
    s.write("fb.definition.json", &canonical(&def));
    let policy = execution(
        CostPolicy::Unlimited,
        vec![step_exec(
            "frustration",
            1,
            &[],
            Delay::None,
            &["synthetic-rules-fallback"],
            &[FailureClass::Permanent],
        )],
    );
    s.write("fb.execution.json", &canonical(&policy));
    let deps = with(&SUPPORT_DEPS, &["--rules", "second.rules.json"]);
    let head = [
        "plan",
        "compile",
        "--definition",
        "fb.definition.json",
        "--execution",
        "fb.execution.json",
        "--out",
        "fb.plan.json",
    ];
    s.rustev(&with(&head, &deps)).expect(0, "compiled");
    let r = s.rustev(&with(&["plan", "show", "--plan", "fb.plan.json"], &deps));
    let j = r.expect(0, "ok");
    assert_eq!(j["execution"], policy.id().unwrap().to_string());
    let fallbacks = j["fallbacks"].as_array().unwrap();
    assert_eq!(fallbacks.len(), 1, "{j}");
    assert_eq!(fallbacks[0]["step"], "frustration");
    assert_eq!(fallbacks[0]["backend_id"], "synthetic-rules-fallback");
    let taken: Vec<_> = j["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["detail"]["fallback_taken"] == true)
        .map(|x| x["id"].as_str().unwrap())
        .collect();
    assert_eq!(taken, ["explicit_deadline"]);
}

#[test]
fn a_definition_one_byte_past_its_limit_is_a_parse_refusal() {
    let s = Scratch::new("plan-limit");
    reference_inputs(&s);
    let limit = rustev_contract::limits::DEFINITION_V1.max_bytes;
    // Valid JSON padded with whitespace to exactly the limit, then one more.
    let mut def = canonical(&support_definition().0);
    def.resize(limit, b' ');
    s.write("at-limit.json", &def);
    let r = s.rustev(&with(
        &["plan", "check", "--definition", "at-limit.json"],
        &SUPPORT_DEPS,
    ));
    r.expect(0, "ok");
    def.push(b' ');
    s.write("past-limit.json", &def);
    let r = s.rustev(&with(
        &["plan", "check", "--definition", "past-limit.json"],
        &SUPPORT_DEPS,
    ));
    let j = r.expect(5, "refused");
    assert_eq!(j["category"], 1);
    assert!(j["detail"].as_str().unwrap().contains("bytes"), "{j}");
}

#[test]
fn unreadable_inputs_are_io_errors_naming_the_path() {
    let s = Scratch::new("plan-io");
    reference_inputs(&s);
    let r = s.rustev(&["plan", "check", "--definition", "absent.json"]);
    assert_eq!(r.expect(3, "io_error")["path"], "absent.json");
    std::fs::create_dir(s.path("a-dir")).unwrap();
    let r = s.rustev(&["plan", "check", "--definition", "a-dir"]);
    assert_eq!(r.expect(3, "io_error")["path"], "a-dir");
    let r = s.rustev(&with(
        &[
            "plan",
            "compile",
            "--definition",
            "support.definition.json",
            "--out",
            "no-dir/p.json",
        ],
        &SUPPORT_DEPS,
    ));
    // Spec 072, 3.2: the missing output directory is named, before reading.
    let j = r.expect(3, "io_error");
    assert_eq!(
        (&j["path"], &j["detail"]),
        (
            &serde_json::json!("no-dir"),
            &serde_json::json!("output directory does not exist")
        )
    );
}

#[test]
fn missing_dependency_files_are_io_errors_naming_them() {
    let s = Scratch::new("plan-dep-io");
    reference_inputs(&s);
    for (flag, file) in [
        ("--rules", "absent.rules.json"),
        ("--calibration", "absent.cal.json"),
        ("--descriptor", "absent.d.json"),
    ] {
        let r = s.rustev(&[
            "plan",
            "check",
            "--definition",
            "support.definition.json",
            flag,
            file,
        ]);
        assert_eq!(r.expect(3, "io_error")["path"], file);
    }
}

#[test]
fn an_existing_output_is_refused_before_any_work() {
    let s = Scratch::new("plan-clobber");
    s.write("junk.definition.json", b"{");
    s.write("taken.json", b"keep");
    // The output check comes first: io_error, not the parse refusal.
    let r = s.rustev(&[
        "plan",
        "compile",
        "--definition",
        "junk.definition.json",
        "--out",
        "taken.json",
    ]);
    r.expect(3, "io_error");
    assert_eq!(s.read("taken.json"), b"keep");
}

#[test]
fn file_count_caps_admit_exactly_their_bound() {
    let s = Scratch::new("plan-counts");
    reference_inputs(&s);
    let mut a = vec![
        "plan",
        "check",
        "--definition",
        "support.definition.json",
        "--calibration",
        "topic.calibration.json",
    ];
    for _ in 0..64 {
        a.extend(["--rules", "support.rules.json"]);
    }
    // 64 programs are read (and compile, as 64 copies of one backend).
    assert_ne!(s.rustev(&a).code, 3);
    a.extend(["--rules", "support.rules.json"]);
    assert_eq!(s.rustev(&a).expect(3, "io_error")["path"], "--rules");
}

#[test]
fn a_plan_whose_definition_no_longer_compiles_names_the_refusal() {
    let s = Scratch::new("plan-recompile");
    reference_inputs(&s);
    s.rustev(&with(
        &[
            "plan",
            "compile",
            "--definition",
            "support.definition.json",
            "--out",
            "p.json",
        ],
        &SUPPORT_DEPS,
    ))
    .expect(0, "compiled");
    let mut plan = Plan::parse(&s.read("p.json")).unwrap();
    if let StepBody::Exact(x) = &mut plan.definition.steps[1].body {
        x.version = 2;
    }
    s.write("bad.json", &plan.canonical().unwrap());
    let r = s.rustev(&with(
        &["plan", "show", "--plan", "bad.json"],
        &SUPPORT_DEPS,
    ));
    let j = r.expect(5, "refused");
    assert_eq!(j["load_error"], "plan_mismatch");
    assert_eq!(j["refusal"]["category"], 2, "{j}");
}

#[cfg(unix)]
#[test]
fn a_fifo_is_refused_without_blocking() {
    let s = Scratch::new("plan-fifo");
    let made = std::process::Command::new("mkfifo")
        .arg(s.path("fifo"))
        .status()
        .unwrap();
    assert!(made.success());
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_rustev"))
        .args(["plan", "check", "--definition", "fifo"])
        .current_dir(&s.0)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // A blocked open is the defect: fail after a bound, never hang. The
    // bound is generous because a new binary can wait on the OS scan.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("reading a FIFO blocked");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(3));
    let mut out = String::new();
    use std::io::Read;
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    assert!(out.contains("regular file"), "{out}");
}

#[test]
fn protected_acquisition_group_is_category_20() {
    let s = Scratch::new("acquisition-protected");
    let plan: serde_json::Value = serde_json::from_str(include_str!(
        "../../rustev-core/tests/golden/acquisition-widen.plan.json"
    ))
    .unwrap();
    let mut definition = plan["definition"].clone();
    definition["steps"][0]["body"]["widen"]["tiers"][1]["relax"] = serde_json::json!(["query"]);
    s.write("definition.json", &serde_json::to_vec(&definition).unwrap());
    let r = s.rustev(&["plan", "check", "--definition", "definition.json"]);
    let j = r.expect(5, "refused");
    assert_eq!(j["category"], 20);
    cli_golden("refusal-20.json", &r.stdout);
}

#[test]
fn generation_refusal_categories() {
    for category in 22..=24 {
        let s = Scratch::new(&format!("generation-{category}"));
        let plan: serde_json::Value = serde_json::from_str(include_str!(
            "../../rustev-core/tests/golden/generation.plan.json"
        ))
        .unwrap();
        let mut definition = plan["definition"].clone();
        let g = &mut definition["steps"][0]["body"]["generate"];
        match category {
            22 => {
                g["backstop"]["fields"]
                    .as_object_mut()
                    .unwrap()
                    .remove("headline");
            }
            24 => g["projection"] = serde_json::json!(["step:item_text"]),
            _ => {} // No template document is supplied to this CLI invocation.
        }
        s.write("definition.json", &serde_json::to_vec(&definition).unwrap());
        let r = s.rustev(&["plan", "check", "--definition", "definition.json"]);
        let j = r.expect(5, "refused");
        assert_eq!(j["category"], category);
        cli_golden(&format!("refusal-{category}.json"), &r.stdout);
    }
}

/// Spec 078 3.6.3: `--rules` loads a `rustev.screen-rules/1` program as it
/// loads a rules program, and refuses any other schema naming both.
#[test]
fn rules_flag_accepts_a_screen_program_and_names_both_schemas_on_refusal() {
    let s = Scratch::new("plan-screen-rules");
    reference_inputs(&s);
    let mut screen = serde_json::json!({
        "schema": "rustev.screen-rules/1", "backend_id": "copy-screen",
        "policy_version": "synthetic/1", "limits": { "max_text_bytes": 1024 },
        "cost": { "units_per_call": 0 }, "case": "exact",
        "rules": [{ "id": "budget.claim", "fields": { "only": ["headline"] }, "any": [
            { "anchor": "none", "boundary": "word", "atoms": [{ "text": "cheapest" }] }] }]
    });
    s.write("screen.rules.json", screen.to_string().as_bytes());
    let check = |extra: &[&'static str]| {
        let mut a = vec!["plan", "check", "--definition", "support.definition.json"];
        a.extend(SUPPORT_DEPS);
        a.extend(extra);
        s.rustev(&a)
    };
    let plain = check(&[]).expect(0, "ok");
    let with_screen = check(&["--rules", "screen.rules.json"]).expect(0, "ok");
    // An unbound screener leaves the plan unchanged.
    assert_eq!(with_screen["plan_id"], plain["plan_id"]);

    screen["schema"] = "rustev.extract-rules/1".into();
    s.write("other.rules.json", screen.to_string().as_bytes());
    let j = check(&["--rules", "other.rules.json"]).expect(4, "invalid_input");
    assert_eq!(j["input"], "other.rules.json");
    let text = j.to_string();
    assert!(text.contains("rustev.rules/1") && text.contains("rustev.screen-rules/1"));
}

/// A document that does not parse is refused by place and kind of error; its
/// own text is not repeated on either stream.
#[test]
fn a_document_that_does_not_parse_is_refused_without_its_text() {
    const MARK: &str = "SYNTHETIC-MARK";
    let s = Scratch::new("plan-refusal-text");
    reference_inputs(&s);
    for bad in [
        format!(r#"{{"{MARK}":1}}"#),
        format!(r#"{{"schema":"{MARK}"}}"#),
        format!(r#"{{"{MARK}":1,"{MARK}":2}}"#),
        format!(r#""{MARK}""#),
    ] {
        s.write("bad.json", bad.as_bytes());
        for args in [
            with(
                &["plan", "check", "--definition", "bad.json"],
                &SUPPORT_DEPS,
            ),
            vec![
                "plan",
                "check",
                "--definition",
                "support.definition.json",
                "--rules",
                "bad.json",
                "--calibration",
                "topic.calibration.json",
            ],
            vec![
                "plan",
                "check",
                "--definition",
                "support.definition.json",
                "--rules",
                "support.rules.json",
                "--calibration",
                "bad.json",
            ],
        ] {
            let r = s.rustev(&args);
            let out = String::from_utf8_lossy(&r.stdout).into_owned();
            assert_ne!(r.code, 0, "{out}");
            assert!(!out.contains(MARK), "{args:?}: {out}");
        }
    }
}
