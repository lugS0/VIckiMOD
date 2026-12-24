//! Relate observers by exact transaction ID across sampler boundaries.
//! A matching ID says nothing about the statement text or authorization.
use super::*;
use std::time::Duration;

#[derive(Clone, Copy)]
pub(super) struct Link {
    pub at: Instant,
    pub rev: u64,
    pub epoch: u64,
    pub tx: u32,
    pub via: &'static str,
}
#[derive(Default)]
struct Pending {
    calls: VecDeque<Link>,
    reports: VecDeque<Link>,
}
static PENDING: Mutex<Pending> = Mutex::new(Pending {
    calls: VecDeque::new(),
    reports: VecDeque::new(),
});
impl Pending {
    fn update(
        &mut self,
        now: Instant,
        context: (u64, u64),
        reports: &[Event],
        calls: &[Link],
        logs: &mut Vec<String>,
    ) {
        let fresh = |l: &Link| {
            (l.rev, l.epoch) == context
                && !matches!(l.tx, 0 | u32::MAX)
                && now.saturating_duration_since(l.at) < Duration::from_secs(2)
        };
        self.calls.retain(&fresh);
        self.reports.retain(&fresh);
        for e in reports
            .iter()
            .filter(|e| e.metadata.is_none() && e.total > 0)
        {
            let link = Link {
                at: e.at,
                rev: e.revision,
                epoch: e.epoch,
                tx: e.id,
                via: "report",
            };
            if fresh(&link) && !self.reports.iter().any(|r| r.tx == link.tx) {
                if self.reports.len() == LIMIT {
                    self.reports.pop_front();
                }
                self.reports.push_back(link);
            }
        }
        for call in calls.iter().filter(|c| fresh(c)) {
            if self.calls.len() == LIMIT {
                self.calls.pop_front();
            }
            self.calls.push_back(*call);
        }
        self.calls.retain(|c| {
            if self.reports.iter().any(|r| {
                r.tx == c.tx
                    && r.at.max(c.at).duration_since(r.at.min(c.at)) < Duration::from_secs(2)
            }) {
                logs.push(format!(
                    "transaction_path tx={} via={} rev={} history=unverified",
                    c.tx, c.via, c.rev
                ));
                false
            } else {
                true
            }
        });
    }
}
pub(super) fn match_reports(
    now: Instant,
    context: (u64, u64),
    reports: &[Event],
    calls: &[Link],
    lost: bool,
    logs: &mut Vec<String>,
) {
    let mut pending = PENDING.lock();
    if lost {
        *pending = Pending::default();
        return;
    }
    pending.update(now, context, reports, calls, logs);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_id_in_either_order_expires_across_context_or_delay() {
        let mut r = Event::new(26869760);
        r.total = 11;
        let ctx = (r.revision, r.epoch);
        let now = r.at;
        let c = Link {
            at: now,
            rev: r.revision,
            epoch: r.epoch,
            tx: r.id,
            via: "apply",
        };
        let mut p = Pending::default();
        let mut log = vec![];
        p.update(now, ctx, &[], &[c], &mut log);
        p.update(now, ctx, std::slice::from_ref(&r), &[], &mut log);
        assert_eq!(log.len(), 1);
        let mut p = Pending::default();
        p.update(now, ctx, &[r], &[], &mut log);
        p.update(
            now,
            ctx,
            &[],
            &[
                Link { tx: c.tx + 1, ..c },
                Link {
                    rev: c.rev + 1,
                    ..c
                },
                Link {
                    epoch: c.epoch + 1,
                    ..c
                },
                c,
            ],
            &mut log,
        );
        assert_eq!(log.len(), 2);
        let later = now + Duration::from_secs(2);
        p.update(later, ctx, &[], &[Link { at: later, ..c }], &mut log);
        assert_eq!(log.len(), 2);
    }
}
