//! Spec 030, 3.3, 3.4, 3.6, 3.7, 3.9 and 3.10: the whole request body of each
//! wire, the profile prefix table, policy bounds, charge rounding and the
//! failure rows. SYNTHETIC documents only; nothing here opens a socket.
use rustev_bedrock::{
    binding::*,
    mapping::{self, Materials},
    policy::{ModelPolicy, Selector},
};
use rustev_contract::{
    Decimal,
    output::RawOutput,
    remote::RemoteCode::{self, *},
    run::Charge,
};
use serde_json::{Value, json};

fn binding() -> BedrockBinding {
    BedrockBinding::parse(include_bytes!("../fixtures/binding.json")).unwrap()
}
fn materials() -> Materials {
    serde_json::from_slice(include_bytes!("../fixtures/materials.json")).unwrap()
}
fn policy() -> ModelPolicy {
    ModelPolicy::parse(include_bytes!("../fixtures/policy.json")).unwrap()
}
fn dec(s: &str) -> Decimal {
    Decimal::parse(s).unwrap()
}
/// The request body, with the instruction text and the encoded input taken
/// out and checked apart.
fn body(b: &BedrockBinding) -> Value {
    b.validate().unwrap();
    let projection = br#"{"operation":"classify","question":"Choose.","options":["a","b"],"instance":{},"values":{"input:x":1}}"#;
    let mut body: Value =
        serde_json::from_slice(&mapping::request(b, &materials(), projection).unwrap()).unwrap();
    let (instructions, input) = match b.wire {
        Wire::Converse => ("/system/0/text", "/messages/0/content/0/text"),
        Wire::Responses => ("/instructions", "/input"),
    };
    let text = body.pointer_mut(instructions).unwrap().take();
    let text = text.as_str().unwrap();
    assert!(text.starts_with(&format!("{}\nChoose.\n", materials().prompt_template)));
    let options = text.split_once("declared order: ").unwrap().1;
    assert_eq!(
        serde_json::from_str::<Value>(options).unwrap(),
        json!([{"key":"a","description":"a"},{"key":"b","description":"b"}])
    );
    let text = body.pointer_mut(input).unwrap().take();
    assert_eq!(
        serde_json::from_str::<Value>(text.as_str().unwrap()).unwrap(),
        json!({"instance":{},"values":{"input:x":1}})
    );
    body
}

#[test]
fn each_wire_sends_exactly_the_bound_members() {
    let schema = json!({"type":"object","properties":{"choice":{"type":"string","enum":["a","b"]}},"required":["choice"],"additionalProperties":false});

    let mut b = binding();
    b.structured_output = StructuredOutput::None;
    let plain = json!({
        "system":[{"text":null}],"messages":[{"role":"user","content":[{"text":null}]}],
        "inferenceConfig":{"maxTokens":32,"stopSequences":[]}
    });
    assert_eq!(body(&b), plain);
    b.parameters.temperature = Setting::Value(dec("0.5"));
    b.parameters.top_p = Setting::Value(dec("0.25"));
    b.parameters.stop_sequences = vec!["END".into()];
    b.parameters.additional_model_request_fields = Setting::Value(json!({"k":1}));
    b.parameters.service_tier = Setting::Value("flex".into());
    b.parameters.performance_latency = Setting::Value("optimized".into());
    let mut full = plain;
    full["inferenceConfig"] =
        json!({"maxTokens":32,"stopSequences":["END"],"temperature":0.5,"topP":0.25});
    full["additionalModelRequestFields"] = json!({"k":1});
    full["serviceTier"] = json!({"type":"flex"});
    full["performanceConfig"] = json!({"latency":"optimized"});
    assert_eq!(body(&b), full);
    b.structured_output = StructuredOutput::ToolUse;
    let mut tool = full.clone();
    tool["toolConfig"] = json!({
        "tools":[{"toolSpec":{"name":"rustev_answer","description":"Return one choice","inputSchema":{"json":schema}}}],
        "toolChoice":{"tool":{"name":"rustev_answer"}}
    });
    assert_eq!(body(&b), tool);
    b.structured_output = StructuredOutput::JsonSchema;
    let mut sent = body(&b);
    // This wire types the schema as a string.
    let text = sent["outputConfig"]["textFormat"]["structure"]["jsonSchema"]["schema"].take();
    assert_eq!(
        serde_json::from_str::<Value>(text.as_str().unwrap()).unwrap(),
        schema
    );
    full["outputConfig"] = json!({"textFormat":{"type":"json_schema","structure":{"jsonSchema":{"name":"rustev_answer","schema":null}}}});
    assert_eq!(sent, full);

    let mut b = binding();
    b.wire = Wire::Responses;
    b.provider_store = json!(false);
    b.structured_output = StructuredOutput::None;
    b.parameters.temperature = Setting::Value(dec("0.5"));
    b.parameters.top_p = Setting::Value(dec("0.25"));
    b.parameters.reasoning_effort = Setting::Value("low".into());
    b.parameters.service_tier = Setting::Value("flex".into());
    let full = json!({
        "model":b.model_id,"instructions":null,"input":null,"max_output_tokens":32,"store":false,
        "temperature":0.5,"top_p":0.25,"reasoning":{"effort":"low"},"service_tier":"flex"
    });
    assert_eq!(body(&b), full);
    b.structured_output = StructuredOutput::ToolUse;
    let mut tool = full.clone();
    tool["tools"] = json!([{"type":"function","name":"rustev_answer","description":"Return one choice","parameters":schema,"strict":true}]);
    tool["tool_choice"] = json!({"type":"function","name":"rustev_answer"});
    tool["parallel_tool_calls"] = json!(false);
    assert_eq!(body(&b), tool);
    b.structured_output = StructuredOutput::JsonSchema;
    let mut format = full;
    format["text"] = json!({"format":{"type":"json_schema","name":"rustev_answer","schema":schema,"strict":true}});
    assert_eq!(body(&b), format);
}

/// 3.3.1: the whole prefix table; any other first segment is a foundation id.
#[test]
fn every_profile_prefix_has_its_kind() {
    for (prefix, kind) in [
        ("global", Profile::Global),
        ("us", Profile::Geo),
        ("eu", Profile::Geo),
        ("apac", Profile::Geo),
        ("jp", Profile::Geo),
        ("au", Profile::Geo),
        ("in", Profile::Geo),
        ("us-gov", Profile::Geo),
        ("ca", Profile::None),
        ("anthropic", Profile::None),
    ] {
        for declared in [Profile::None, Profile::Geo, Profile::Global] {
            let mut b = binding();
            b.model_id = format!("{prefix}.vendor.model");
            b.inference_profile = declared;
            b.residency_policy.allowed_profile_kinds = vec![declared];
            if declared == Profile::Global {
                b.destination_regions = Destinations::Global(GlobalDestinations {
                    as_of: "2026-10-16".into(),
                    any_commercial: true,
                });
                b.residency_policy.allowed_destination_regions = AllowedDestinations::Any(Any::Any);
            }
            let want = if declared == kind {
                Ok(())
            } else {
                Err("profile_kind_mismatch".to_string())
            };
            assert_eq!(b.validate(), want, "{prefix} declared {declared:?}");
        }
    }
}

/// 3.3.2: for kind `none` the destination set is the source region alone.
#[test]
fn a_foundation_model_runs_in_its_own_region_only() {
    for regions in [vec!["eu-west-1"], vec!["eu-central-1", "eu-west-1"], vec![]] {
        let mut b = binding();
        b.residency_policy.allowed_destination_regions = AllowedDestinations::Any(Any::Any);
        b.destination_regions = Destinations::Regions(RegionalDestinations {
            as_of: "2026-10-16".into(),
            regions: regions.iter().map(|r| r.to_string()).collect(),
        });
        assert_eq!(
            b.validate(),
            Err("residency:destinations".into()),
            "{regions:?}"
        );
    }
}

/// 3.4.1 and 3.4.3: the policy's bounds, and the first matching deny rule.
#[test]
fn policy_bounds_and_the_first_matching_deny_rule() {
    let b = binding();
    let rule = policy().allow[0].clone();
    let mut p = policy();
    p.allow = vec![rule.clone(); 200];
    p.deny = vec![rule.clone(); 56];
    p.validate().unwrap();
    p.deny.push(rule.clone());
    assert_eq!(p.validate(), Err("invalid_policy".into()));

    let mut p = policy();
    p.allow[0].wire = Selector::Values(vec![]);
    assert_eq!(p.evaluate(&b), Err("invalid_policy_rule".into()));
    p.allow[0].wire = Selector::All("converse".into());
    assert_eq!(p.evaluate(&b), Err("invalid_policy_rule".into()));

    // A pattern covers the whole string.
    for (region, admitted) in [
        ("eu-central-1", true),
        ("eu-central", false),
        ("central", false),
    ] {
        let mut p = policy();
        p.allow[0].region = region.into();
        assert_eq!(p.evaluate(&b).is_ok(), admitted, "{region}");
    }

    let mut p = policy();
    let mut other = rule.clone();
    other.region = "us-*".into();
    let mut first = rule.clone();
    first.region = "eu-*".into();
    p.deny = vec![other, first, rule];
    let e = p.evaluate(&b).unwrap_err();
    assert!(e.starts_with("policy_denied{index:1,rule:"), "{e}");
    assert!(e.contains(r#""region":"eu-*""#), "{e}");
}

/// 3.9.2: usage times the price table, rounded up to the unit.
#[test]
fn a_charge_is_rounded_up_to_the_unit() {
    let mut b = binding();
    b.pricing.output_per_mtok = dec("0");
    b.pricing.unit_nano_usd = 7_000;
    // 3 USD per million tokens is 3 000 nano-USD per token.
    for (input, units) in [(0, 0), (1, 1), (2, 1), (3, 2), (7, 3), (14, 6), (15, 7)] {
        let usage = json!({"usage":{"inputTokens":input,"outputTokens":9}});
        assert_eq!(
            mapping::charge(&b, &usage),
            Charge::Estimated { units },
            "{input}"
        );
    }
}

/// 3.10: the rows no other test names, each with its table code.
#[test]
fn authentication_kinds_and_other_statuses_have_their_codes() {
    for kind in [
        "InvalidClientTokenId",
        "UnrecognizedClientException",
        "ExpiredTokenException",
        "InvalidSignatureException",
        "SignatureDoesNotMatch",
        "MissingAuthenticationToken",
    ] {
        assert_eq!(mapping::error_code(400, kind), Unauthorized, "{kind}");
    }
    let rows: [(u16, RemoteCode); 9] = [
        (401, Unauthorized),
        (403, Unauthorized),
        (402, MalformedRequest),
        (409, MalformedRequest),
        (413, MalformedRequest),
        (499, MalformedRequest),
        (501, RemoteError),
        (502, RemoteError),
        (504, RemoteError),
    ];
    for (status, code) in rows {
        assert_eq!(mapping::error_code(status, "unknown"), code, "{status}");
    }
}

/// 3.7.3: `none` takes the whole text less ASCII whitespace, and never folds
/// case or searches for a key.
#[test]
fn a_plain_text_answer_loses_only_ascii_whitespace() {
    let mut b = binding();
    b.structured_output = StructuredOutput::None;
    for (text, want) in [
        (" \t\r\nb\n ", Some("b")),
        ("\u{a0}b", Some("\u{a0}b")),
        ("B", Some("B")),
        ("the answer is b", Some("the answer is b")),
        (" \n", None),
    ] {
        let v = json!({"stopReason":"end_turn","output":{"message":{"content":[{"text":text}]}}});
        let got = mapping::response(&b, &serde_json::to_vec(&v).unwrap())
            .unwrap()
            .output;
        assert_eq!(
            got,
            want.map(|w| RawOutput::Label(w.into()))
                .ok_or(MalformedResponse),
            "{text:?}"
        );
    }
}
