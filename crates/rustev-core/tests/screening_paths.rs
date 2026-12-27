//! Every step that builds a model request, against every source of
//! untrusted text: what compiles, and what the requests then hold.
mod common;
use rustev_contract::Identified;
use rustev_contract::definition::*;
use rustev_contract::descriptor::*;
use rustev_contract::generation::PromptTemplate;
use rustev_contract::output::{RankingScores, RawOutput, ScreenUnits};
use rustev_contract::source::SourceDescriptor;
use rustev_core::compile::compile_with_extraction_documents;
use rustev_core::{Compiled, Evaluation, Supplied};
use serde_json::{Value, json};

fn source() -> SourceDescriptor {
    let f = |n: &str| json!({"name":n,"type":{"text":{"max_bytes":32}},"provenance":"third-party","max_grade":"cached","reliability":"reliable","freshness":"not_required"});
    serde_json::from_value(json!({"schema":"rustev.source/1","name":"web","version":"1.0.0","operations":[{"name":"search",
        "cancellation":"acknowledges","request":[{"name":"q","type":{"text":{"max_bytes":64}},"required":true}],
        "max_request_bytes":1024,"item":[f("id"), f("title")],"max_page_items":2,"max_page_bytes":1024,"paging":"offset",
        "cost":{"bounded":{"max_units":3}},"idempotent":true,"cache":"not_cacheable"}]})).unwrap()
}
fn prompt(param: bool) -> PromptTemplate {
    serde_json::from_value(json!({"schema":"rustev.prompt-template/1","id":"item-text","version":"1.0.0",
        "instructions": if param {"Do {{param.t}}."} else {"Do it."},
        "params": if param { json!([{"name":"t","type":{"text":{"max_bytes":64}}}]) } else { json!([]) }})).unwrap()
}
fn step(id: &str, body: Value) -> Value {
    json!({"id":id,"body":body})
}
fn exact(id: &str, op: &str, args: Value) -> Value {
    step(id, json!({"exact":{"op":op,"version":1,"args":args}}))
}
fn ids_of(id: &str, list: &str) -> Value {
    exact(
        id,
        "filter_with_reasons",
        json!({"list":list,"id_field":"id","rules":[]}),
    )
}

struct Src {
    name: &'static str,
    pre: Vec<Value>,
    text: &'static str,
    one: Option<&'static str>,
    ids: Option<&'static str>,
    bound: Option<&'static str>,
    vocab: Option<&'static str>,
}
fn sources() -> Vec<Src> {
    let limits = json!({"max_pages":1,"max_items":2,"max_attempts":1,"retry_on":[],"delay":"none","deadline_share":"0.4","as_of_skew_ms":100});
    let acquire = step(
        "a",
        json!({"acquire":{"source":"web","operation":"search","request":{"q":{"lit":{"text":"tea"}}},"when":"always","limits":limits,"stop":"none","on_failure":"unresolved"}}),
    );
    let widen = step(
        "a",
        json!({"widen":{"item":{"fields":[{"name":"id","type":{"text":{"max_bytes":32}}},{"name":"title","type":{"text":{"max_bytes":32}}}]},
        "sources":[{"source":"web","operation":"search","map":{"id":"id","title":"title"}}],
        "base_request":{"q":{"lit":{"text":"tea"}}},"groups":{"query":["q"]},"protected":["query"],
        "tiers":[{"name":"one","source_index":0,"request_patch":{},"when":"always","relax":[]}],
        "max_tiers":1,"dedupe_key":"id","order":"tier_then_source_rank","stop":"none","on_tier_failure":"continue","limits":limits}}),
    );
    let key = |r: &str| {
        exact(
            "k",
            "compose_key",
            json!({"separator":":","parts":[{"normalize":"exact","value":{"ref":r}},{"normalize":"exact","value":{"lit":{"text":"z"}}}]}),
        )
    };
    let selected = |l: &str| {
        vec![
            ids_of("ids", l),
            step(
                "rk",
                json!({"rank":{"task":"fit","question":"Which?","candidates":"step:ids","items":"none","bind":"c","project":[],"mode":{"listwise":{"scores":"optional"}},"bias":"none","tie_break":"id_ascending","backend":{"min_determinism":"unspecified","artifact":"any","binding":"auto"},"fallback":"none"}}),
            ),
            step(
                "sel",
                json!({"select":{"from":"step:rk","k":2,"backfill":{"from":"step:ids","exclude_selected":true},"on_backend_failure":"backfill_all"}}),
            ),
        ]
    };
    let ext: Value = serde_json::from_str(include_str!(
        "../../rustev-contract/tests/fixtures/extract-step.json"
    ))
    .unwrap();
    let mut x = ext["body"].clone();
    x["extract"]["projection"] = json!(["input:req_c"]);
    x["extract"]["vocabularies"]["feature_vocabulary"] = json!(["pool"]);
    x["extract"]["fallback"] = json!("none");
    x["extract"]["template"] =
        json!({"id":"item-text","digest":prompt(false).id().unwrap(),"params":{}});
    let accept = step(
        "acc",
        json!({"accept_model_derived":{"field":"step:ext/area_name","validate":"none","min_mass":"none","on_fail":"unresolved"}}),
    );
    vec![
        Src {
            name: "input, no entry",
            pre: vec![ids_of("ids", "input:things_u")],
            text: "input:things_u",
            one: Some("input:req_u/text"),
            ids: Some("step:ids"),
            bound: Some("input:things_u"),
            vocab: Some("input:tags_u"),
        },
        Src {
            name: "input, covered",
            pre: vec![ids_of("ids", "input:things_c")],
            text: "input:things_c",
            one: Some("input:req_c/text"),
            ids: Some("step:ids"),
            bound: Some("input:things_c"),
            vocab: None,
        },
        Src {
            name: "exact over covered input",
            pre: vec![key("input:req_c/text")],
            text: "step:k",
            one: Some("step:k"),
            ids: None,
            bound: None,
            vocab: None,
        },
        Src {
            name: "exact over uncovered input",
            pre: vec![key("input:req_u/text")],
            text: "step:k",
            one: Some("step:k"),
            ids: None,
            bound: None,
            vocab: None,
        },
        Src {
            name: "input map keys, no entry",
            pre: vec![],
            text: "input:map_u",
            one: None,
            ids: None,
            bound: None,
            vocab: None,
        },
        Src {
            name: "acquire",
            pre: vec![acquire.clone(), ids_of("ids", "step:a/items")],
            text: "step:a/items",
            one: None,
            ids: Some("step:ids"),
            bound: Some("step:a/items"),
            vocab: None,
        },
        Src {
            name: "widen",
            pre: vec![widen],
            text: "step:a/items",
            one: None,
            ids: None,
            bound: None,
            vocab: None,
        },
        Src {
            name: "exact over acquire",
            pre: vec![
                acquire,
                exact(
                    "j",
                    "join_keyed",
                    json!({"left":"step:a/items","right":"input:map_t","key":"id"}),
                ),
            ],
            text: "step:j",
            one: None,
            ids: None,
            bound: None,
            vocab: None,
        },
        Src {
            name: "filter ids, no entry",
            pre: vec![ids_of("ids", "input:things_u")],
            text: "step:ids/eligible",
            one: None,
            ids: None,
            bound: None,
            vocab: None,
        },
        Src {
            name: "filter ids, covered",
            pre: vec![ids_of("ids", "input:things_c")],
            text: "step:ids/eligible",
            one: None,
            ids: None,
            bound: None,
            vocab: None,
        },
        Src {
            name: "selected ids, no entry",
            pre: selected("input:things_u"),
            text: "step:sel",
            one: None,
            ids: Some("step:sel"),
            bound: Some("input:things_u"),
            vocab: None,
        },
        Src {
            name: "selected ids, covered",
            pre: selected("input:things_c"),
            text: "step:sel",
            one: None,
            ids: Some("step:sel"),
            bound: Some("input:things_c"),
            vocab: None,
        },
        Src {
            name: "accepted extracted text",
            pre: vec![step("ext", x), accept],
            text: "step:acc",
            one: Some("step:acc"),
            ids: None,
            bound: None,
            vocab: None,
        },
    ]
}
fn sinks(s: &Src) -> Vec<(&'static str, bool, Value)> {
    let backend = json!({"min_determinism":"unspecified","artifact":"any","binding":"auto"});
    let semantic = |project: Value, for_each: Value| {
        let mut v = serde_json::to_value(common::semantic(
            Operation::Classify,
            "synthetic/1",
            "choose",
            &["a", "b"],
            RequiredKind::Label,
            &[],
        ))
        .unwrap();
        v["project"] = project;
        v["for_each"] = for_each;
        json!({"semantic": v})
    };
    let fixture: Value = serde_json::from_str(include_str!(
        "../../rustev-contract/tests/fixtures/generate-step.json"
    ))
    .unwrap();
    let generate = |projection: Value, for_each: Value, param: Option<&str>| {
        let mut g = fixture["body"].clone();
        let b = &mut g["generate"];
        b["when"] = json!("any_propose");
        b["for_each"] = for_each;
        b["projection"] = projection;
        b["carry"] = json!([]);
        b["template"] = json!({"id":"item-text","digest":prompt(param.is_some()).id().unwrap(),"params": param.map_or(json!({}), |r| json!({"t":r}))});
        b["backstop"]["fields"] =
            json!({"headline":{"text":"An option"},"why":{"text":"A useful choice."}});
        g
    };
    let ext: Value = serde_json::from_str(include_str!(
        "../../rustev-contract/tests/fixtures/extract-step.json"
    ))
    .unwrap();
    let extract = |projection: &str, vocab: Value, param: Option<&str>| {
        let mut x = ext["body"].clone();
        let b = &mut x["extract"];
        b["projection"] = json!([projection]);
        b["vocabularies"]["feature_vocabulary"] = vocab;
        b["fallback"] = json!("none");
        b["template"] = json!({"id":"item-text","digest":prompt(param.is_some()).id().unwrap(),"params": param.map_or(json!({}), |r| json!({"t":r}))});
        x
    };
    let rank = |project: Value, candidates: &str, items: Value| {
        json!({"rank":{"task":"fit","question":"Which?","candidates":candidates,"items":items,"bind":"c","project":project,
        "mode":{"listwise":{"scores":"optional"}},"bias":"none","tie_break":"id_ascending","backend":backend,"fallback":"none"}})
    };
    let list = |l: &str| json!({"list":{"list":l,"id_field":"id"}});
    let mut out = vec![
        (
            "semantic: project",
            false,
            semantic(json!([s.text]), json!([])),
        ),
        (
            "rank: project",
            false,
            rank(json!([s.text]), "step:trusted", json!("none")),
        ),
        (
            "generate: projection",
            false,
            generate(json!([s.text]), json!("none"), None),
        ),
        (
            "extract: projection",
            false,
            extract(s.text, json!(["pool"]), None),
        ),
    ];
    if let Some(one) = s.one {
        out.push((
            "generate: template param",
            true,
            generate(json!([]), json!("none"), Some(one)),
        ));
        out.push((
            "extract: template param",
            true,
            extract("input:trusted_text", json!(["pool"]), Some(one)),
        ));
    }
    if let Some(v) = s.vocab {
        out.push((
            "extract: vocabulary",
            false,
            extract("input:trusted_text", json!({"input":v}), None),
        ));
    }
    if let Some(ids) = s.ids {
        out.push((
            "semantic: for_each ids",
            false,
            semantic(json!([]), json!([{"over":ids,"bind":"c","items":"none"}])),
        ));
        out.push((
            "rank: candidate ids",
            false,
            rank(json!([]), ids, json!("none")),
        ));
        out.push((
            "generate: for_each ids",
            false,
            generate(
                json!([]),
                json!({"over":ids,"bind":"c","items":"none","max_items":{"literal":2}}),
                None,
            ),
        ));
        if let Some(b) = s.bound {
            out.push((
                "semantic: bound items",
                false,
                semantic(
                    json!(["bind:c"]),
                    json!([{"over":ids,"bind":"c","items":list(b)}]),
                ),
            ));
            out.push((
                "rank: bound items",
                false,
                rank(json!(["bind:c"]), ids, list(b)),
            ));
            out.push((
                "generate: bound items",
                false,
                generate(
                    json!(["bind:c/title"]),
                    json!({"over":ids,"bind":"c","items":list(b),"max_items":{"literal":2}}),
                    None,
                ),
            ));
        }
    }
    out
}
fn definition(steps: Vec<Value>) -> Result<Definition, String> {
    let rec = |n: u64| json!({"list":{"item":{"record":{"fields":[{"name":"id","type":{"text":{"max_bytes":32}}},{"name":"title","type":{"text":{"max_bytes":32}}}]}},"max_items":n}});
    let req = json!({"record":{"fields":[{"name":"text","type":{"text":{"max_bytes":32}}}]}});
    let input = |n: &str, t: Value, p: &str| json!({"name":n,"type":t,"provenance":[p],"freshness":"not_required"});
    let map = json!({"map":{"key_max_bytes":32,"value":"integer","max_entries":2}});
    let entry = |id: &str, f: &str, item: Value, block: &str| json!({"id":id,"fields":[f],"item_id":item,"screener":"screen","on_block":block,"address":"computed","on_unavailable":"fail_closed"});
    let v = json!({"schema":"rustev.definition/2","name":"probe","package":"synthetic","version":"1.0.0","inputs":[
        input("req_u",req.clone(),"user-supplied"), input("req_c",req,"user-supplied"), input("trusted",rec(2),"system-of-record"), input("trusted_text",json!({"text":{"max_bytes":32}}),"system-of-record"),
        input("things_u",rec(2),"third-party"), input("things_c",rec(2),"third-party"), input("tags_u",json!({"list":{"item":{"text":{"max_bytes":32}},"max_items":2}}),"third-party"),
        input("map_u",map.clone(),"third-party"), input("map_t",map,"system-of-record")],
        "steps":steps,"policy":{"on_unresolved":[],"rules":[{"id":"ok","when":"always","then":{"propose":{"action":"recommend","params":[]}}}],"adjustments":[]},
        "limits":{"max_semantic_requests":200,"on_excess":"refuse","max_projection_bytes":16777216,"distribution_tolerance":"0.01","deadline_ms":1000,"acquisition":{"max_calls":4,"max_items":4,"max_bytes":8192}},
        "screening":{"max_text_units":90,"entries":[entry("req","input:req_c/text",json!("none"),"drop_field"),
            entry("title","input:things_c[]/title",json!({"field":"id"}),"drop_text"), entry("id","input:things_c[]/id",json!({"field":"id"}),"drop_item")]}});
    serde_json::from_value(v).map_err(|e| e.to_string())
}
fn backends() -> Vec<BackendDescriptor> {
    let named = |id: &str, op: OperationSupport| {
        let mut b = common::label_only();
        b.backend_id = id.into();
        b.input_limit.max_bytes = 1 << 24;
        b.operations = vec![op];
        b
    };
    let mut screen = common::support(Operation::Proposition, OutputKind::Screen, 2);
    screen.screen = Some(serde_json::from_value(json!({"policy_version":"s/1","categories":["x"],"max_text_bytes":48,"text_unit_bytes":16})).unwrap());
    let mut label = common::label_only();
    label.input_limit.max_bytes = 1 << 24;
    let mut ranker = common::linear_head();
    ranker.input_limit.max_bytes = 1 << 24;
    ranker.ranking = Some(serde_json::from_value(json!({"modes":["listwise"],"max_candidates":1024,"listwise_scores":"optional","listwise_partial":"possible"})).unwrap());
    vec![
        named("screen", screen),
        label,
        ranker,
        named(
            "writer",
            common::support(
                Operation::Generate,
                OutputKind::TextRecord {
                    structure: TextStructure::JsonSchema,
                    max_output_bytes: 4096,
                    languages: vec!["en-GB".into()],
                    streaming: false,
                },
                32,
            ),
        ),
        named(
            "reader",
            common::support(
                Operation::Extract,
                OutputKind::TypedRecord {
                    structure: TextStructure::JsonSchema,
                    max_output_bytes: 65536,
                    max_options: 32,
                    option_logprobs: true,
                },
                32,
            ),
        ),
    ]
}
/// LEAKT marks text, LEAKI an item id. Mode 0 blocks text and passes ids, 1 is the reverse,
/// 2 has no screener, and 3 has lists whose items share one id, so none can be screened.
fn run(c: &Compiled, mode: u8) -> String {
    let block_ids = mode == 1;
    use ProvenanceClass as P;
    let e = |n: &str, v: Value, p: P| common::entry(n, v, p, common::NOW);
    let second = if mode == 3 { "LEAKI1" } else { "LEAKI2" };
    let things = json!([{"id":"LEAKI1","title":"LEAKT1"},{"id":second,"title":"LEAKT2"}]);
    let trusted = json!([{"id":"a","title":"x"},{"id":"b","title":"y"}]);
    let snap = common::snapshot(vec![
        e("req_u", json!({"text":"LEAKT"}), P::UserSupplied),
        e("req_c", json!({"text":"LEAKT"}), P::UserSupplied),
        e("trusted", trusted, P::SystemOfRecord),
        e("trusted_text", json!("fine"), P::SystemOfRecord),
        e("things_u", things.clone(), P::ThirdParty),
        e("things_c", things.clone(), P::ThirdParty),
        e("tags_u", json!(["LEAKT1", "LEAKT2"]), P::ThirdParty),
        e("map_u", json!({"LEAKT":1}), P::ThirdParty),
        e("map_t", json!({"LEAKI1":1,"LEAKI2":2}), P::SystemOfRecord),
    ]);
    let mut ev = Evaluation::start(
        c,
        &snap,
        rustev_contract::time::Timestamp::from_ms(common::NOW).unwrap(),
    )
    .unwrap();
    let mut early = false;
    let mut seen: Vec<String> = vec![];
    let model = |ev: &Evaluation<'_>, r: &rustev_core::SemanticRequest| {
        ev.extraction_request(&r.step)
            .map(|x| serde_json::to_string(x).unwrap())
            .unwrap_or_else(|| String::from_utf8_lossy(&r.projection).into())
    };
    for _ in 0..40 {
        for p in ev.pending_acquisitions() {
            let page = json!({"schema":"rustev.acquisition-page/1","request":p.request_id,"as_of_ms":common::NOW,"items":things,"next":"none"});
            ev.supply_page(
                &p.step,
                p.tier_index,
                p.page_index,
                &serde_json::to_vec(&page).unwrap(),
            )
            .unwrap();
        }
        let pending = ev.pending();
        if pending.is_empty() && ev.pending_acquisitions().is_empty() {
            break;
        }
        let screening = pending.iter().any(|r| r.step.starts_with("screen:"));
        for r in &pending {
            if r.step == "model" {
                early |= screening;
                seen.push(model(&ev, r));
            }
        }
        // Verdicts first, so that a request listed beside them is shown again after them.
        let Some(r) = pending
            .iter()
            .find(|r| r.step.starts_with("screen:"))
            .or(pending.first())
        else {
            continue;
        };
        let out = if mode == 2 && r.step.starts_with("screen:") {
            Supplied::Failed(rustev_contract::judgment::Unresolved::BackendUnavailable {
                detail: "down".into(),
            })
        } else if r.step.starts_with("screen:") {
            let blocked = r.step.starts_with("screen:id") == block_ids;
            Supplied::Output(RawOutput::Screen {
                blocked,
                categories: if blocked { vec!["x".into()] } else { vec![] },
                units: ScreenUnits::NotReported,
            })
        } else if r.step == "ext" {
            Supplied::Output(RawOutput::TypedRecord {
                fields: [("area_name".to_string(), json!("LEAKT LEAKI"))].into(),
                logprobs: vec![],
                provider_reported: Default::default(),
            })
        } else if ev.extraction_request(&r.step).is_some() {
            Supplied::Output(RawOutput::TypedRecord {
                fields: Default::default(),
                logprobs: vec![],
                provider_reported: Default::default(),
            })
        } else if String::from_utf8_lossy(&r.projection).contains("listwise") {
            Supplied::Output(RawOutput::Ranking {
                ids: if r.step == "rk" {
                    vec!["LEAKI1".into(), "LEAKI2".into()]
                } else {
                    vec![]
                },
                scores: RankingScores::None,
            })
        } else {
            Supplied::Output(RawOutput::Label("a".into()))
        };
        if let Err(e) = ev.supply(&r.step, &r.instance, out) {
            return format!("driver: {e:?}");
        }
    }
    if c.plan
        .definition
        .steps
        .iter()
        .any(|s| matches!(s.body, StepBody::Generate(_)))
    {
        match ev.begin_generation("d") {
            Ok(g) => {
                for r in g.pending() {
                    seen.push(serde_json::to_string(&r.document).unwrap());
                }
            }
            Err(e) => return format!("generation: {e:?}"),
        }
    }
    let mark = ["LEAKT", "LEAKI", "LEAK", "LEAK"][mode as usize];
    let any = seen.iter().any(|s| s.contains(mark));
    format!(
        "{}{}",
        if seen.is_empty() {
            "no request"
        } else if any {
            "HOLDS TEXT"
        } else {
            "withheld"
        },
        if early { ", listed before verdict" } else { "" }
    )
}
#[test]
fn matrix() {
    let mut failures = vec![];
    for s in sources() {
        for (to, param, body) in sinks(&s) {
            let mut steps = vec![ids_of("trusted", "input:trusted")];
            steps.extend(s.pre.clone());
            steps.push(step("model", body));
            let used = steps
                .iter()
                .any(|s| s["body"].get("acquire").is_some() || s["body"].get("widen").is_some());
            let r = definition(steps).and_then(|mut d| {
                if !used {
                    d.limits.acquisition = None;
                }
                let src = [source()];
                let src: &[_] = if used { &src } else { &[] };
                compile_with_extraction_documents(
                    &d,
                    &backends(),
                    &[],
                    src,
                    None,
                    &[prompt(param), prompt(false)][..if param
                        && s.name != "accepted extracted text"
                    {
                        1
                    } else {
                        2
                    }],
                    &[],
                )
                .map_err(|e| format!("{:?}: {}", e.category, e.detail))
            });
            let row = match r {
                Err(e) => format!("refused | {}", e.chars().take(110).collect::<String>()),
                Ok(c) => {
                    let f = |b| run(&c, b);
                    format!(
                        "compiles | text blocked: {} | id blocked: {} | screener down: {} | ids repeated: {}",
                        f(0),
                        f(1),
                        f(2),
                        f(3)
                    )
                }
            };
            let row = format!("{} | {to} | {row}", s.name);
            println!("ROW {row}");
            // Text a model extracted from input that passed screening is
            // model-derived; this check does not cover it.
            let accepted = s.name == "accepted extracted text";
            let untrusted = ["no entry", "uncovered", "acquire", "widen"]
                .iter()
                .any(|n| s.name.contains(n));
            if (untrusted && row.contains("| compiles"))
                || (!accepted && row.contains("HOLDS"))
                || row.contains("driver:")
                || row.contains("generation:")
            {
                failures.push(row);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Spec 035 3.6.1: the generation and extraction records name the source as
/// unresolved when its list cannot be screened, and no request is listed.
#[test]
fn a_list_that_cannot_be_screened_is_an_unresolved_source() {
    use rustev_contract::extraction::AbsenceReason;
    use rustev_contract::extraction_results::ExtractionRequestOutcome;
    use rustev_contract::generation_result::{GenerationSkipReason, GenerationState};
    use rustev_contract::judgment::Unresolved;
    let src = sources()
        .into_iter()
        .find(|s| s.name == "input, covered")
        .unwrap();
    for sink in ["generate: projection", "extract: projection"] {
        let (_, _, body) = sinks(&src).into_iter().find(|s| s.0 == sink).unwrap();
        let mut d = definition(vec![step("model", body)]).unwrap();
        d.limits.acquisition = None;
        let c = compile_with_extraction_documents(
            &d,
            &backends(),
            &[],
            &[],
            None,
            &[prompt(false)],
            &[],
        )
        .unwrap();
        for (second, usable) in [("b", true), ("a", false)] {
            use ProvenanceClass as P;
            let e = |n: &str, v: Value, p: P| common::entry(n, v, p, common::NOW);
            let list = json!([{"id":"a","title":"x"},{"id":second,"title":"y"}]);
            let snap = common::snapshot(vec![
                e("req_u", json!({"text":"t"}), P::UserSupplied),
                e("req_c", json!({"text":"t"}), P::UserSupplied),
                e("trusted", list.clone(), P::SystemOfRecord),
                e("trusted_text", json!("t"), P::SystemOfRecord),
                e("things_u", list.clone(), P::ThirdParty),
                e("things_c", list, P::ThirdParty),
                e("tags_u", json!(["t"]), P::ThirdParty),
                e("map_u", json!({"t":1}), P::ThirdParty),
                e("map_t", json!({"a":1}), P::SystemOfRecord),
            ]);
            let mut ev = Evaluation::start(&c, &snap, common::ts(common::NOW)).unwrap();
            while let Some(r) = ev
                .pending()
                .into_iter()
                .find(|r| r.step.starts_with("screen:"))
            {
                let pass = RawOutput::Screen {
                    blocked: false,
                    categories: vec![],
                    units: ScreenUnits::NotReported,
                };
                ev.supply(&r.step, &r.instance, Supplied::Output(pass))
                    .unwrap();
            }
            if sink.starts_with("extract") {
                assert_eq!(ev.pending().len(), usize::from(usable), "{sink}");
                if !usable {
                    let (_, e) = ev.finish("d").unwrap();
                    assert_eq!(
                        e.extraction.unwrap()[0].request_outcome,
                        ExtractionRequestOutcome::Withheld {
                            reason: AbsenceReason::SourceUnavailable
                        }
                    );
                }
                continue;
            }
            let g = ev.begin_generation("d").unwrap();
            assert_eq!(g.pending().len(), usize::from(usable), "{sink}");
            if !usable {
                let (_, _, text) = g.finish().unwrap();
                let GenerationState::Skipped {
                    reason:
                        GenerationSkipReason::SourceUnresolved(Unresolved::InvalidInput {
                            fields, ..
                        }),
                } = &text.unwrap().steps[0].state
                else {
                    panic!("the step has no unresolved source")
                };
                assert_eq!(fields, &["things_c".to_string()]);
            }
        }
    }
}
