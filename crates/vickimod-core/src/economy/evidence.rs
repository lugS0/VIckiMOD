//! Read-only bookmarks for comparing a normal BuckMe transfer or a bag
//! sale to changes in held amounts. No automatic attribution to a vendor.
use super::{CASH, Duration, Instant, Observation, OwnerId, Snapshot};
use crate::dev_overlay::{self, DevTabModel};
use parking_lot::Mutex;
use std::{collections::BTreeMap, sync::LazyLock};

const CHANNEL: u32 = super::InspectorChannel::Evidence as u32;
#[derive(Clone, Debug, PartialEq, Eq)]
struct Context {
    actor: OwnerId,
    slot: String,
    inventory: u32,
    revision: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mark {
    world: Context,
    amounts: BTreeMap<String, i64>,
    carried: Vec<u32>,
    candidates: Vec<super::storage::Stack>,
}
impl Mark {
    fn new(obs: &Observation, revision: u64) -> Option<Self> {
        let s = obs.result.as_ref().ok()?;
        let h = s.held?;
        let mut amounts = BTreeMap::new();
        for (key, v) in [
            ("Cash", h.cash),
            ("BuckMe", h.bank),
            ("B", h.secondary),
            ("Savings", h.savings),
            ("Stash", h.stash),
        ] {
            if let Some(n) = v {
                amounts.insert(key.to_owned(), n);
            }
        }
        for r in &s.paths {
            if let Some(n) = r.held {
                amounts.insert(format!("route-{:08X}", r.key), n);
            }
        }
        // Keep only unique item/slot pairs. Another stack with the same
        // key would make a per-stack difference ambiguous.
        if !s.index.partial {
            let mut slots = BTreeMap::new();
            for stack in s.index.stacks.iter().filter(|s| !s.root) {
                let k = format!("{:08X}@{:08X}", stack.item, stack.slot);
                slots
                    .entry(k)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(stack.count));
            }
            amounts.extend(slots.into_iter().filter_map(|(k, v)| Some((k, v?))));
        }
        for bag in s.contents.iter().filter(|c| !c.partial) {
            // A stack can shrink without losing the object. Compare
            // quantities within one indexed view, never across aliases.
            let mut totals = BTreeMap::new();
            for item in bag.index.stacks.iter().filter(|s| !s.root) {
                let k = format!("bag-{:08X}/{:08X}", bag.id, item.item);
                let total = totals.entry(k).or_insert(Some(0i64));
                *total = total.and_then(|v| v.checked_add(item.count));
            }
            amounts.extend(totals.into_iter().filter_map(|(k, v)| Some((k, v?))));
        }
        let mut carried: Vec<_> = s.contents.iter().map(|c| c.id).collect();
        carried.sort_unstable();
        Some(Self {
            world: Context {
                actor: obs.actor,
                slot: obs.slot.clone(),
                inventory: s.inventory,
                revision,
            },
            amounts,
            carried,
            candidates: s.index.candidates.clone(),
        })
    }
    // This is a description of net changes. Multiple actions can land
    // in one sample. Only the game can confirm an individual payment.
    fn movement(&self, current: &Self) -> Option<&'static str> {
        if self.world != current.world {
            return None;
        }
        let diff = |k: &str| {
            Some(i128::from(*current.amounts.get(k)?) - i128::from(*self.amounts.get(k)?))
        };
        match (diff("Cash")?, diff("BuckMe")?, diff("Savings")?) {
            (0, 0, 0) => None,
            (cash, bank, 0) if cash == -bank => Some(if cash > 0 {
                "BuckMe to cash pattern"
            } else {
                "Cash to BuckMe pattern"
            }),
            (0, bank, 0) => Some(if bank < 0 {
                "Net BuckMe debit"
            } else {
                "Net BuckMe credit"
            }),
            (cash, 0, 0) => Some(if cash < 0 {
                "Net cash debit"
            } else {
                "Net cash credit"
            }),
            _ => Some("Multiple balances changed"),
        }
    }
    fn deltas(&self, current: &Self) -> Vec<String> {
        let mut changes = Vec::new();
        for (key, old) in &self.amounts {
            if let Some(new) = current.amounts.get(key)
                && old != new
            {
                changes.push(format!("{key} {:+}", i128::from(*new) - i128::from(*old)));
            }
        }
        if let Some(pattern) = self.movement(current) {
            changes.push(pattern.to_owned());
        }
        // Keep unknown routes as observations even when amounts match.
        if let Some((&old, &new)) = self
            .amounts
            .get("BuckMe")
            .zip(current.amounts.get("BuckMe"))
            && old != new
        {
            for (key, start) in &self.amounts {
                if !matches!(key.as_str(), "Cash" | "Savings")
                    && !key.starts_with("bag-")
                    && current.amounts.get(key).is_some_and(|end| {
                        i128::from(*end) - i128::from(*start) == i128::from(old) - i128::from(new)
                    })
                {
                    changes.push(format!("Opposite BuckMe change on {key}"));
                }
            }
        }
        if self.carried != current.carried {
            changes.push(format!(
                "Carried {:X?} -> {:X?}",
                self.carried, current.carried
            ));
        }
        // Partial indexes cannot prove a removal or an empty bag. Report
        // only newly observed positive samples while a carried object is involved.
        if !self.carried.is_empty() || !current.carried.is_empty() {
            for item in current
                .candidates
                .iter()
                .filter(|s| s.count > 0 && self.candidates.binary_search(s).is_err())
                .take(8)
            {
                changes.push(format!(
                    "Player sample {:08X} x{} tag {}",
                    item.item,
                    item.count,
                    tag(item)
                ));
            }
        }
        changes
    }
}

#[derive(Default)]
struct Comparison {
    baseline: Option<(Instant, Mark)>,
    result: Vec<String>,
    previous: Option<Mark>,
    page: usize,
    recent: std::collections::VecDeque<String>,
}
impl Comparison {
    fn sample(&mut self, now: Instant, current: Option<Mark>, enter: bool) -> Option<String> {
        let Some(m) = current else {
            let armed = self.baseline.is_some();
            *self = Self::default();
            return armed.then(|| "cancelled=missing_sample".into());
        };
        let mut log = Vec::new();
        if self.previous.as_ref().is_some_and(|p| p.world != m.world)
            || self
                .baseline
                .as_ref()
                .is_some_and(|(start, _)| now.duration_since(*start) >= Duration::from_secs(300))
        {
            if self.baseline.is_some() {
                log.push("cancelled=context_or_timeout".into());
            }
            *self = Self::default();
        }
        if let Some(prev) = &self.previous {
            let delta = prev.deltas(&m);
            if !delta.is_empty() {
                log.push(format!("change={delta:?}"));
            }
        }
        if enter {
            if let Some((_, before)) = self.baseline.take() {
                self.result = before.deltas(&m);
                if self.result.is_empty() {
                    self.result
                        .push("No comparable amount or carry change".into());
                }
                log.push(format!("end={:?} observed={:?}", m.amounts, self.result));
            } else {
                self.result.clear();
                log.push(format!("start={:?} carried={:X?}", m.amounts, m.carried));
                self.baseline = Some((now, m.clone()));
            }
            self.page = 0;
        }
        let event = (!log.is_empty()).then(|| {
            format!(
                "slot={} actor={:?} rev={} {}",
                m.world.slot,
                m.world.actor,
                m.world.revision,
                log.join(" ")
            )
        });
        self.previous = Some(m);
        event
    }
}

fn tag(s: &super::storage::Stack) -> String {
    s.class_tag
        .map_or_else(|| "?".into(), |tag| format!("{tag:08X}"))
}
fn detail(s: &Snapshot, recent: &std::collections::VecDeque<String>) -> Vec<String> {
    let mut rows = Vec::new();
    for c in &s.contents {
        rows.push(format!(
            "Object {:08X}   {}{}",
            c.id,
            c.index.visited,
            if c.partial { " partial" } else { " indexed" }
        ));
        if let Some(loot) = c.loot {
            let cash = loot.cash.map_or_else(|| "?".into(), |n| n.to_string());
            rows.push(format!("  Loot cash field {cash}   looted {}", loot.looted));
        }
        let start = rows.len();
        // Do not add duplicate observations from two different views.
        for item in c.index.stacks.iter().filter(|s| !s.root) {
            rows.push(format!(
                "  {:08X} x{}  tag {}",
                item.item,
                item.count,
                tag(item)
            ));
        }
        for (hash, n, slot) in &c.items {
            if !c
                .index
                .stacks
                .iter()
                .any(|v| !v.root && (v.item, v.count, v.slot) == (*hash, *n, *slot))
            {
                rows.push(format!("  tree {hash:08X} x{n}  slot {slot:08X}"));
            }
        }
        if start == rows.len() {
            rows.push("  No object item rows".into());
        }
        for root in c.index.stacks.iter().filter(|s| s.root) {
            rows.push(format!("  root {:08X} x{}", root.item, root.count));
        }
    }
    if !recent.is_empty() {
        rows.push("Recent inventory events".into());
        rows.extend(recent.iter().rev().cloned());
    }
    for r in s.paths.iter().filter(|r| r.held.is_some_and(|v| v > 0)) {
        rows.push(format!("Route {:08X} {:?} / {:?}", r.key, r.held, r.cap));
    }
    rows.push(format!(
        "Player index {}{}",
        s.index.visited,
        if s.index.partial { " partial" } else { "" }
    ));
    for stack in &s.index.stacks {
        let name = if stack.item == CASH {
            "Cash".into()
        } else {
            format!("{:08X}?", stack.item)
        };
        rows.push(format!(
            "{name} {}   slot {:08X}{}",
            stack.count,
            stack.slot,
            if stack.root { " root" } else { "" }
        ));
    }
    rows
}

pub(super) fn observe(
    now: Instant,
    obs: Option<&Observation>,
    revision: u64,
    preview: Vec<String>,
    summary: Vec<String>,
) -> Option<String> {
    static STATE: LazyLock<Mutex<Comparison>> = LazyLock::new(Default::default);
    super::catalog::show();
    let mut st = STATE.lock();
    let input = dev_overlay::poll_input_for_channel(CHANNEL);
    let active = input.inspector_open && input.is_active_tab && !input.f10_menu_open;
    let mark = obs.and_then(|o| Mark::new(o, revision));
    let event = st.sample(now, mark, active && input.nav_confirm);
    st.recent.extend(preview);
    while st.recent.len() > 6 {
        st.recent.pop_front();
    }
    let mut tab = DevTabModel {
        tab_name: "Evidence".into(),
        status_line: "Waiting for an inventory".into(),
        ..Default::default()
    };
    if let Some(m) = &st.previous
        && let Some(s) = obs.and_then(|o| o.result.as_ref().ok())
    {
        let mut rows = summary;
        rows.extend(st.result.clone());
        rows.extend(detail(s, &st.recent));
        let pages = rows.len().div_ceil(10).max(1);
        tab.status_line = format!(
            "{:?}   {}   Read only   Up/Down",
            m.world.actor, m.world.slot
        );
        if active && input.nav_up != input.nav_down {
            st.page = if input.nav_down {
                st.page + 1
            } else {
                st.page + pages - 1
            };
        }
        st.page %= pages;
        let action = if st.baseline.is_some() {
            "finish comparison"
        } else {
            "mark before"
        };
        tab.rows.push(format!(
            "Enter to {action}   Page {}/{}",
            st.page + 1,
            pages
        ));
        tab.rows
            .extend(rows.into_iter().skip(st.page * 10).take(10));
    }
    dev_overlay::publish_tab(CHANNEL, tab);
    event
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mark(bank: i64, second: i64) -> Mark {
        Mark {
            world: Context {
                actor: OwnerId::Lucia,
                slot: "A".into(),
                inventory: 2,
                revision: 3,
            },
            amounts: BTreeMap::from([("BuckMe".into(), bank), ("other".into(), second)]),
            carried: vec![3],
            candidates: vec![],
        }
    }
    #[test]
    fn payment_patterns_require_all_balances_and_a_stable_context() {
        let account = |cash, bank| {
            let mut m = mark(bank, 0);
            m.amounts.insert("Cash".into(), cash);
            m.amounts.insert("Savings".into(), 1_000_000);
            m
        };
        let before = account(0, 489840);
        let after = account(100, 489740);
        assert_eq!(before.movement(&after), Some("BuckMe to cash pattern"));
        assert_eq!(after.movement(&before), Some("Cash to BuckMe pattern"));
        assert_eq!(
            before.movement(&account(0, 489800)),
            Some("Net BuckMe debit")
        );
        assert_eq!(before.movement(&before), None);
        assert_eq!(before.movement(&mark(1, 2)), None);
        let mut changed = after;
        changed.world.revision += 1;
        assert_eq!(before.movement(&changed), None);
    }
    #[test]
    fn partial_player_index_only_reports_new_observations_around_carry() {
        let mut current = mark(1, 2);
        let mut prior = current.clone();
        prior.carried.clear();
        current.candidates.push(super::super::storage::Stack {
            item: 13,
            class_tag: Some(99),
            count: 1,
            slot: 9,
            root: false,
        });
        assert_eq!(
            prior.deltas(&current)[1],
            "Player sample 0000000D x1 tag 00000063"
        );
        assert_eq!(current.deltas(&prior), ["Carried [3] -> []"]);
        current.carried.clear();
        assert!(prior.deltas(&current).is_empty());
    }
    #[test]
    fn compares_opposing_account_changes_and_sale_without_guessing_proceeds() {
        let mut c = Comparison::default();
        let t = Instant::now();
        c.sample(t, Some(mark(489814, 1000000)), true);
        c.sample(t, Some(mark(489819, 999995)), true);
        assert_eq!(
            c.result,
            ["BuckMe +5", "other -5", "Opposite BuckMe change on other"]
        );
        let mut after = mark(500, 0);
        after.carried.clear();
        assert_eq!(
            mark(400, 0).deltas(&after),
            ["BuckMe +100", "Carried [3] -> []"]
        );
        after.amounts.remove("BuckMe");
        assert_eq!(mark(400, 0).deltas(&after), ["Carried [3] -> []"]);
    }
    #[test]
    fn indexed_stacks_are_counted_once_for_partial_sales() {
        use crate::economy::{
            inspector::tests::sample,
            native::Contents,
            storage::{Index, Stack},
        };
        let mut o = sample(4);
        let item = Stack {
            item: 12,
            class_tag: Some(32),
            slot: 45,
            count: 3,
            root: false,
        };
        o.result.as_mut().unwrap().contents.push(Contents {
            id: 7,
            loot: None,
            model: 18,
            partial: false,
            items: vec![(12, 3, 45)],
            index: Index {
                discovery: None,
                keys: Default::default(),
                bags: vec![],
                visited: 2,
                candidates: vec![],
                partial: false,
                stacks: vec![item, item],
            },
        });
        let before = Mark::new(&o, 1).unwrap();
        assert_eq!(before.amounts["bag-00000007/0000000C"], 6);
        o.result.as_mut().unwrap().contents[0].index.stacks[1].count = 1;
        assert_eq!(
            before.deltas(&Mark::new(&o, 1).unwrap()),
            ["bag-00000007/0000000C -2"]
        );
        o.result.as_mut().unwrap().contents[0].partial = true;
        assert!(before.deltas(&Mark::new(&o, 1).unwrap()).is_empty());
    }
    #[test]
    fn changes_across_saves_or_actors_are_never_reported_as_sales() {
        for n in 0..4 {
            let mut c = Comparison::default();
            let now = Instant::now();
            c.sample(now, Some(mark(1, 2)), true);
            let mut m = mark(20, 0);
            match n {
                0 => m.world.actor = OwnerId::Jason,
                1 => m.world.revision += 1,
                2 => m.world.slot = "B".into(),
                _ => m.world.inventory += 1,
            }
            assert!(c.sample(now, Some(m), false).unwrap().contains("cancelled"));
            assert!(c.baseline.is_none() && c.result.is_empty());
        }
    }
}
