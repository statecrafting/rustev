//! Spec 044, 3.2: concurrent duplicate suppression, one test per waiter row
//! of section 5. SYNTHETIC fixtures only; the clock is manual and progress
//! comes only from polling. The decisions run on tasks the test starts; the
//! runtime spawns none, which `alive` checks.

mod common;

use std::sync::Arc;

use common::*;
use rustev_contract::execution::{CostPolicy, Delay, ExecutionPolicy, FailureClass};
use rustev_contract::optimization::{
    EvictionOrder, MemoryCachePolicy, OptimizationAdmission, OptimizationMechanism,
    OptimizationOutcome, OptimizationPolicy, SharedCallPolicy, SharedChargeAllocation, SharedLeave,
    SharedRecord, SharedRole,
};
use rustev_contract::run::{
    AttemptEnd, CancelAnswer, Cancellation, Charge, CostBound, CostModel, RemoteState,
    RequestRecord, RequestResult,
};
use rustev_core::seams::{AdapterFailure, CancelSignal};
use rustev_runtime::{Completion, Decided};

fn policy(max_waiters: u32, admission: OptimizationAdmission) -> ExecutionPolicy {
    let mut p = execution(CostPolicy::Hard { max_units: 100 }, vec![]);
    p.optimization = Some(OptimizationPolicy {
        key_schema_version: 1,
        cache_namespace_version: 1,
        admission,
        expiry: rustev_contract::optimization::ExpiryBasis::InjectedRuntimeTime,
        batch: None,
        memory_cache: None,
        shared_calls: Some(SharedCallPolicy {
            max_shared_calls: 8,
            max_waiters_per_call: max_waiters,
            allocation: SharedChargeAllocation::FinalOwner,
        }),
        persistent_cache: None,
        decision_cache: None,
    });
    p
}

/// Tasks alive on this runtime: only the decisions the test started.
fn alive() -> usize {
    tokio::runtime::Handle::current()
        .metrics()
        .num_alive_tasks()
}

struct Shared {
    rig: Rig,
    plan: Arc<rustev_runtime::PreparedPlan>,
    head: Arc<Scripted>,
}

fn shared(max_waiters: u32, on: OnCancel) -> Shared {
    shared_with(max_waiters, on, 8)
}

/// The same with `permits` attempts of the backend at once.
fn shared_with(max_waiters: u32, on: OnCancel, permits: usize) -> Shared {
    let head = gate_all(linear_head())
        .with_on_cancel(on)
        .with_cost(CostModel::Bounded, CostBound::Bounded { max_units: 5 });
    let rig = rig(config(4, 0, 3), &[(head.clone(), permits)]);
    let plan = Arc::new(
        rig.rt
            .prepare(support_compiled(Some(&policy(
                max_waiters,
                OptimizationAdmission::Refuse,
            ))))
            .unwrap(),
    );
    Shared { rig, plan, head }
}

fn part(r: &RequestRecord) -> &SharedRecord {
    let o = r.optimization.as_ref().expect("an optimization record");
    assert_eq!(o.mechanism, OptimizationMechanism::SharedCall);
    o.shared.as_ref().expect("a shared record")
}

fn judged(d: &Decided) {
    assert!(
        matches!(d.completion, Completion::Judged(_)),
        "{:?}",
        d.completion
    );
}

#[tokio::test(flavor = "current_thread")]
async fn equivalent_concurrent_requests_share_one_attempt() {
    let s = shared(4, OnCancel::Ignore);
    let (c1, c2) = (CancelSignal::new(), CancelSignal::new());
    let d1 = start(&s.rig, &s.plan, "d1", &c1);
    until(|| s.head.gated().len() == 3).await;
    let d2 = start(&s.rig, &s.plan, "d2", &c2);
    settle().await;
    // d2 joined all three: no attempt of its own, and no task spawned.
    assert_eq!(s.head.gated().len(), 3);
    assert_eq!(alive(), 2);
    assert_eq!(release_all(&s.head), 3);
    let (d1, d2) = (decided(done(d1).await), decided(done(d2).await));
    judged(&d1);
    assert_eq!(d1.completion, d2.completion);
    assert_eq!(s.head.dispatched().len(), 3);
    for (led, joined) in d1.record.requests.iter().zip(&d2.record.requests) {
        let (l, j) = (part(led), part(joined));
        assert_eq!((l.role, j.role), (SharedRole::Led, SharedRole::Joined));
        assert!(l.final_owner && !j.final_owner);
        assert_eq!(l.shared_call_id, j.shared_call_id);
        assert_eq!(l.attempt_id, led.attempts[0].attempt_id);
        assert_eq!(j.attempt_id, l.attempt_id);
        // Opaque ids: a digest and per-call waiter numbers, never a
        // decision id.
        assert!(j.shared_call_id.starts_with("sha256:"));
        assert!(j.waiter_id.starts_with("waiter/") && l.waiter_id.starts_with("waiter/"));
        // The joiner's output names the shared attempt as its origin.
        let jo = joined.optimization.as_ref().unwrap();
        assert_eq!(jo.outcome, OptimizationOutcome::Hit);
        assert_eq!(jo.source_attempt_id.as_deref(), Some(l.attempt_id.as_str()));
        assert!(joined.attempts.is_empty());
        assert_eq!(joined.result, led.result);
    }
    // One payer: the leader settles every observed unit, the joiner none.
    assert_eq!((d1.record.cost.observed, d2.record.cost.observed), (3, 0));
    assert_eq!(d2.record.cost.liability, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn the_dispatching_waiter_cancels_and_hands_off_to_the_joiner() {
    let s = shared(4, OnCancel::Stop(Charge::Observed { units: 9 }));
    let (c1, c2) = (CancelSignal::new(), CancelSignal::new());
    let d1 = start(&s.rig, &s.plan, "d1", &c1);
    until(|| s.head.gated().len() == 3).await;
    let d2 = start(&s.rig, &s.plan, "d2", &c2);
    settle().await;
    c1.raise();
    // d1 returns at once, with no charge and without waiting for the attempt.
    let d1 = decided(done(d1).await);
    assert_eq!(d1.completion, Completion::Cancelled);
    assert_eq!(d1.record.cost.observed, 0);
    assert_eq!(d1.record.cost.liability, 0);
    for r in &d1.record.requests {
        let p = part(r);
        assert_eq!(p.left, Some(SharedLeave::Cancelled));
        assert!(p.handed_off_to.is_some() && !p.final_owner);
        assert!(r.attempts.is_empty());
    }
    // The attempt was not cancelled: it completes for d2, its new owner.
    assert!(
        !s.head
            .events()
            .iter()
            .any(|e| matches!(e, Event::CancelSeen(_)))
    );
    assert_eq!(s.head.gated().len(), 3);
    assert_eq!(alive(), 1);
    assert_eq!(release_all(&s.head), 3);
    let d2 = decided(done(d2).await);
    judged(&d2);
    for (left, r) in d1.record.requests.iter().zip(&d2.record.requests) {
        let p = part(r);
        assert!(p.final_owner);
        assert_eq!(p.received_from, part(left).waiter_id.clone().into());
        assert_eq!(part(left).handed_off_to.as_ref(), Some(&p.waiter_id));
        assert_eq!(r.attempts.len(), 1);
        assert!(r.attempts[0].attempt_id.starts_with("d1/"));
    }
    assert_eq!(d2.record.cost.observed, 3);
}

/// One decision alone in its shared calls: it is the last waiter.
async fn last_waiter(on: OnCancel, deadline: bool) -> Decided {
    let s = shared(4, on);
    let c = CancelSignal::new();
    let mut req = request("d1");
    if deadline {
        req.deadline_ms = Some(50);
    }
    let d1 = start_req(&s.rig, &s.plan, req, &c);
    until(|| s.head.gated().len() == 3).await;
    if deadline {
        s.rig.clock.advance(50);
    } else {
        c.raise();
    }
    let d = decided(done(d1).await);
    assert_eq!(alive(), 0);
    d
}

#[tokio::test(flavor = "current_thread")]
async fn the_last_waiter_cancels_polls_once_and_records_the_answer() {
    let d = last_waiter(OnCancel::Stop(Charge::Observed { units: 2 }), false).await;
    assert_eq!(d.completion, Completion::Cancelled);
    for r in &d.record.requests {
        let a = &r.attempts[0];
        assert_eq!(a.end, AttemptEnd::Cancelled);
        assert_eq!(
            a.cancellation,
            Cancellation::Requested {
                answer: CancelAnswer::Stopped
            }
        );
        assert_eq!(a.cost.charge, Charge::Observed { units: 2 });
        assert_eq!(part(r).left, Some(SharedLeave::Cancelled));
        assert!(part(r).final_owner);
    }
    assert_eq!(d.record.cost.observed, 6);

    // An answer that confirms no remote stop: possibly continuing, unknown
    // liability.
    let d = last_waiter(OnCancel::Unconfirmed, false).await;
    for r in &d.record.requests {
        let a = &r.attempts[0];
        assert_eq!(
            a.cancellation,
            Cancellation::Requested {
                answer: CancelAnswer::Unconfirmed
            }
        );
        assert_eq!(a.remote, RemoteState::PossiblyContinuing);
        assert_eq!(a.cost.charge, Charge::Unknown);
    }
    assert_eq!(d.record.cost.liability, 15);

    // No answer to the one poll: possibly continuing, unknown liability.
    let d = last_waiter(OnCancel::Ignore, false).await;
    for r in &d.record.requests {
        let a = &r.attempts[0];
        assert_eq!(
            a.cancellation,
            Cancellation::Requested {
                answer: CancelAnswer::NotObserved
            }
        );
        assert_eq!(a.remote, RemoteState::PossiblyContinuing);
        assert_eq!(a.cost.charge, Charge::Unknown);
    }
    assert_eq!(d.record.cost.liability, 15);
}

#[tokio::test(flavor = "current_thread")]
async fn the_last_waiters_deadline_ends_it_as_deadline_exceeded() {
    let d = last_waiter(OnCancel::Stop(Charge::Observed { units: 1 }), true).await;
    for r in &d.record.requests {
        // The attempt's own limit is the dispatched deadline, the leader's,
        // so the attempt may end at it before the waiter leaves.
        assert!(matches!(part(r).left, None | Some(SharedLeave::Deadline)));
        assert_eq!(r.attempts[0].end, AttemptEnd::Deadline);
        assert!(matches!(
            r.result,
            RequestResult::Failed(rustev_contract::judgment::Unresolved::DeadlineExceeded)
        ));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_dropped_owner_hands_off_and_a_dropped_last_waiter_abandons() {
    let ledger = Arc::new(rustev_runtime::Ledger::new(CostPolicy::Unlimited));
    let head =
        gate_all(linear_head()).with_cost(CostModel::Bounded, CostBound::Bounded { max_units: 5 });
    let rig = rig_with(
        config(4, 0, 3),
        &[(head.clone(), 8)],
        SinkAnswer::Ack,
        Some(ledger.clone()),
    );
    let plan = Arc::new(
        rig.rt
            .prepare(support_compiled(Some(&policy(
                4,
                OptimizationAdmission::Refuse,
            ))))
            .unwrap(),
    );
    let (c1, c2) = (CancelSignal::new(), CancelSignal::new());
    let d1 = start(&rig, &plan, "d1", &c1);
    until(|| head.gated().len() == 3).await;
    let d2 = start(&rig, &plan, "d2", &c2);
    settle().await;
    // The charge owner's future is dropped while a joiner remains: handoff,
    // and no unknown liability for the dropped waiter.
    d1.abort();
    settle().await;
    assert_eq!(ledger.summary().liability, 0);
    assert!(
        !head
            .events()
            .iter()
            .any(|e| matches!(e, Event::CancelSeen(_)))
    );
    assert_eq!(release_all(&head), 3);
    let d2 = decided(done(d2).await);
    judged(&d2);
    assert!(d2.record.requests.iter().all(|r| part(r).final_owner));

    // The last waiter's future is dropped: no signal is raised, and its
    // reservations settle as unknown liability, counted abandoned.
    let d3 = start(&rig, &plan, "d3", &c1);
    until(|| head.gated().len() == 3).await;
    d3.abort();
    settle().await;
    assert_eq!(ledger.summary().liability, 15);
    // Both dropped decisions count as abandoned (spec 003, 3.4.5); only
    // the last waiter's reservations are liability.
    assert_eq!(rig.rt.gauges().abandoned, 2);
    assert!(
        !head
            .events()
            .iter()
            .any(|e| matches!(e, Event::CancelSeen(_)))
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_late_request_does_not_join_a_completed_attempt() {
    let s = shared(4, OnCancel::Ignore);
    let c = CancelSignal::new();
    let d1 = start(&s.rig, &s.plan, "d1", &c);
    until(|| s.head.gated().len() == 3).await;
    release_all(&s.head);
    judged(&decided(done(d1).await));
    let d2 = start(&s.rig, &s.plan, "d2", &c);
    until(|| s.head.gated().len() == 3).await;
    release_all(&s.head);
    let d2 = decided(done(d2).await);
    assert_eq!(s.head.dispatched().len(), 6);
    assert!(
        d2.record
            .requests
            .iter()
            .all(|r| part(r).role == SharedRole::Led)
    );
}

/// Spec 017, 3.7: an attempt dispatched before an invalidation finishes the
/// requests already waiting for it and serves no later one, whether the
/// plan or one scope was invalidated. A later request leads its own attempt,
/// which the requests after it join.
#[tokio::test(flavor = "current_thread")]
async fn a_request_after_an_invalidation_never_joins_an_earlier_attempt() {
    for scope in [false, true] {
        let s = shared(4, OnCancel::Ignore);
        let c = CancelSignal::new();
        let led = start(&s.rig, &s.plan, "d1", &c);
        until(|| s.head.gated().len() == 3).await;
        let waiting = start(&s.rig, &s.plan, "d2", &c);
        settle().await;
        assert_eq!(s.head.gated().len(), 3, "d2 joined");
        let result = if scope {
            s.rig
                .rt
                .invalidate_scope(&s.plan, &request("d3").principal_handle)
        } else {
            s.rig.rt.invalidate_plan(&s.plan)
        };
        assert_eq!(result.unwrap().generation, 1);
        let later = start(&s.rig, &s.plan, "d3", &c);
        settle().await;
        assert_eq!(s.head.gated().len(), 6, "d3 made its own attempts");
        let after = start(&s.rig, &s.plan, "d4", &c);
        settle().await;
        assert_eq!(s.head.gated().len(), 6, "d4 joined d3");
        release_all(&s.head);
        let by = |d: &Decided, leader: &str, role: SharedRole| {
            judged(d);
            assert_eq!(d.record.requests.len(), 3);
            for r in &d.record.requests {
                assert_eq!(part(r).role, role);
                assert!(part(r).attempt_id.starts_with(leader), "{r:?}");
            }
        };
        by(&decided(done(led).await), "d1/", SharedRole::Led);
        by(&decided(done(waiting).await), "d1/", SharedRole::Joined);
        by(&decided(done(later).await), "d3/", SharedRole::Led);
        by(&decided(done(after).await), "d3/", SharedRole::Joined);
    }
}

/// Spec 017, 3.7: a request that started after an invalidation cannot carry
/// an earlier attempt's result into the memory cache by taking over its
/// charge.
#[tokio::test(flavor = "current_thread")]
async fn an_earlier_attempt_handed_off_after_an_invalidation_is_not_stored() {
    let head =
        gate_all(linear_head()).with_cost(CostModel::Bounded, CostBound::Bounded { max_units: 5 });
    let rig = rig(config(4, 0, 3), &[(head.clone(), 8)]);
    let mut p = policy(4, OptimizationAdmission::Refuse);
    p.optimization.as_mut().unwrap().memory_cache = Some(MemoryCachePolicy {
        acquisition_pages: false,
        max_bytes: 100_000,
        max_entries: 8,
        max_entry_bytes: 16_384,
        max_scope_bytes: 100_000,
        ttl_ms: 60_000,
        eviction: EvictionOrder::Fifo,
    });
    let plan = Arc::new(rig.rt.prepare(support_compiled(Some(&p))).unwrap());
    let (c1, c2) = (CancelSignal::new(), CancelSignal::new());
    let d1 = start(&rig, &plan, "d1", &c1);
    until(|| head.gated().len() == 3).await;
    rig.rt.invalidate_plan(&plan).unwrap();
    let d2 = start(&rig, &plan, "d2", &c2);
    settle().await;
    c1.raise();
    settle().await;
    release_all(&head);
    assert_eq!(decided(done(d1).await).completion, Completion::Cancelled);
    judged(&decided(done(d2).await));
    // d2's own results were stored, and are what a later request is served.
    let d3 = decided(done(start(&rig, &plan, "d3", &c2)).await);
    judged(&d3);
    for r in &d3.record.requests {
        let o = r.optimization.as_ref().unwrap();
        assert_eq!(
            (o.mechanism, o.outcome),
            (OptimizationMechanism::MemoryCache, OptimizationOutcome::Hit)
        );
        assert!(o.source_attempt_id.as_ref().unwrap().starts_with("d2/"));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_joiner_needing_more_time_runs_independently() {
    let s = shared(4, OnCancel::Ignore);
    let c = CancelSignal::new();
    let mut early = request("d1");
    early.deadline_ms = Some(100);
    let d1 = start_req(&s.rig, &s.plan, early, &c);
    until(|| s.head.gated().len() == 3).await;
    // d2's deadline is the plan's, later than the attempt's dispatched one.
    let d2 = start(&s.rig, &s.plan, "d2", &c);
    until(|| s.head.gated().len() == 6).await;
    release_all(&s.head);
    let (d1, d2) = (decided(done(d1).await), decided(done(d2).await));
    judged(&d1);
    judged(&d2);
    for r in &d2.record.requests {
        assert_eq!(r.attempts.len(), 1);
        let o = r.optimization.as_ref().unwrap();
        assert!(
            o.diagnostics
                .iter()
                .any(|d| d.starts_with("shared_ineligible"))
        );
    }
}

/// 3.2.1 item 4: the attempt holds the backend permit and a joiner none, so
/// a request joins while every permit is in use, and leaves none taken.
#[tokio::test(flavor = "current_thread")]
async fn a_request_joins_while_every_backend_permit_is_in_use() {
    let s = shared_with(4, OnCancel::Ignore, 3);
    let c = CancelSignal::new();
    let d1 = start(&s.rig, &s.plan, "d1", &c);
    until(|| s.head.gated().len() == 3).await;
    let d2 = start(&s.rig, &s.plan, "d2", &c);
    settle().await;
    release_all(&s.head);
    judged(&decided(done(d1).await));
    settle().await;
    assert_eq!(s.head.gated().len(), 0, "d2 has no attempt of its own");
    let d2 = decided(done(d2).await);
    judged(&d2);
    for r in &d2.record.requests {
        assert_eq!(part(r).role, SharedRole::Joined);
        assert!(r.attempts.is_empty());
    }
    assert_eq!(s.head.dispatched().len(), 3);
    assert_eq!(d2.record.cost.observed, 0);
    // The three permits are free again: a later decision leads three.
    let d3 = start(&s.rig, &s.plan, "d3", &c);
    until(|| s.head.gated().len() == 3).await;
    release_all(&s.head);
    judged(&decided(done(d3).await));
}

/// A decision on its own thread and runtime, so it is polled while another
/// decision's poll is under way.
fn on_a_thread(s: &Rig, plan: &Arc<rustev_runtime::PreparedPlan>, id: &str) -> Threaded {
    let (rt, plan, req) = (s.rt.clone(), plan.clone(), request(id));
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(rt.decide(&plan, req, &CancelSignal::new()))
            .unwrap()
    })
}

type Threaded = std::thread::JoinHandle<Decided>;

/// Wait at most ten seconds of real time for another thread.
fn wait_for(cond: impl Fn() -> bool) -> bool {
    for _ in 0..2_000 {
        if cond() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

/// 3.2.1 items 1 and 2 across threads: a request that comes while another
/// decision's task polls the attempt joins it.
#[test]
fn a_request_joins_while_another_thread_polls_the_attempt() {
    let (calls, go) = (
        Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
    );
    let order = std::sync::atomic::Ordering::SeqCst;
    let head = Scripted::new(linear_head(), {
        let (calls, go) = (calls.clone(), go.clone());
        move |c| {
            // The first dispatch answers only when told to: its poll lasts.
            if calls.fetch_add(1, order) == 0 {
                assert!(wait_for(|| go.load(order)));
            }
            ok(c.task(), 1)
        }
    });
    let rig = rig(config(4, 0, 3), &[(head.clone(), 8)]);
    let plan = Arc::new(
        rig.rt
            .prepare(support_compiled(Some(&policy(
                4,
                OptimizationAdmission::Refuse,
            ))))
            .unwrap(),
    );
    let d1 = on_a_thread(&rig, &plan, "d1");
    assert!(wait_for(|| calls.load(order) == 1));
    let d2 = on_a_thread(&rig, &plan, "d2");
    // d2 has dispatched the two requests d1 did not reach, after it entered
    // the registry for the one d1 polls.
    assert!(wait_for(|| calls.load(order) >= 3));
    go.store(true, order);
    let (d1, d2) = (d1.join().unwrap(), d2.join().unwrap());
    judged(&d1);
    judged(&d2);
    let polled = head.dispatched()[0].clone();
    let (_, request) = polled.split_once('/').unwrap();
    assert!(!head.dispatched().contains(&format!("d2/{request}")));
}

/// A request that meant to join takes a permit and makes its own attempt
/// when the attempt in flight ends before it enters the registry; the
/// reservation it made to join is not counted, nor is it one of the step's
/// two attempts: a transient failure of its first attempt is retried.
#[test]
fn a_request_whose_attempt_ended_first_makes_its_own() {
    let head =
        gate_all(linear_head()).with_cost(CostModel::Bounded, CostBound::Bounded { max_units: 5 });
    let rig = rig(config(4, 0, 3), &[(head.clone(), 3)]);
    let mut p = policy(4, OptimizationAdmission::Refuse);
    p.steps = vec![step_exec(
        "topic",
        2,
        &[FailureClass::Transient],
        Delay::None,
        &[],
        &[],
    )];
    let plan = Arc::new(rig.rt.prepare(support_compiled(Some(&p))).unwrap());
    let d1 = on_a_thread(&rig, &plan, "d1");
    assert!(wait_for(|| head.gated().len() == 3));
    // Between d2's look at the registry and its entry, d1 ends.
    let d1 = Arc::new(std::sync::Mutex::new(Some(d1)));
    let ended = Arc::new(std::sync::Mutex::new(None));
    *head.before_bound.lock().unwrap() = Some(Box::new({
        let (head, d1, ended) = (Arc::downgrade(&head), d1.clone(), ended.clone());
        move || {
            if let Some(d1) = d1.lock().unwrap().take() {
                release_all(&head.upgrade().unwrap());
                *ended.lock().unwrap() = Some(d1.join().unwrap());
            }
        }
    }));
    let d2 = on_a_thread(&rig, &plan, "d2");
    assert!(wait_for(
        || ended.lock().unwrap().is_some() && head.gated().len() == 3
    ));
    assert!(head.release(
        "d2/topic//1",
        Answer::Fail(
            AdapterFailure::Transient,
            "SYNTHETIC".into(),
            Charge::Observed { units: 1 },
        ),
    ));
    assert!(wait_for(|| head
        .gated()
        .contains(&"d2/topic//2".to_string())));
    release_all(&head);
    let d2 = d2.join().unwrap();
    judged(&ended.lock().unwrap().take().unwrap());
    judged(&d2);
    for r in &d2.record.requests {
        assert_eq!(part(r).role, SharedRole::Led);
        let retried = usize::from(r.step == "topic");
        let ids: Vec<_> = r.attempts.iter().map(|a| a.attempt_id.clone()).collect();
        let expected: Vec<_> = (1..=1 + retried)
            .map(|n| format!("d2/{}//{n}", r.step))
            .collect();
        assert_eq!(ids, expected);
        assert_eq!(r.transitions.len(), retried);
        assert_eq!(r.result, RequestResult::Output { target: 0 });
    }
    assert_eq!(head.dispatched().len(), 7);
    assert_eq!((d2.record.cost.observed, d2.record.cost.liability), (4, 0));
}

/// The neighbour: a request that cannot join waits for a permit as an
/// independent one does, then makes its own attempt, or ends at its own
/// deadline undispatched.
#[tokio::test(flavor = "current_thread")]
async fn a_request_that_cannot_join_waits_for_a_backend_permit() {
    for expires in [false, true] {
        let s = shared_with(4, OnCancel::Ignore, 3);
        let c = CancelSignal::new();
        let mut early = request("d1");
        early.deadline_ms = Some(100);
        let d1 = start_req(&s.rig, &s.plan, early, &c);
        until(|| s.head.gated().len() == 3).await;
        let mut later = request("d2");
        later.deadline_ms = Some(200);
        // Another tenant's request joins nothing, whatever its deadline.
        let mut other = request("d3");
        other.deadline_ms = Some(50);
        other.principal_handle = b"another-tenant".to_vec();
        let waiting = start_req(&s.rig, &s.plan, if expires { other } else { later }, &c);
        settle().await;
        assert_eq!(s.head.gated().len(), 3, "no permit is free");
        if expires {
            s.rig.clock.advance(50);
            let d = decided(done(waiting).await);
            assert!(d.record.requests.iter().all(|r| r.attempts.is_empty()));
            release_all(&s.head);
            judged(&decided(done(d1).await));
            assert_eq!(s.head.dispatched().len(), 3);
        } else {
            release_all(&s.head);
            judged(&decided(done(d1).await));
            until(|| s.head.gated().len() == 3).await;
            release_all(&s.head);
            let d2 = decided(done(waiting).await);
            judged(&d2);
            assert!(d2.record.requests.iter().all(|r| r.attempts.len() == 1));
            assert_eq!(s.head.dispatched().len(), 6);
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn two_tenants_never_share() {
    let s = shared(4, OnCancel::Ignore);
    let c = CancelSignal::new();
    let d1 = start(&s.rig, &s.plan, "d1", &c);
    until(|| s.head.gated().len() == 3).await;
    let mut other = request("d2");
    other.principal_handle = b"tenant-b".to_vec();
    let d2 = start_req(&s.rig, &s.plan, other, &c);
    until(|| s.head.gated().len() == 6).await;
    release_all(&s.head);
    let (d1, d2) = (decided(done(d1).await), decided(done(d2).await));
    for d in [&d1, &d2] {
        assert!(
            d.record
                .requests
                .iter()
                .all(|r| part(r).role == SharedRole::Led)
        );
    }
    assert_ne!(
        part(&d1.record.requests[0]).shared_call_id,
        part(&d2.record.requests[0]).shared_call_id
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_full_call_is_refused_under_admission_refuse() {
    let s = shared(2, OnCancel::Ignore);
    let c = CancelSignal::new();
    let d1 = start(&s.rig, &s.plan, "d1", &c);
    until(|| s.head.gated().len() == 3).await;
    let d2 = start(&s.rig, &s.plan, "d2", &c);
    settle().await;
    // A third waiter exceeds max_waiters_per_call = 2.
    let d3 = decided(done(start(&s.rig, &s.plan, "d3", &c)).await);
    for r in &d3.record.requests {
        let o = r.optimization.as_ref().unwrap();
        assert_eq!(o.outcome, OptimizationOutcome::Refused);
        assert!(r.attempts.is_empty());
    }
    assert_eq!(s.head.gated().len(), 3);
    release_all(&s.head);
    judged(&decided(done(d1).await));
    judged(&decided(done(d2).await));
}

/// Spec 044, 3.2.1 item 5: a plan at its `max_shared_calls` leads no other
/// call. The policy's `admission` decides, and both say why.
#[tokio::test(flavor = "current_thread")]
async fn a_plan_at_its_shared_call_limit_refuses_or_runs_alone() {
    for admission in [
        OptimizationAdmission::Refuse,
        OptimizationAdmission::ExecuteIndependent,
    ] {
        let refuse = admission == OptimizationAdmission::Refuse;
        let head = gate_all(linear_head())
            .with_cost(CostModel::Bounded, CostBound::Bounded { max_units: 5 });
        let rig = rig(config(4, 0, 3), &[(head.clone(), 8)]);
        let mut p = policy(4, admission);
        let calls = p.optimization.as_mut().unwrap().shared_calls.as_mut();
        calls.unwrap().max_shared_calls = 1;
        let plan = Arc::new(rig.rt.prepare(support_compiled(Some(&p))).unwrap());
        let c = CancelSignal::new();
        let d1 = start(&rig, &plan, "d1", &c);
        let sent = if refuse { 1 } else { 3 };
        until(|| head.gated().len() == sent).await;
        settle().await;
        assert_eq!(head.dispatched().len(), sent);
        release_all(&head);
        let d = decided(done(d1).await);
        let full: Vec<_> = d
            .record
            .requests
            .iter()
            .filter(|r| {
                let o = r.optimization.as_ref().unwrap();
                serde_json::to_string(o).unwrap().contains("shared_full")
            })
            .collect();
        assert_eq!(full.len(), 2, "one call leads, two exceed the limit");
        for r in full {
            let refused = r.optimization.as_ref().unwrap().outcome == OptimizationOutcome::Refused;
            assert_eq!((refused, r.attempts.len()), (refuse, usize::from(!refuse)));
            assert_eq!(matches!(r.result, RequestResult::Failed(_)), refuse);
        }
        if !refuse {
            judged(&d);
        }
    }
}

/// Acceptance, differential tests: a shared attempt's leader and joiner each
/// end as their independent execution does, for outputs, a failure and a
/// fallback: the same judgment, core evidence, request results and
/// transitions. Cancellation and deadlines are the waiter tests above,
/// whose outcomes are spec 003's for an independent decision.
#[tokio::test(flavor = "current_thread")]
async fn shared_execution_ends_as_independent_execution_does() {
    const REPLICA: &str = "synthetic-linear-head-replica";
    type Script = fn(&str) -> Answer;
    fn permanent() -> Answer {
        Answer::Fail(
            AdapterFailure::Permanent,
            "SYNTHETIC".into(),
            Charge::Observed { units: 1 },
        )
    }
    let cases: [(&str, Script); 3] = [
        ("outputs", |task| ok(task, 1)),
        ("failure", |task| match task {
            "support.frustration" => permanent(),
            task => ok(task, 1),
        }),
        ("fallback", |task| match task {
            "support.topic" => permanent(),
            task => ok(task, 1),
        }),
    ];
    let mut p = policy(4, OptimizationAdmission::Refuse);
    p.steps = vec![step_exec(
        "topic",
        1,
        &[],
        Delay::None,
        &[REPLICA],
        &[FailureClass::Permanent],
    )];
    let compiled = || support_compiled(Some(&p));
    for (name, script) in cases {
        let head = gate_all(linear_head());
        let replica = answering(linear_head_replica());
        let shared_rig = rig(config(4, 0, 3), &[(head.clone(), 8), (replica, 8)]);
        let plan = Arc::new(shared_rig.rt.prepare(compiled()).unwrap());
        let c = CancelSignal::new();
        let d1 = start(&shared_rig, &plan, "d1", &c);
        until(|| head.gated().len() == 3).await;
        let d2 = start(&shared_rig, &plan, "d2", &c);
        settle().await;
        assert_eq!(head.gated().len(), 3, "{name}: d2 joined");
        for id in head.gated() {
            assert!(head.release(&id, script(task_of(&id))));
        }
        for (id, shared) in [("d1", done(d1).await), ("d2", done(d2).await)] {
            let shared = decided(shared);
            let alone_head = Scripted::new(linear_head(), move |c| script(c.task()));
            let alone_rig = rig(
                config(4, 0, 3),
                &[(alone_head, 8), (answering(linear_head_replica()), 8)],
            );
            let alone_plan = alone_rig.rt.prepare(compiled()).unwrap();
            let alone = alone_rig
                .rt
                .decide(&alone_plan, request(id), &CancelSignal::new())
                .await
                .unwrap();
            if name == "fallback" {
                let topic = shared.record.requests.iter().find(|r| r.step == "topic");
                assert_eq!(
                    topic.unwrap().result,
                    RequestResult::Output { target: 1 },
                    "{id}"
                );
            }
            assert_eq!(shared.completion, alone.completion, "{name} {id}");
            assert_eq!(shared.record.core, alone.record.core, "{name} {id}");
            for (a, b) in shared.record.requests.iter().zip(&alone.record.requests) {
                assert_eq!(a.result, b.result, "{name} {id} {}", a.step);
                // A joiner's transitions count no attempt of its own (3.2.5).
                if id == "d1" {
                    assert_eq!(a.transitions, b.transitions, "{name} {id} {}", a.step);
                }
            }
        }
    }
}
