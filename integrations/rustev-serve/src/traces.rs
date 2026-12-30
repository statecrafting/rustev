//! The `traceparent` of each running decision (spec 042, 3.2.3), for the
//! calls the service makes for it to a remote sink or context source. It
//! enters no identity, run record or judgment.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};

tokio::task_local! {
    /// The decision this task runs: its id and `traceparent`, if any.
    static OWN: (String, Option<String>);
}

/// One request holding a decision id: its number and `traceparent`.
type Holder = (u64, Option<String>);

/// By decision id. Two principals may use one decision id at once, so an id
/// can have several holders.
#[derive(Default)]
pub(crate) struct Traces(Mutex<Held>);
#[derive(Default)]
struct Held {
    next: u64,
    by_decision: HashMap<String, Vec<Holder>>,
}

/// Keeps a decision's entry until its last call has ended.
pub(crate) struct Guard {
    traces: Arc<Traces>,
    decision: String,
    number: u64,
}

impl Traces {
    fn lock(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn hold(self: &Arc<Self>, decision: &str, trace: Option<String>) -> Guard {
        let mut held = self.lock();
        held.next += 1;
        let number = held.next;
        held.by_decision
            .entry(decision.into())
            .or_default()
            .push((number, trace));
        Guard {
            traces: self.clone(),
            decision: decision.into(),
            number,
        }
    }
    /// The `traceparent` a call for `decision` carries. On that decision's
    /// own task it is exact. On another task (the delivery worker, or a
    /// shared attempt) the call names only the decision id: when requests of
    /// that id disagree there is none, so no request is given another's.
    pub(crate) fn of(&self, decision: &str) -> Option<String> {
        if let Ok(Some(own)) = OWN.try_with(|(id, t)| (id == decision).then(|| t.clone())) {
            return own;
        }
        let held = self.lock();
        let holders = held.by_decision.get(decision)?;
        let (_, first) = holders.first()?;
        holders
            .iter()
            .all(|(_, t)| t == first)
            .then(|| first.clone())?
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let mut held = self.traces.lock();
        if let Some(holders) = held.by_decision.get_mut(&self.decision) {
            holders.retain(|(n, _)| *n != self.number);
            if holders.is_empty() {
                held.by_decision.remove(&self.decision);
            }
        }
    }
}

/// Run `work` as `decision`'s own task.
pub(crate) async fn own<F: std::future::Future>(
    decision: String,
    trace: Option<String>,
    work: F,
) -> F::Output {
    OWN.scope((decision, trace), work).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_call_carries_its_own_decisions_trace_and_never_another_requests() {
        let traces = Arc::new(Traces::default());
        assert_eq!(traces.of("d"), None);
        let a = traces.hold("d", Some("a".into()));
        assert_eq!(traces.of("d"), Some("a".into()));
        assert_eq!(traces.of("other"), None);
        // Another principal's request of the same id, without a trace.
        let b = traces.hold("d", None);
        assert_eq!(traces.of("d"), None);
        own("d".into(), Some("a".into()), async {
            assert_eq!(traces.of("d"), Some("a".into()));
        })
        .await;
        own("d".into(), None, async { assert_eq!(traces.of("d"), None) }).await;
        // A shared attempt: this task runs `e`, the call is `d`'s.
        drop(b);
        own("e".into(), Some("e".into()), async {
            assert_eq!(traces.of("d"), Some("a".into()));
        })
        .await;
        drop(a);
        assert_eq!(traces.of("d"), None);
        assert!(traces.lock().by_decision.is_empty());
    }
}
