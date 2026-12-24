//! Fixed requests for the isolated, opt-in Playground process. The game
//! still owns allocation and submission. An acknowledgement is not a receipt.
use super::*;

impl Play {
    pub(super) fn automated(&mut self, act: Action, f: Frame) -> &'static str {
        if !self.automation {
            return "Playground automation disabled";
        }
        if matches!(act, Action::Permitcancel) {
            return self.permit.cancel(self.api);
        }
        if matches!(act, Action::Clearcrate) {
            return self.props.remove();
        }
        if matches!(act, Action::Clearprop) {
            return self.sites.clear_physical(self.api);
        }
        if self.sites.physical_active()
            && !matches!(
                act,
                Action::Inspectprop
                    | Action::Takebag
                    | Action::Collectprop
                    | Action::Lookleft
                    | Action::Lookright
                    | Action::Lookup
                    | Action::Lookdown
            )
        {
            return "Finish physical loot first";
        }
        // Removal must also work while the corresponding preview is busy.
        if matches!(act, Action::Previewclear) {
            self.tests.clear();
            return "Removal requested";
        }
        if matches!(act, Action::Clearsite) {
            return self.sites.remove_test(self.api);
        }
        if self.busy()
            || !experiments::safe(f)
            || self.observer.as_ref().and_then(|s| s.read()).is_none()
        {
            return "Wait for idle outdoor free roam";
        }
        match act {
            Action::Spawncrate => self.props.spawn(f),
            Action::Inspectcrate => self.props.inspect(),
            Action::Reviewcash | Action::Reviewbank => {
                self.permit.review(f, matches!(act, Action::Reviewcash))
            }
            Action::Permitcash | Action::Permitbank => {
                self.permit.place(f, matches!(act, Action::Permitcash))
            }
            Action::Forgetprop => self.sites.forget_physical(),
            Action::Takebag => self.sites.take_bag(self.api, f),
            Action::Keepbag
            | Action::Keepprop
            | Action::Keeppropa
            | Action::Keeppropb
            | Action::Showprop
            | Action::Spawnprop
            | Action::Spawnbag => self.sites.spawn_physical(self.api, f, act),
            Action::Inspectprop | Action::Collectprop => {
                self.sites
                    .use_physical(self.api, f, matches!(act, Action::Collectprop))
            }
            Action::Weedpreview | Action::Billspreview => self.tests.act(act, f),
            Action::Placecase | Action::Placeloose | Action::Placeapproach => {
                self.sites.place_test(self.api, f, act)
            }
            Action::Approachsite => self.sites.approach(self.api, f),
            Action::Inspectsite => self.sites.inspect_test(self.api, f),
            Action::Lookleft => look::request(1),
            Action::Lookright => look::request(2),
            Action::Lookup => look::request(3),
            Action::Lookdown => look::request(4),
            Action::Collectsite => self.sites.collect_test(f),
            Action::Addunit | Action::Removeunit => self
                .collection
                .automate(f, matches!(act, Action::Removeunit)),
            Action::Credit1 => self.payments.automate(f, 1),
            Action::Credit5 => self.payments.automate(f, 5),
            Action::Credit25 => self.payments.automate(f, 25),
            Action::Debit1 => self.payments.automate(f, -1),
            Action::Debit5 => self.payments.automate(f, -5),
            Action::Debit25 => self.payments.automate(f, -25),
            _ => "Unsupported test",
        }
    }
}
