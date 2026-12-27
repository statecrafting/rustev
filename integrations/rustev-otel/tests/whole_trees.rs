//! Spec 028, 3.7.3, 3.8.4 and 3.10.2: an exchange record joins each member
//! whose decision is still to come, and each tree of a batch is counted by
//! what happened to it. SYNTHETIC only.

mod common;

use std::sync::Arc;

use common::host::{Trees, settle};
use common::*;
use rustev_contract::remote::ExchangeRecord;
use rustev_contract::run::RunRecord;
use rustev_core::seams::{BoxFuture, EvidenceSink};
use rustev_otel::context::JoinBuffer;
use rustev_otel::sink::loss;
use rustev_otel::{
    AckMode, DecisionTelemetry, ExportError, JsonlExporter, OtelSink, SeededIds, SinkConfig,
    SystemClock, TelemetryExporter, jsonl,
};

/// The support record as decision `tag`, with its own attempt ids.
fn decision(tag: &str) -> RunRecord {
    let mut r = record("support");
    r.decision_id = format!("decision-{tag}");
    for a in r.requests.iter_mut().flat_map(|q| &mut q.attempts) {
        a.attempt_id = format!("{}-{tag}", a.attempt_id);
    }
    r
}

/// One exchange record whose members are the first attempt of each record.
fn shared(records: &[&RunRecord]) -> ExchangeRecord {
    let mut x = (**exchanges().values().next().unwrap()).clone();
    let member = x.members[0].clone();
    x.members = records
        .iter()
        .map(|r| {
            let mut m = member.clone();
            m.attempt_id = r.requests[0].attempts[0].attempt_id.clone();
            m
        })
        .collect();
    x
}

fn sink(ack: AckMode, exporter: Arc<dyn TelemetryExporter>) -> OtelSink {
    let config = SinkConfig {
        key: Some(test_key()),
        ack,
        ..SinkConfig::default()
    };
    let clock = Arc::new(SystemClock::default());
    OtelSink::with_parts(config, exporter, clock, Box::new(SeededIds::new(b"w"))).unwrap()
}

#[tokio::test]
async fn an_exchange_record_joins_each_member_still_to_come() {
    let (one, two) = (decision("one"), decision("two"));
    // Recorded before both, after the first, after both.
    for (recorded_after, joined, unjoined) in [
        (0, [true, true], 0),
        (1, [false, true], 1),
        (2, [false, false], 1),
    ] {
        let ex = Arc::new(Trees::default());
        let s = sink(AckMode::Accepted, ex.clone());
        for (i, r) in [&one, &two].into_iter().enumerate() {
            if i == recorded_after {
                s.record_exchange(&shared(&[&one, &two]));
            }
            s.deliver(r).await.unwrap();
            settle(&s).await;
        }
        if recorded_after == 2 {
            s.record_exchange(&shared(&[&one, &two]));
        }
        let trees = ex.0.lock().unwrap();
        let got: Vec<bool> = trees
            .iter()
            .map(|t| {
                let mut keys = t.lines.iter().flat_map(|l| l.attributes.keys());
                keys.any(|k| k.starts_with("rustev.exchange."))
            })
            .collect();
        assert_eq!(got, joined, "{recorded_after}");
        assert_eq!(s.stats().exchange_unjoined, unjoined, "{recorded_after}");
    }
}

/// A record is counted once, whether it was late for one member or for all
/// of them, or expired.
#[test]
fn an_unjoined_exchange_record_is_counted_once() {
    let (one, two) = (decision("one"), decision("two"));
    let id = |r: &RunRecord| r.requests[0].attempts[0].attempt_id.clone();
    for late in [true, false] {
        let mut b = JoinBuffer::new(4, 100);
        if late {
            b.take(&[&id(&one)]);
        }
        let first = b.insert(shared(&[&one, &two]), 0);
        let counted = u64::from(first == rustev_otel::context::Joined::Unjoined);
        assert_eq!(counted, u64::from(late));
        assert_eq!(b.expire(99), 0);
        assert_eq!(counted + b.expire(100), 1, "{late}");
        assert!(b.take(&[&id(&two)]).is_empty());
    }
}

#[tokio::test]
async fn a_full_file_loses_only_the_trees_it_did_not_take() {
    let records = [decision("1"), decision("2"), decision("3"), decision("4")];
    let probe = Arc::new(Trees::default());
    let s = sink(AckMode::Accepted, probe.clone());
    s.deliver(&records[0]).await.unwrap();
    settle(&s).await;
    let tree = jsonl::encode(&probe.0.lock().unwrap()[0].lines)
        .unwrap()
        .len() as u64;

    let path = std::env::temp_dir().join(format!("rustev-otel-trees-{}", std::process::id()));
    for (room, written) in [(5, 4), (2, 2), (0, 0)] {
        let _ = std::fs::remove_file(&path);
        let file = JsonlExporter::open(&path, tree * room + tree / 2).unwrap();
        let s = sink(AckMode::Exported, Arc::new(file));
        // All four are queued before the worker of this one-thread runtime
        // takes its batch.
        let (a, b, c, d) = tokio::join!(
            s.deliver(&records[0]),
            s.deliver(&records[1]),
            s.deliver(&records[2]),
            s.deliver(&records[3]),
        );
        let delivered: Vec<bool> = [&a, &b, &c, &d].map(|r| r.is_ok()).to_vec();
        let want: Vec<bool> = (0..4).map(|i| i < written).collect();
        assert_eq!(delivered, want, "{a:?} {b:?} {c:?} {d:?}");
        let lines = std::fs::read_to_string(&path).unwrap().lines().count();
        assert_eq!(lines, 12 * written);
        let st = s.stats();
        assert_eq!(st.spans.exported, 12 * written as u64);
        let lost = (4 - written) as u64;
        let of = |m: &std::collections::BTreeMap<&'static str, u64>| {
            m.get(loss::FILE_FULL).copied().unwrap_or(0)
        };
        assert_eq!(of(&st.spans.lost), 12 * lost);
        assert_eq!(of(&st.decisions_lost), lost);
        assert!(st.spans.conserved(), "{st:?}");
    }
    let _ = std::fs::remove_file(&path);
}

/// Answers for the first tree of each batch only.
struct FirstOnly;

impl TelemetryExporter for FirstOnly {
    fn export<'a>(&'a self, _: &'a [DecisionTelemetry]) -> BoxFuture<'a, Result<(), ExportError>> {
        Box::pin(async { Ok(()) })
    }
    fn export_trees<'a>(
        &'a self,
        _: &'a [DecisionTelemetry],
    ) -> BoxFuture<'a, Vec<Result<(), ExportError>>> {
        Box::pin(async { vec![Ok(())] })
    }
}

#[tokio::test]
async fn a_tree_without_an_answer_is_not_counted_as_exported() {
    let (one, two) = (decision("one"), decision("two"));
    let s = sink(AckMode::Exported, Arc::new(FirstOnly));
    let (a, b) = tokio::join!(s.deliver(&one), s.deliver(&two));
    assert!(a.is_ok() && b.is_err(), "{a:?} {b:?}");
    let st = s.stats();
    assert_eq!(st.spans.exported, 12);
    assert_eq!(st.spans.lost[loss::EXPORT_FAILED], 12);
    assert!(st.spans.conserved(), "{st:?}");
}
