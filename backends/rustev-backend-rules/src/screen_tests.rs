//! The screen program (spec 078): validation (3.2), the request (3.3),
//! matching (3.4), the verdict (3.5) and identity (3.7). SYNTHETIC lists.

use rustev_contract::canonical::canonical_value_bytes;
use rustev_contract::output::{RawOutput, ScreenUnits};
use rustev_core::seams::CancelSignal;
use serde_json::{Value, json};

use crate::Evaluated;
use crate::screen::{ScreenProgramErrorKind as K, ScreenRulesBackend, ScreenRulesProgram};

fn program(case: &str, rules: Value) -> Value {
    json!({
        "schema": "rustev.screen-rules/1", "backend_id": "copy-screen",
        "policy_version": "2026-12-16.1", "limits": { "max_text_bytes": 4096 },
        "cost": { "units_per_call": 0 }, "case": case, "rules": rules
    })
}

fn pat(anchor: &str, boundary: &str, atoms: Value) -> Value {
    json!({ "anchor": anchor, "boundary": boundary, "atoms": atoms })
}

fn rule(id: &str, fields: Value, any: Vec<Value>) -> Value {
    json!({ "id": id, "fields": fields, "any": any })
}

fn build(p: Value) -> Result<ScreenRulesBackend, crate::ScreenProgramError> {
    ScreenRulesBackend::new(serde_json::from_value::<ScreenRulesProgram>(p).unwrap())
}

/// The issue #640 example list of spec 078 3.1.
fn example() -> ScreenRulesBackend {
    build(program(
        "ascii_insensitive",
        json!([
            rule(
                "price.currency-amount",
                json!("all"),
                vec![
                    pat("none", "none", json!([{ "text": "$" }, "opt_ws", "digits"])),
                    pat(
                        "none",
                        "word",
                        json!(["digits", "opt_ws", { "text": "usd" }])
                    ),
                ]
            ),
            rule(
                "budget.claim",
                json!({ "only": ["headline", "why"] }),
                vec![
                    pat("none", "word", json!([{ "text": "within your budget" }])),
                    pat("none", "word", json!([{ "text": "cheapest" }])),
                ]
            ),
        ]),
    ))
    .unwrap()
}

fn projection(text: &str, field: Option<&str>) -> Vec<u8> {
    let instance = match field {
        Some(f) => json!({ "field": f }),
        None => json!({}),
    };
    canonical_value_bytes(&json!({
        "candidates": [], "instance": instance, "operation": "proposition",
        "options": ["false", "true"], "question": "screen", "task": "rustev.screen/1",
        "values": { "text": text }
    }))
    .unwrap()
}

fn verdict(b: &ScreenRulesBackend, text: &str, field: Option<&str>) -> Vec<String> {
    match b.evaluate(&projection(text, field), &CancelSignal::new()) {
        Evaluated::Output(RawOutput::Screen {
            blocked,
            categories,
            units,
        }) => {
            assert_eq!(blocked, !categories.is_empty());
            assert_eq!(units, ScreenUnits::Reported { n: 1 });
            categories
        }
        other => panic!("unexpected {other:?}"),
    }
}

fn one(anchor: &str, boundary: &str, atoms: Value, case: &str) -> ScreenRulesBackend {
    build(program(
        case,
        json!([rule("r", json!("all"), vec![pat(anchor, boundary, atoms)])]),
    ))
    .unwrap()
}

fn hits(b: &ScreenRulesBackend, text: &str) -> bool {
    !verdict(b, text, None).is_empty()
}

#[test]
fn section_5_examples() {
    let b = example();
    assert_eq!(
        verdict(&b, "Only $ 1,299 tonight", None),
        ["price.currency-amount"]
    );
    assert_eq!(verdict(&b, "from 40usd", None), ["price.currency-amount"]);
    assert!(
        verdict(&b, "cheapest", Some("tags")).is_empty(),
        "rule out of reach"
    );
    assert!(
        verdict(&b, "cheapest", None).is_empty(),
        "no field: only `all` rules reach"
    );
    assert_eq!(
        verdict(&b, "The Cheapest stay", Some("headline")),
        ["budget.claim"]
    );
    assert!(
        verdict(&b, "cheapestly", Some("why")).is_empty(),
        "word boundary"
    );
    assert_eq!(
        verdict(&b, "within   your\u{a0}budget", Some("why")),
        ["budget.claim"]
    );
    // Two rules: both ids, sorted, whatever the rule order.
    assert_eq!(
        verdict(&b, "cheapest at $5", Some("headline")),
        ["budget.claim", "price.currency-amount"]
    );
    assert!(verdict(&b, "A quiet room near the park.", Some("headline")).is_empty());
}

#[test]
fn case_modes() {
    let exact = one("none", "word", json!([{ "text": "Cheapest" }]), "exact");
    assert!(hits(&exact, "the Cheapest"));
    assert!(!hits(&exact, "the cheapest"));
    let fold = one(
        "none",
        "word",
        json!([{ "text": "cheapest" }]),
        "ascii_insensitive",
    );
    assert!(hits(&fold, "CHEAPEST"));
    // No Unicode folding: only ASCII letters are mapped.
    let e = one(
        "none",
        "none",
        json!([{ "text": "é" }]),
        "ascii_insensitive",
    );
    assert!(!hits(&e, "É"));
}

#[test]
fn whitespace_set_is_closed() {
    let b = one("none", "none", json!([{ "text": "a b" }]), "exact");
    for ws in [
        '\t', '\n', '\u{0b}', '\u{0c}', '\r', ' ', '\u{85}', '\u{a0}', '\u{1680}', '\u{2000}',
        '\u{200a}', '\u{2028}', '\u{2029}', '\u{202f}', '\u{205f}', '\u{3000}',
    ] {
        assert!(hits(&b, &format!("a{ws}b")), "{ws:?}");
    }
    // Outside the set: zero width space, an ideographic full stop.
    for not in ['\u{200b}', '\u{3002}', '_'] {
        assert!(!hits(&b, &format!("a{not}b")), "{not:?}");
    }
    assert!(!hits(&b, "ab"), "a space needs at least one whitespace");
}

#[test]
fn atoms() {
    let d = one("whole", "none", json!(["digits"]), "exact");
    for yes in ["1", "1,299", "1,299.99", "1.2.3"] {
        assert!(hits(&d, yes), "{yes}");
    }
    for no in ["1,,2", "1,", ",1", "1 2", "x"] {
        assert!(!hits(&d, no), "{no}");
    }
    let ws = one(
        "whole",
        "none",
        json!([{ "text": "a" }, "ws", { "text": "b" }]),
        "exact",
    );
    assert!(hits(&ws, "a \t b"));
    assert!(!hits(&ws, "ab"));
    let opt = one(
        "whole",
        "none",
        json!([{ "text": "a" }, "opt_ws", { "text": "b" }]),
        "exact",
    );
    assert!(hits(&opt, "ab"));
    assert!(hits(&opt, "a  b"));
}

#[test]
fn possessive_atoms_never_give_back() {
    // `digits` takes `12`, so a following literal `2` can never match.
    let b = one("none", "none", json!(["digits", { "text": "2" }]), "exact");
    assert!(!hits(&b, "12"));
    // `opt_ws` takes every space, so a following `text " x"` is refused at
    // validation (leading space); the equivalent `ws` then `x` matches.
    let w = one(
        "none",
        "none",
        json!([{ "text": "a" }, "ws", { "text": "x" }]),
        "exact",
    );
    assert!(hits(&w, "a   x"));
}

#[test]
fn anchors_and_boundaries() {
    let start = one("start", "none", json!([{ "text": "free" }]), "exact");
    assert!(hits(&start, "free stay"));
    assert!(!hits(&start, "a free stay"));
    let end = one("end", "none", json!([{ "text": "free" }]), "exact");
    assert!(hits(&end, "it is free"));
    assert!(!hits(&end, "free stay"));
    let whole = one("whole", "none", json!([{ "text": "free" }]), "exact");
    assert!(hits(&whole, "free"));
    assert!(!hits(&whole, "free "));
    let word = one("none", "word", json!([{ "text": "deal" }]), "exact");
    assert!(hits(&word, "a deal!"));
    assert!(!hits(&word, "ideal"));
    assert!(!hits(&word, "deal_s"), "_ is a word character");
    assert!(
        !hits(&word, "dealé"),
        "non-ASCII letters are word characters"
    );
    assert!(hits(&word, "deal\u{3000}"), "whitespace is not");
    let none = one("none", "none", json!([{ "text": "deal" }]), "exact");
    assert!(hits(&none, "ideal"));
    assert!(!hits(&none, ""));
}

#[test]
fn verdict_and_errors_carry_no_text() {
    let canary = "CANARY-7f3e $99";
    let b = example();
    let out = b.evaluate(&projection(canary, Some("headline")), &CancelSignal::new());
    let shown = format!("{out:?}");
    assert!(
        !shown.contains("CANARY") && !shown.contains("99"),
        "{shown}"
    );
    // Failures: over the limit, malformed, wrong shape.
    let small = build({
        let mut p = program(
            "exact",
            json!([rule(
                "r",
                json!("all"),
                vec![pat("none", "none", json!([{ "text": "x" }]))]
            )]),
        );
        p["limits"]["max_text_bytes"] = json!(4);
        p
    })
    .unwrap();
    let mut bad = vec![
        projection(canary, None),
        format!("{{\"values\": {{\"text\": \"{canary}\"").into_bytes(),
        canonical_value_bytes(&json!({ "values": { "text": canary } })).unwrap(),
    ];
    let mut extra: Value = serde_json::from_slice(&projection(canary, None)).unwrap();
    extra["values"]["other"] = json!(canary);
    bad.push(canonical_value_bytes(&extra).unwrap());
    let mut wrong_instance: Value = serde_json::from_slice(&projection(canary, None)).unwrap();
    wrong_instance["instance"] = json!({ "item": canary });
    bad.push(canonical_value_bytes(&wrong_instance).unwrap());
    for p in bad {
        match small.evaluate(&p, &CancelSignal::new()) {
            Evaluated::Failed(m) => assert!(!m.contains("CANARY") && !m.contains("99"), "{m}"),
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn repeated_evaluation_is_byte_identical() {
    let b = example();
    let p = projection("cheapest at $5 within your budget", Some("why"));
    let first = format!("{:?}", b.evaluate(&p, &CancelSignal::new()));
    for _ in 0..10 {
        assert_eq!(format!("{:?}", b.evaluate(&p, &CancelSignal::new())), first);
    }
}

#[test]
fn cancellation_before_parse_and_between_rules() {
    let b = example();
    let p = projection("x", Some("why"));
    let mut n = 0;
    let out = b.evaluate_observed(&p, &mut || {
        n += 1;
        n == 2
    });
    assert!(
        matches!(out, Evaluated::Cancelled(ref m) if m.contains("before rule")),
        "{out:?}"
    );
    let raised = CancelSignal::new();
    raised.raise();
    assert!(matches!(b.evaluate(&p, &raised), Evaluated::Cancelled(_)));
}

#[test]
fn identity_moves_with_every_item() {
    let base = program(
        "ascii_insensitive",
        json!([rule(
            "r.one",
            json!("all"),
            vec![pat("none", "word", json!([{ "text": "cheap" }]))]
        )]),
    );
    let id = build(base.clone()).unwrap().artifact().clone();
    assert_eq!(build(base.clone()).unwrap().artifact(), &id, "stable");
    type Edit = Box<dyn Fn(&mut Value)>;
    let edits: Vec<Edit> = vec![
        Box::new(|p| p["rules"][0]["any"][0]["atoms"][0]["text"] = json!("cheaper")),
        Box::new(|p| p["rules"][0]["id"] = json!("r.two")),
        Box::new(|p| p["rules"][0]["fields"] = json!({ "only": ["why"] })),
        Box::new(|p| p["rules"][0]["any"][0]["anchor"] = json!("start")),
        Box::new(|p| p["rules"][0]["any"][0]["boundary"] = json!("none")),
        Box::new(|p| p["case"] = json!("exact")),
        Box::new(|p| p["limits"]["max_text_bytes"] = json!(100)),
        Box::new(|p| p["cost"]["units_per_call"] = json!(1)),
        Box::new(|p| p["policy_version"] = json!("2")),
        Box::new(|p| p["backend_id"] = json!("other")),
    ];
    for (i, edit) in edits.iter().enumerate() {
        let mut p = base.clone();
        edit(&mut p);
        assert_ne!(build(p).unwrap().artifact(), &id, "edit {i}");
    }
}

fn refused(p: Value) -> K {
    build(p).unwrap_err().kind
}

#[test]
fn a_typed_program_of_another_schema_is_refused() {
    let rules = json!([rule(
        "r",
        json!("all"),
        vec![pat("none", "none", json!([{ "text": "x" }]))]
    )]);
    let mut p = program("exact", rules);
    assert!(build(p.clone()).is_ok());
    p["schema"] = "rustev.rules/1".into();
    assert!(matches!(refused(p), K::Document(_)));
}

#[test]
fn validation_limits_at_and_past_their_bounds() {
    let p1 = |atoms: Value| pat("none", "none", atoms);
    let ok_rule = |id: &str| rule(id, json!("all"), vec![p1(json!([{ "text": "x" }]))]);
    // Rules: 64 pass, 65 refused; duplicate ids.
    let rules = |n: usize| {
        json!(
            (0..n)
                .map(|i| ok_rule(&format!("r{i}")))
                .collect::<Vec<_>>()
        )
    };
    assert!(build(program("exact", rules(64))).is_ok());
    assert!(matches!(
        refused(program("exact", rules(65))),
        K::Bound { what: "rules", .. }
    ));
    assert!(matches!(
        refused(program("exact", json!([]))),
        K::Bound { what: "rules", .. }
    ));
    assert!(matches!(
        refused(program("exact", json!([ok_rule("a"), ok_rule("a")]))),
        K::Duplicate { .. }
    ));
    // Patterns per rule: 256 pass, 257 refused; 1 024 per program.
    let many = |n: usize| {
        (0..n)
            .map(|_| p1(json!([{ "text": "x" }])))
            .collect::<Vec<_>>()
    };
    assert!(
        build(program(
            "exact",
            json!([rule("a", json!("all"), many(256))])
        ))
        .is_ok()
    );
    assert!(matches!(
        refused(program(
            "exact",
            json!([rule("a", json!("all"), many(257))])
        )),
        K::Bound {
            what: "patterns per rule",
            ..
        }
    ));
    let four = json!(
        (0..4)
            .map(|i| rule(&format!("r{i}"), json!("all"), many(256)))
            .collect::<Vec<_>>()
    );
    assert!(build(program("exact", four)).is_ok());
    let five = json!(
        (0..5)
            .map(|i| rule(
                &format!("r{i}"),
                json!("all"),
                many(if i == 4 { 1 } else { 256 })
            ))
            .collect::<Vec<_>>()
    );
    assert!(matches!(
        refused(program("exact", five)),
        K::Bound {
            what: "patterns",
            ..
        }
    ));
    // Atoms: 16 pass, 17 refused; only opt_ws; adjacent whitespace.
    let atoms = |n: usize| json!((0..n).map(|_| json!({ "text": "x" })).collect::<Vec<_>>());
    assert!(
        build(program(
            "exact",
            json!([rule("a", json!("all"), vec![p1(atoms(16))])])
        ))
        .is_ok()
    );
    assert!(matches!(
        refused(program(
            "exact",
            json!([rule("a", json!("all"), vec![p1(atoms(17))])])
        )),
        K::Bound { what: "atoms", .. }
    ));
    assert_eq!(
        refused(program(
            "exact",
            json!([rule("a", json!("all"), vec![p1(json!(["opt_ws"]))])])
        )),
        K::OnlyOptionalWhitespace
    );
    for adj in [
        json!(["digits", "ws", "opt_ws"]),
        json!(["digits", "ws", "ws"]),
    ] {
        assert_eq!(
            refused(program(
                "exact",
                json!([rule("a", json!("all"), vec![p1(adj)])])
            )),
            K::AdjacentWhitespace
        );
    }
    // Text atoms: 128 bytes pass, 129 refused; control, spaces, upper case.
    let text = |s: &str, case: &str| {
        program(
            case,
            json!([rule("a", json!("all"), vec![p1(json!([{ "text": s }]))])]),
        )
    };
    assert!(build(text(&"x".repeat(128), "exact")).is_ok());
    assert!(matches!(
        refused(text(&"x".repeat(129), "exact")),
        K::Bound { .. }
    ));
    for bad in ["a\u{7}b", " ab", "ab ", "a  b"] {
        assert!(
            matches!(refused(text(bad, "exact")), K::TextAtom(_)),
            "{bad:?}"
        );
    }
    assert!(build(text("Ab", "exact")).is_ok());
    assert!(matches!(
        refused(text("Ab", "ascii_insensitive")),
        K::TextAtom(_)
    ));
    // Ids, field names, backend id, policy version, max_text_bytes.
    assert!(matches!(
        refused(program("exact", json!([ok_rule("Bad")]))),
        K::RuleId(_)
    ));
    assert!(build(program("exact", json!([ok_rule(&"r".repeat(64))]))).is_ok());
    assert!(matches!(
        refused(program("exact", json!([ok_rule(&"r".repeat(65))]))),
        K::RuleId(_)
    ));
    let scoped = |names: Value| {
        program(
            "exact",
            json!([rule(
                "a",
                json!({ "only": names }),
                vec![p1(json!([{ "text": "x" }]))]
            )]),
        )
    };
    assert!(
        build(scoped(json!(
            (0..32).map(|i| format!("f{i}")).collect::<Vec<_>>()
        )))
        .is_ok()
    );
    assert!(matches!(
        refused(scoped(json!(
            (0..33).map(|i| format!("f{i}")).collect::<Vec<_>>()
        ))),
        K::Bound { .. }
    ));
    assert!(matches!(refused(scoped(json!([]))), K::Bound { .. }));
    assert!(matches!(refused(scoped(json!(["9x"]))), K::FieldName(_)));
    assert!(matches!(
        refused(scoped(json!(["a", "a"]))),
        K::Duplicate { .. }
    ));
    let mut p = program("exact", json!([ok_rule("a")]));
    p["backend_id"] = json!("Bad Id");
    assert_eq!(refused(p), K::BackendId);
    for pv in ["", "has space", &"v".repeat(65)] {
        let mut p = program("exact", json!([ok_rule("a")]));
        p["policy_version"] = json!(pv);
        assert_eq!(refused(p), K::PolicyVersion, "{pv:?}");
    }
    for (max, ok) in [(0, false), (1, true), (16_384, true), (16_385, false)] {
        let mut p = program("exact", json!([ok_rule("a")]));
        p["limits"]["max_text_bytes"] = json!(max);
        assert_eq!(build(p).is_ok(), ok, "{max}");
    }
}

#[test]
fn names_are_checked_at_every_byte_and_refusals_say_where() {
    let text = |t: &str| pat("none", "none", json!([{ "text": t }]));
    let with_id = |id: &str| program("exact", json!([rule(id, json!("all"), vec![text("x")])]));
    let with_field = |name: &str| {
        let only = json!({ "only": ["ok", name] });
        program("exact", json!([rule("a", only, vec![text("x")])]))
    };
    let with = |member: &str, value: &str| {
        let mut p = with_id("a");
        p[member] = json!(value);
        p
    };
    // Rule ids: the first byte is a letter or digit, any other also `._-`.
    for (id, ok) in [
        ("0a", true),
        ("a._-0", true),
        (".a", false),
        ("_a", false),
        ("-a", false),
        ("", false),
        ("aB", false),
        ("a b", false),
        ("a\u{e9}", false),
    ] {
        assert_eq!(build(with_id(id)).is_ok(), ok, "rule id {id:?}");
    }
    // Field names: a letter, then letters, digits and `_`.
    for (name, ok) in [
        ("f".repeat(64), true),
        ("f".repeat(65), false),
        ("a_9".into(), true),
        ("_a".into(), false),
        ("aB".into(), false),
        ("a-b".into(), false),
        ("a.b".into(), false),
        (String::new(), false),
    ] {
        assert_eq!(build(with_field(&name)).is_ok(), ok, "field {name:?}");
    }
    for (id, ok) in [
        ("b".repeat(64), true),
        ("b".repeat(65), false),
        (String::new(), false),
        (".a-0_".into(), true),
    ] {
        assert_eq!(
            build(with("backend_id", &id)).is_ok(),
            ok,
            "backend id {id:?}"
        );
    }
    // The policy version is visible ASCII, `!` to `~`.
    for (version, ok) in [
        ("!~", true),
        ("V.1", true),
        ("v\u{7f}", false),
        ("v\u{1f}", false),
        ("v\u{e9}", false),
    ] {
        assert_eq!(
            build(with("policy_version", version)).is_ok(),
            ok,
            "policy version {version:?}"
        );
    }
    // A refusal names the rule, pattern and atom, each by its index.
    let rules = json!([
        rule("a", json!("all"), vec![text("x")]),
        rule(
            "b",
            json!("all"),
            vec![pat(
                "none",
                "none",
                json!([{ "text": "x" }, "digits", { "text": "" }])
            )]
        ),
    ]);
    let e = build(program("exact", rules)).unwrap_err();
    assert_eq!(e.at, "rules[1].any[0].atoms[2]");
}

#[test]
fn documents_parse_strictly() {
    let mut p = program(
        "exact",
        json!([rule(
            "a",
            json!("all"),
            vec![pat("none", "none", json!([{ "text": "x" }]))]
        )]),
    );
    assert!(ScreenRulesBackend::from_bytes(&canonical_value_bytes(&p).unwrap()).is_ok());
    p["extra"] = json!(1);
    assert!(matches!(
        ScreenRulesBackend::from_bytes(&canonical_value_bytes(&p).unwrap())
            .unwrap_err()
            .kind,
        K::Document(_)
    ));
    let mut wrong = program("exact", json!([]));
    wrong["schema"] = json!("rustev.rules/1");
    assert!(ScreenRulesBackend::from_bytes(&canonical_value_bytes(&wrong).unwrap()).is_err());
}

#[test]
fn adversarial_text_stays_linear() {
    // A long digit run and many partial literal matches finish promptly:
    // each start position costs at most the pattern's length.
    let b = build(program(
        "exact",
        json!([rule(
            "a",
            json!("all"),
            vec![
                pat(
                    "none",
                    "word",
                    json!([{ "text": "1" }, "digits", { "text": "x" }])
                ),
                pat("none", "none", json!([{ "text": "a a a a a a a a b" }])),
            ]
        )]),
    ))
    .unwrap();
    let digits = "1".repeat(4096);
    assert!(!hits(&b, &digits));
    let spaced = "a ".repeat(2048);
    assert!(!hits(&b, &spaced));
}
