//! Journal-backed spend gate (spec 043, 3.6).

use rustev_contract::run::{Charge, CostBound};
use rustev_runtime::{SpendAttempt, SpendGate, SpendRefusal, SpendTicket, SpendUnit};

use crate::documents::LiveError;
use crate::journal::{BudgetKind, Reservation, SpendJournal, SpendRefusal as JournalRefusal};

/// Clones of the journal share the lock used to check both caps and reserve.
/// Opening the journal remains the caller's responsibility and preserves
/// the existing `JournalError::Locked` error.
#[derive(Debug, Clone)]
pub struct JournalGate {
    journal: SpendJournal,
    run_id: String,
    run_cap_units: u64,
}

/// The refusal of a reservation the journal could not write.
pub(crate) const JOURNAL_IO: &str = "journal-io";
const RUN_CAP: &str = "run-cap-exceeded";
const JOURNAL_CAP: &str = "spend-cap-exceeded";

/// A refusal by the run cap or the journal cap (3.6.4), and no other.
pub(crate) fn met_cap(code: &str) -> bool {
    [RUN_CAP, JOURNAL_CAP].contains(&code)
}

/// Spec 043, 3.14: a journal that cannot be written durably is `io_error`.
pub(crate) fn journal_unwritable() -> LiveError {
    LiveError {
        status: "io_error",
        subject: "journal",
        detail: "a reservation could not be written durably; its attempt was not sent".into(),
    }
}

struct Ticket {
    reservation: Reservation,
    no_spend: bool,
}

impl JournalGate {
    pub fn new(
        journal: SpendJournal,
        run_id: impl Into<String>,
        run_cap_units: u64,
    ) -> Result<Self, SpendRefusal> {
        if journal.budget() != BudgetKind::Testing {
            return Err(SpendRefusal::new("journal-budget"));
        }
        let run_id = run_id.into();
        if run_id.is_empty()
            || run_id.len() > 64
            || !run_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(SpendRefusal::new("live-config"));
        }
        Ok(Self {
            journal,
            run_id,
            run_cap_units,
        })
    }

    pub(crate) fn journal(&self) -> &SpendJournal {
        &self.journal
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }
}

impl JournalGate {
    fn reserve_attempt(
        &self,
        decision_id: &str,
        attempt_id: &str,
        bound: CostBound,
        no_spend: bool,
    ) -> Result<SpendTicket, SpendRefusal> {
        if !decision_id.starts_with(&format!("live/{}/", self.run_id)) {
            return Err(SpendRefusal::new("live-config"));
        }
        let units = match bound {
            CostBound::Bounded { max_units } => max_units,
            CostBound::Estimated { units } => units,
            CostBound::Unknown => return Err(SpendRefusal::new("spend-exposure-unknown")),
        };

        // The runtime's attempt id escapes separators. Prefix with the
        // original decision identity to retain exact run attribution.
        let key = format!("{decision_id}/{attempt_id}");
        let reservation = self
            .journal
            .reserve_checked(
                &key,
                if no_spend { 0 } else { units },
                Some((&self.run_id, self.run_cap_units)),
            )
            .map_err(|e| {
                SpendRefusal::new(match e {
                    JournalRefusal::RunCap => RUN_CAP,
                    JournalRefusal::OverCap { .. } => JOURNAL_CAP,
                    JournalRefusal::Journal(_) => JOURNAL_IO,
                })
            })?;
        Ok(Box::new(Ticket {
            reservation,
            no_spend,
        }))
    }
}

impl SpendGate for JournalGate {
    fn reserve(&self, attempt: &SpendAttempt) -> Result<SpendTicket, SpendRefusal> {
        self.reserve_attempt(
            &attempt.decision_id,
            &attempt.attempt_id,
            attempt.bound,
            attempt.cost_unit == SpendUnit::None,
        )
    }
    fn reserve_acquisition(
        &self,
        attempt: &rustev_runtime::AcquisitionSpendAttempt,
    ) -> Result<SpendTicket, SpendRefusal> {
        self.reserve_attempt(
            &attempt.decision_id,
            &attempt.attempt_id,
            attempt.bound,
            false,
        )
    }
    fn settle(&self, ticket: SpendTicket, charge: &Charge) {
        if let Ok(ticket) = ticket.downcast::<Ticket>() {
            // Work units of a declared no-spend binding are not money.
            let charge = if ticket.no_spend {
                match charge {
                    Charge::Observed { .. } => Charge::Observed { units: 0 },
                    Charge::Estimated { .. } => Charge::Estimated { units: 0 },
                    Charge::Unknown => Charge::Unknown,
                }
            } else {
                *charge
            };
            self.journal.settle(ticket.reservation, charge);
        }
    }

    fn release(&self, ticket: SpendTicket) {
        if let Ok(ticket) = ticket.downcast::<Ticket>() {
            self.journal.release(ticket.reservation);
        }
    }
}
