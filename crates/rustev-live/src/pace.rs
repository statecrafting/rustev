//! Attempts per binding (spec 043, 3.8.1): at most `max_in_flight` are
//! outstanding, and dispatch starts are at least `min_interval_ms` apart.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use rustev_contract::ids::ArtifactId;
use rustev_contract::run::Charge;
use rustev_core::seams::BoxFuture;
use rustev_runtime::{
    AcquisitionSpendAttempt, AttemptPass, Clock, SpendAttempt, SpendGate, SpendRefusal, SpendTicket,
};

use crate::JournalGate;
use crate::documents::{BindingIdentity, LiveConfig};

struct Lane {
    max: u64,
    interval: u64,
    outstanding: u64,
    last_start: Option<u64>,
    next_ticket: u64,
    /// Waiting attempts, first come first served.
    queue: VecDeque<(u64, Waker)>,
}

impl Lane {
    fn next_start(&self) -> u64 {
        self.last_start
            .map_or(0, |t| t.saturating_add(self.interval))
    }

    fn wake_first(&self) {
        if let Some((_, waker)) = self.queue.front() {
            waker.wake_by_ref();
        }
    }
}

type Lanes = BTreeMap<BindingIdentity, Lane>;

fn lock(lanes: &Mutex<Lanes>) -> MutexGuard<'_, Lanes> {
    lanes.lock().unwrap_or_else(|e| e.into_inner())
}

/// The lanes of one run, shared by its probe and its cases.
pub(crate) struct Pacer<'c> {
    clock: &'c dyn Clock,
    lanes: Arc<Mutex<Lanes>>,
}

impl<'c> Pacer<'c> {
    pub(crate) fn new(config: &LiveConfig, clock: &'c dyn Clock) -> Self {
        let lanes = config
            .bindings
            .iter()
            .map(|b| {
                (
                    b.identity.clone(),
                    Lane {
                        max: b.max_in_flight,
                        interval: b.min_interval_ms,
                        outstanding: 0,
                        last_start: None,
                        next_ticket: 0,
                        queue: VecDeque::new(),
                    },
                )
            })
            .collect();
        Self {
            clock,
            lanes: Arc::new(Mutex::new(lanes)),
        }
    }

    /// The earliest time the binding's spacing admits another dispatch.
    pub(crate) fn next_start(&self, binding: &BindingIdentity) -> u64 {
        lock(&self.lanes).get(binding).map_or(0, Lane::next_start)
    }

    fn started(&self, binding: &BindingIdentity) {
        if let Some(lane) = lock(&self.lanes).get_mut(binding) {
            lane.last_start = Some(self.clock.now());
        }
    }
}

/// An attempt in line for its binding. Dropping it leaves the line.
struct Waiting<'a> {
    pacer: &'a Pacer<'a>,
    binding: BindingIdentity,
    ticket: Option<u64>,
    timer: Option<(u64, BoxFuture<'static, ()>)>,
}

impl Future for Waiting<'_> {
    type Output = AttemptPass;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<AttemptPass> {
        let this = &mut *self;
        loop {
            let at = {
                let mut lanes = lock(&this.pacer.lanes);
                // A target with no entry has no declared limit. The
                // probe's configuration check refuses a candidate that
                // reaches one before anything is sent (3.7.1).
                let Some(lane) = lanes.get_mut(&this.binding) else {
                    return Poll::Ready(Box::new(()));
                };
                let ticket = *this.ticket.get_or_insert_with(|| {
                    lane.next_ticket += 1;
                    lane.queue.push_back((lane.next_ticket, cx.waker().clone()));
                    lane.next_ticket
                });
                if let Some((_, waker)) = lane.queue.iter_mut().find(|(t, _)| *t == ticket) {
                    waker.clone_from(cx.waker());
                }
                let first = lane.queue.front().is_some_and(|(t, _)| *t == ticket);
                if !first || lane.outstanding >= lane.max {
                    this.timer = None;
                    return Poll::Pending;
                }
                let (at, now) = (lane.next_start(), this.pacer.clock.now());
                if now >= at {
                    lane.queue.pop_front();
                    lane.outstanding += 1;
                    lane.last_start = Some(now);
                    lane.wake_first();
                    this.ticket = None;
                    return Poll::Ready(Box::new(Pass {
                        lanes: this.pacer.lanes.clone(),
                        binding: this.binding.clone(),
                    }));
                }
                at
            };
            if this.timer.as_ref().is_none_or(|(t, _)| *t != at) {
                this.timer = Some((at, this.pacer.clock.sleep_until(at)));
            }
            let (_, timer) = this.timer.as_mut().expect("set above");
            if timer.as_mut().poll(cx).is_pending() {
                return Poll::Pending;
            }
            this.timer = None;
        }
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let Some(ticket) = self.ticket else { return };
        if let Some(lane) = lock(&self.pacer.lanes).get_mut(&self.binding) {
            lane.queue.retain(|(t, _)| *t != ticket);
            lane.wake_first();
        }
    }
}

/// One outstanding attempt of a binding, until dropped.
struct Pass {
    lanes: Arc<Mutex<Lanes>>,
    binding: BindingIdentity,
}

impl Drop for Pass {
    fn drop(&mut self) {
        if let Some(lane) = lock(&self.lanes).get_mut(&self.binding) {
            lane.outstanding -= 1;
            lane.wake_first();
        }
    }
}

/// The run's journal gate behind its binding limits.
pub(crate) struct PacedGate<'a> {
    pub(crate) gate: &'a JournalGate,
    pub(crate) pacer: &'a Pacer<'a>,
}

fn identity(backend_id: &str, artifact: &ArtifactId) -> BindingIdentity {
    BindingIdentity {
        backend_id: backend_id.to_string(),
        artifact: artifact.clone(),
    }
}

impl SpendGate for PacedGate<'_> {
    fn admit<'a>(
        &'a self,
        backend_id: &'a str,
        artifact: &'a ArtifactId,
    ) -> BoxFuture<'a, AttemptPass> {
        Box::pin(Waiting {
            pacer: self.pacer,
            binding: identity(backend_id, artifact),
            ticket: None,
            timer: None,
        })
    }

    fn reserve(&self, attempt: &SpendAttempt) -> Result<SpendTicket, SpendRefusal> {
        let ticket = self.gate.reserve(attempt)?;
        // Dispatch follows at once; the authorizer may have taken time.
        self.pacer
            .started(&identity(&attempt.backend_id, &attempt.artifact));
        Ok(ticket)
    }

    fn reserve_acquisition(
        &self,
        attempt: &AcquisitionSpendAttempt,
    ) -> Result<SpendTicket, SpendRefusal> {
        self.gate.reserve_acquisition(attempt)
    }

    fn settle(&self, ticket: SpendTicket, charge: &Charge) {
        self.gate.settle(ticket, charge);
    }

    fn release(&self, ticket: SpendTicket) {
        self.gate.release(ticket);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::task::Wake;

    #[derive(Clone, Default)]
    struct TestClock(Arc<AtomicU64>);
    impl TestClock {
        fn set(&self, at: u64) {
            self.0.store(at, Ordering::Relaxed);
        }
    }
    impl Clock for TestClock {
        fn now(&self) -> u64 {
            self.0.load(Ordering::Relaxed)
        }
        fn sleep_until(&self, at: u64) -> BoxFuture<'static, ()> {
            let clock = self.clone();
            Box::pin(std::future::poll_fn(move |_| {
                if clock.now() >= at {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            }))
        }
    }

    #[derive(Default)]
    struct Woken(AtomicUsize);
    impl Wake for Woken {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    impl Woken {
        fn count(&self) -> usize {
            self.0.load(Ordering::Relaxed)
        }
    }

    fn lane(max: u64, interval: u64) -> (BindingIdentity, Lane) {
        let binding = identity(
            "synthetic",
            &ArtifactId::parse(&format!("sha256:{}", "a".repeat(64))).unwrap(),
        );
        let lane = Lane {
            max,
            interval,
            outstanding: 0,
            last_start: None,
            next_ticket: 0,
            queue: VecDeque::new(),
        };
        (binding, lane)
    }

    fn poll(w: &mut Waiting<'_>, woken: &Arc<Woken>) -> Option<AttemptPass> {
        let waker = Waker::from(woken.clone());
        match Pin::new(w).poll(&mut Context::from_waker(&waker)) {
            Poll::Ready(pass) => Some(pass),
            Poll::Pending => None,
        }
    }

    #[test]
    fn attempts_wait_in_order_and_an_ended_or_abandoned_one_makes_room() {
        let clock = TestClock::default();
        let (binding, lane) = lane(1, 0);
        let pacer = Pacer {
            clock: &clock,
            lanes: Arc::new(Mutex::new([(binding.clone(), lane)].into())),
        };
        let wait = || Waiting {
            pacer: &pacer,
            binding: binding.clone(),
            ticket: None,
            timer: None,
        };
        let woken: Vec<Arc<Woken>> = (0..4).map(|_| Arc::default()).collect();
        let (mut a, mut b, mut c, mut d) = (wait(), wait(), wait(), wait());
        let first = poll(&mut a, &woken[0]).unwrap();
        assert!(poll(&mut b, &woken[1]).is_none());
        assert!(poll(&mut c, &woken[2]).is_none());
        assert!(poll(&mut d, &woken[3]).is_none());
        // The end of an attempt, cancelled or not, is the drop of its pass.
        drop(first);
        assert_eq!(woken[1].count(), 1);
        assert!(poll(&mut c, &woken[2]).is_none(), "b is first in line");
        // One that is cancelled while it waits leaves the line.
        drop(b);
        assert_eq!(woken[2].count(), 1);
        let third = poll(&mut c, &woken[2]).unwrap();
        assert!(poll(&mut d, &woken[3]).is_none());
        drop(third);
        assert!(poll(&mut d, &woken[3]).is_some());
    }

    #[test]
    fn starts_are_spaced_from_the_last_dispatch() {
        let clock = TestClock::default();
        clock.set(1_000);
        let (binding, lane) = lane(8, 100);
        let pacer = Pacer {
            clock: &clock,
            lanes: Arc::new(Mutex::new([(binding.clone(), lane)].into())),
        };
        let wait = || Waiting {
            pacer: &pacer,
            binding: binding.clone(),
            ticket: None,
            timer: None,
        };
        let woken = Arc::<Woken>::default();
        let (mut a, mut b) = (wait(), wait());
        let _a = poll(&mut a, &woken).unwrap();
        // The attempt was dispatched later than it was admitted.
        clock.set(1_030);
        pacer.started(&binding);
        assert_eq!(pacer.next_start(&binding), 1_130);
        clock.set(1_129);
        assert!(poll(&mut b, &woken).is_none());
        clock.set(1_130);
        assert!(poll(&mut b, &woken).is_some());
    }
}
