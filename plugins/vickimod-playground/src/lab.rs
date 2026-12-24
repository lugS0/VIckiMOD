//! Local F11 experiments. Loot plans create a disposable test marker only.
use super::*;
use serde_json::{Value, json};
use vickimod_sdk::{
    loot::{Stack, WEED},
    loot_spawn::Plan,
};
#[derive(Default)]
pub(super) struct Lab {
    units: usize,
    pub(super) result: Option<Value>,
    pub(super) plan: Option<Plan>,
}
impl Lab {
    pub(super) fn count(&self) -> i64 {
        [1, 2, 5, 10][self.units]
    }
    pub(super) fn adjust(&mut self, increase: bool) {
        self.units = (self.units + if increase { 1 } else { 3 }) % 4;
    }
}
impl Play {
    pub(super) fn experiment(&mut self, f: Frame) -> &'static str {
        self.changes.push("experiment");
        self.lab.result = None;
        if f.mission || f.interior || f.vehicle.is_some() {
            return "Stand outside on foot in free roam";
        }
        let Some(api) = self.economy.as_ref() else {
            return "Core unavailable";
        };
        let at = f.ahead(6.);
        let plan = match self.selected {
            6 => Plan::prop(at, WEED),
            7 => Plan::empty(at),
            8 => Plan::filled(
                at,
                &[
                    Stack {
                        item: WEED,
                        count: self.lab.count(),
                    },
                    Stack {
                        item: 0x0E75D177,
                        count: 1,
                    },
                    Stack {
                        item: 0x961EDE90,
                        count: 1,
                    },
                ],
            ),
            _ => {
                let Some(bag) = api
                    .snapshot()
                    .and_then(|v| v.bag)
                    .filter(|b| b.actor == f.actor as u32)
                else {
                    return "No confirmed bag to copy";
                };
                Plan::from_bag(at, &bag)
            }
        };
        let Ok(plan) = plan else {
            return "Invalid loot manifest";
        };
        let Ok(summary) = plan.preview(|id| api.item(id)) else {
            return "Item absent from local catalog";
        };
        let items: Vec<_> = plan.items().iter().map(|s| (s.item, s.count)).collect();
        let msg = self.action(Action::Mark, f);
        if self.station.is_none() {
            return msg;
        }
        self.lab.result = Some(
            json!({"type":"loot","status":"preview_only","details":{"position":at,"items":items,"summary":summary}}),
        );
        self.lab.plan = Some(plan);
        "Preview marker only. No inventory change"
    }
}
pub(super) fn posting(d: vickimod_sdk::buckme::Posting) -> Value {
    use vickimod_sdk::buckme::*;
    let kind = match d.kind {
        PURCHASE => "purchase",
        VEHICLE_SALE => "vehicle_sale",
        TRANSFER => "transfer",
        _ => "test",
    };
    json!({"kind":kind,"actor":d.actor,"transaction":d.transaction,"companion":d.companion,
        "before":d.before,"after":d.after,"reason":d.reason,"source_kind":d.source_kind,
        "parts":d.parts,"shop_context":d.shop,"shop_hint":d.shop_hint(),
        "gross":d.parts[0].max(0),"deduction":-d.parts[0].min(0)-d.parts[1].min(0),
        "evidence":"inventory_and_balance_only"})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preset_selects_only_bounded_counts() {
        let mut lab = Lab::default();
        for expected in [1, 2, 5, 10, 1] {
            assert_eq!(lab.count(), expected);
            lab.adjust(true)
        }
        lab.adjust(false);
        lab.adjust(false);
        assert_eq!(lab.count(), 10);
    }
}
