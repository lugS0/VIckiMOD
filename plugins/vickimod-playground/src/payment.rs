//! Local quotes need F11 input. A separate validation-only service can
//! approve only its own, independently verified previews.
#[path = "merchant.rs"]
mod merchant;
use super::*;
pub(crate) use merchant::Trace;
use vickimod_sdk::buckme::*;
const CHANNEL: u32 = 0xec00_0005;
const AMOUNTS: [i64; 3] = [1, 5, 25];

#[derive(Default)]
pub(super) struct Payments {
    amount: usize,
    debit: bool,
    serial: u64,
    token: u64,
    remote: Option<Review>,
    last: Option<Receipt>,
    message: Option<&'static str>,
    was_active: bool,
    book: merchant::Book,
}
struct Review {
    api: &'static PlaygroundV1,
    order: Request,
    at: Instant,
    cancelled: bool,
    approved: bool,
}
impl Review {
    fn valid_preview(&self, r: Receipt) -> bool {
        let t = r.trial;
        r.request == self.order
            && t.actor == self.order.actor
            && t.status == PREVIEW
            && t.sequence != 0
            && t.slot != 0
            && t.delta == self.order.delta
            && t.before >= 0
            && t.expected >= 0
            && t.before.checked_add(t.delta) == Some(t.expected)
            && t.transaction == 0
            && r.submitted == 0
            && r.report == 0
    }
}
fn state(s: u32) -> &'static str {
    match s {
        QUEUED => "Queued. Page Up to BuckMe for confirmation",
        PREVIEW => "Review the quote on BuckMe",
        PENDING => "Submitted. Wait for the report",
        MATCHED => "Matched. Check the phone history",
        CANCELLED => "Cancelled. No new submission",
        BLOCKED => "Blocked. Review the BuckMe tab",
        UNCERTAIN => "Uncertain. Stop the money test",
        _ => "Waiting for Core",
    }
}

impl Payments {
    pub(super) fn new() -> Self {
        Self {
            amount: usize::from(std::env::var("VICKIMOD_BUCKME_PRESETS").as_deref() == Ok("1")),
            ..Default::default()
        }
    }
    fn transaction_type(&self) -> Option<TransactionType> {
        merchant::definition(self.debit)
    }
    fn order(&self, actor: u32, label: u32) -> Option<Request> {
        let (d, memo, icon) = if self.debit {
            (-AMOUNTS[self.amount], "Garage service", ICON_GARAGE)
        } else {
            (AMOUNTS[self.amount], "Delivery payment", ICON_PAYMENT)
        };
        Request::new(self.serial, actor, d, label, memo, icon)
    }
    fn busy(&self) -> bool {
        self.token != 0
            && self
                .last
                .is_none_or(|r| !matches!(r.trial.status, MATCHED | CANCELLED | BLOCKED))
    }
    pub(super) fn merchants(&self) -> Value {
        self.book.evidence()
    }
    pub(super) fn in_progress(&self) -> bool {
        self.busy()
    }
    pub(super) fn automate(&mut self, f: Frame, delta: i64) -> &'static str {
        let Some(api) = playground().filter(|_| requests().is_some()) else {
            return "Payment automation unavailable";
        };
        let Some(index) = AMOUNTS.iter().position(|a| Some(*a) == delta.checked_abs()) else {
            return "Unsupported amount";
        };
        if self.busy() {
            return "Payment in progress";
        }
        let previous = (self.amount, self.debit);
        (self.amount, self.debit) = (index, delta < 0);
        self.queue(api.request, f, Some(api));
        (self.amount, self.debit) = previous;
        self.message.unwrap_or("Payment trial queued")
    }
    fn queue(
        &mut self,
        request: extern "system" fn(Request) -> u64,
        f: Frame,
        remote: Option<&'static PlaygroundV1>,
    ) {
        if self.busy() {
            return;
        }
        if f.mission || f.clock_paused || f.vehicle.is_some() || f.interior {
            self.message = Some("Stand outdoors on foot in free roam");
            return;
        }
        self.serial = self.serial.saturating_add(1);
        let Some(order) = self.transaction_type().and_then(|t| {
            let label = self.book.bind(self.debit, t)?;
            self.order(f.actor.into(), label)
        }) else {
            self.message = Some("Transaction type unavailable");
            return;
        };
        let token = request(order);
        if token == 0 {
            self.message = Some("Request declined. Check direction and balance");
            return;
        }
        self.message = None;
        self.remote = remote.map(|api| Review {
            api,
            order,
            at: Instant::now(),
            cancelled: false,
            approved: false,
        });
        self.token = token;
        self.last = None;
    }
    pub(super) fn tick(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Option<Frame>,
        switched: bool,
    ) -> bool {
        let Some(service) = requests() else {
            return false;
        };
        let input = tab_input(api, CHANNEL);
        let active = tab_active(&input);
        let mut changed = false;
        if active && self.was_active {
            if input.nav_up != input.nav_down {
                self.debit = !self.debit;
                self.message = None;
            } else if input.nav_left != input.nav_right {
                self.amount = (self.amount + if input.nav_right { 1 } else { 2 }) % 3;
                self.message = None;
            } else if only_confirm(&input)
                && let Some(frame) = f
            {
                self.queue(service.request, frame, None);
            }
            changed = input.nav_up
                || input.nav_down
                || input.nav_right
                || input.nav_left
                || input.nav_confirm;
        }
        self.was_active = active;
        if self.token != 0 {
            let r = (service.poll)(self.token);
            if let Some(agent) = &mut self.remote {
                agent.cancelled |= switched
                    || input.inspector_open
                    || input.f10_menu_open
                    || agent.at.elapsed() >= Duration::from_secs(6)
                    || !f.is_some_and(|p| {
                        experiments::safe(p) && u32::from(p.actor) == agent.order.actor
                    });
                if r.token == self.token {
                    if !matches!(r.trial.status, QUEUED | PREVIEW) {
                        self.remote = None;
                    } else {
                        agent.cancelled |= r.request != agent.order
                            || (r.trial.status == PREVIEW && !agent.valid_preview(r));
                        if agent.cancelled {
                            (agent.api.review)(self.token, 0);
                        } else if !agent.approved
                            && r.trial.status == PREVIEW
                            && self.last == Some(r)
                        {
                            // Observe the same preview twice. A failed acknowledgement
                            // cancels review and can never lead to a second submission.
                            if (agent.api.review)(self.token, r.trial.sequence) {
                                agent.approved = true;
                            } else {
                                agent.cancelled = true;
                            }
                        }
                    }
                }
            }
            if r.token == self.token && self.last != Some(r) {
                self.book.observe(r);
                self.last = Some(r);
                changed = true;
            }
        }
        if changed || active || self.serial == 0 {
            let n = AMOUNTS[self.amount];
            let status = self
                .message
                .or_else(|| self.last.map(|r| state(r.trial.status)))
                .unwrap_or("Select a request. Enter queues a preview");
            let rows = format!(
                "VIckiMOD Delivery   +${n}\nVIckiMOD Garage   -${n}\nLeft / Right   Amount     Enter   Request preview\nPage Up to BuckMe to review and confirm\nSession receipts\n{}\n{}",
                self.book.receipt_line(false),
                self.book.receipt_line(true)
            );
            publish_tab(
                api,
                CHANNEL,
                "Payments",
                status,
                &rows,
                usize::from(self.debit),
            );
        }
        changed
    }

    pub(super) fn evidence(&self) -> Option<Value> {
        let r = self.last?;
        Some(
            json!({"token":r.token,"label":r.request.display_name(),"label_id":r.request.label,"memo":r.request.memo(),
            "icon":r.request.icon,"actor":r.request.actor,"delta":r.request.delta,
            "stage":state(r.trial.status),"trial":r.trial,"submitted":r.submitted==1,
            "report":r.report,"phone_label_verified":false}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixtures_keep_keys_and_polarity_distinct() {
        let mut p = Payments {
            serial: 1,
            ..Default::default()
        };
        for (index, n) in AMOUNTS.into_iter().enumerate() {
            p.amount = index;
            p.debit = false;
            let credit = p.order(1, VICKIMOD_PLAYGROUND).unwrap();
            let delivery = p.transaction_type().unwrap();
            p.debit = true;
            p.serial += 1;
            let debit = p.order(1, VICKIMOD_PLAYGROUND).unwrap();
            let garage = p.transaction_type().unwrap();
            assert_ne!(garage.id(), delivery.id());
            assert_eq!((credit.icon, debit.icon), (delivery.icon, garage.icon));
            p.serial += 1;
            assert_eq!((credit.delta, debit.delta), (n, -n));
            assert_ne!(credit.key, debit.key);
            assert_ne!(credit.icon, debit.icon);
        }
    }
    #[test]
    fn no_second_request_while_unresolved() {
        let mut p = Payments {
            token: 1,
            ..Default::default()
        };
        assert!(p.busy());
        for status in [QUEUED, PREVIEW, PENDING, UNCERTAIN, MATCHED] {
            p.last = Some(Receipt {
                token: 1,
                trial: Trial {
                    status,
                    ..Default::default()
                },
                ..Default::default()
            });
            assert_eq!(p.busy(), status != MATCHED);
        }
    }
}
