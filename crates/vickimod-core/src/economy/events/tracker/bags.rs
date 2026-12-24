//! One confirmed carrier at a time. A held prop may hide the bag for a
//! sample. Only reattach its event state to the same inventory in the same
//! player context. A move out of the equipment slots always ends the link.
use super::*;
use vickimod_sdk::loot::{COLLECTION, FILLABLE_BAG, OBJECT};
const CREATE: (u32, u32) = (0x33535186, 0xC53CD33B);
const COLLECT: (u32, u32) = (0x97039A97, 0xC53CD33B);
const MOVE: (u32, u32) = (0xB5AE6C17, 0xDFADCFB3);
const EQUIPMENT: u32 = 0xADD53A2D;

#[derive(Default)]
pub(super) struct Tracking {
    object: u32,
    container: u32,
    slot: u32,
    waiting: Option<Instant>,
    observed: Bag,
}
impl Tracking {
    fn root(
        &mut self,
        id: u32,
        actor: u32,
        root: &Line,
        kind: (u32, u32),
        now: Instant,
    ) -> Option<()> {
        if root.parent != EQUIPMENT || !carry_slot(root.slot) || root.quantity != 1 {
            return None;
        }
        if kind == MOVE && root.delta == 0 && self.object == id && self.container == root.item {
            self.slot = root.slot;
            return Some(());
        }
        if root.delta != 1 {
            return None;
        }
        *self = Self {
            object: id,
            container: root.item,
            slot: root.slot,
            ..Default::default()
        };
        if kind == ACQUIRE {
            self.waiting = Some(now)
        } else if kind == CREATE && root.item == FILLABLE_BAG {
            self.observed = make_bag(id, actor, COLLECTION, &[]);
        } else {
            return None;
        }
        Some(())
    }
    fn contents(
        &mut self,
        id: u32,
        actor: u32,
        event: &Event,
        children: &[&Line],
        now: Instant,
    ) -> Option<()> {
        if self.object != id
            || children.iter().any(|l| {
                l.parent != self.container
                    || l.item == 0
                    || bag_item(l.item)
                    || l.quantity <= 0
                    || l.delta <= 0
            })
        {
            return None;
        }
        let kind = (event.kind, event.code);
        if kind == ACQUIRE {
            let at = self.waiting.take()?;
            if now.saturating_duration_since(at) > Duration::from_secs(2)
                || children.iter().any(|l| l.quantity != l.delta)
            {
                return None;
            }
            let items = combine(children.iter().map(|l| (l.item, l.quantity)))?;
            self.observed = make_bag(id, actor, PICKUP, &items);
        } else if kind == COLLECT && self.observed.inventory == id {
            // A partial or duplicate report must never turn into a second addition.
            let [line] = children else { return None };
            if event.tags[2] != line.item {
                return None;
            }
            let mut counts = BTreeMap::new();
            for item in self.observed.contents().unwrap_or_default() {
                counts.insert(item.item, item.count);
            }
            let prior = counts.get(&line.item).copied().unwrap_or(0);
            if prior.checked_add(line.delta) != Some(line.quantity) {
                return None;
            }
            counts.insert(line.item, line.quantity);
            let items = combine(counts.into_iter())?;
            self.observed = make_bag(id, actor, COLLECTION, &items);
        } else {
            return None;
        }
        Some(())
    }
}

impl Tracker {
    pub(super) fn track(
        &mut self,
        now: Instant,
        s: &Snapshot,
        events: &[Event],
        lost: bool,
        log: &mut Vec<String>,
    ) {
        let object = match s.contents.as_slice() {
            [obj] if s.filled_slots == 1 && obj.id != 0 && obj.model == 0xCC8B2EC5037E818D => {
                Some(obj.id)
            }
            _ => None,
        };
        if self.bag.inventory != 0 && object != Some(self.bag.inventory) {
            log.push(format!("bag_detached id={:08X}", self.bag.inventory));
        }
        self.object = object;
        self.bag = Bag::default();
        let ambiguous = s.filled_slots > 1 || s.contents.len() > 1 || s.index.bags.len() > 1;
        if lost
            || ambiguous
            || object.is_some_and(|id| self.tracking.object != 0 && self.tracking.object != id)
        {
            self.invalidate();
        }
        // The held loot prop can mask the bag handle while the equipment
        // tree still has an authoritative stack list. Reconcile that tree
        // once per sample, never apply the same additions on top of it.
        let tree = match s.index.bags.as_slice() {
            [(slot, container, stacks)]
                if !ambiguous && carry_slot(*slot) && bag_item(*container) =>
            {
                combine(stacks.iter().map(|l| (l.item, l.count)))
                    .map(|items| (*slot, *container, items))
            }
            _ => None,
        };
        let mut removed = false;
        for event in events {
            let kind = (event.kind, event.code);
            let roots: Vec<_> = event.rows().iter().filter(|l| bag_item(l.item)).collect();
            let children: Vec<_> = event
                .rows()
                .iter()
                .filter(|l| bag_item(l.parent) && l.slot == BAG_CONTENTS)
                .collect();
            if roots.is_empty() && children.is_empty() {
                continue;
            }
            if !lost
                && !ambiguous
                && kind == COLLECT
                && let [item] = children.as_slice()
                && item.delta > 0
                && item.item == event.tags[2]
                && let crate::economy::Carried::Object {
                    model,
                    inventory: None,
                } = s.carried
                && model != 0
                && model != 0xCC8B2EC5037E818D
            {
                log.push(format!("loot_prop_candidate tx={} model={model:016X} item={:08X} delta={} mapping=unverified",event.id,item.item,item.delta));
            }
            if let Some(items) = combine(
                children
                    .iter()
                    .map(|l| (l.item, l.delta.checked_abs().unwrap_or(-1))),
            ) {
                let action = if kind == REMOVE && children.iter().all(|l| l.delta < 0) {
                    "Removed"
                } else if kind == COLLECT {
                    "Added to bag"
                } else if kind == ACQUIRE {
                    "Added"
                } else {
                    "Changed"
                };
                self.last_loot = describe(action, &items);
                log.push(format!(
                    "loot_change tx={} parent={:08X} lines={:?}",
                    event.id, children[0].parent, self.last_loot
                ));
            }
            if let [root] = roots.as_slice() {
                log.push(format!(
                    "bag_move tx={} container={:08X} parent={:08X} slot={:08X} delta={:+}",
                    event.id, root.item, root.parent, root.slot, root.delta
                ));
            }
            if !roots.is_empty() {
                removed = !matches!(roots.as_slice(),[r] if r.parent==EQUIPMENT && carry_slot(r.slot) && r.quantity==1 && r.delta>=0);
            }
            if tree.is_some() && !removed && (kind == CREATE || kind == COLLECT) {
                continue;
            }
            let Some(id) = object.filter(|_| !lost && !ambiguous) else {
                self.invalidate();
                continue;
            };
            if !roots.is_empty() {
                let [root] = roots.as_slice() else {
                    self.invalidate();
                    continue;
                };
                if self
                    .tracking
                    .root(id, self.context.actor, root, kind, now)
                    .is_none()
                {
                    self.invalidate();
                    continue;
                }
            }
            if !children.is_empty()
                && self
                    .tracking
                    .contents(id, self.context.actor, event, &children, now)
                    .is_none()
            {
                self.invalidate();
                log.push(format!("bag_link_reset tx={}", event.id));
            }
        }
        if removed || ambiguous {
            self.invalidate();
            return;
        }
        let Some(id) = object else {
            if let Some((_, _, items)) = tree {
                // Never invent an inventory ID. The UI can display equipped
                // quantities but no plugin snapshot is published until linked.
                self.invalidate();
                self.equipment = items;
            }
            return;
        };
        // Prefer current equipment observations. Never add the tree and the
        // object index together. The game briefly exposes both during pickup.
        if let Some((slot, container, items)) = tree {
            self.bag = make_bag(id, self.context.actor, TREE, &items);
            self.tracking = Tracking {
                object: id,
                container,
                slot,
                observed: self.bag,
                ..Default::default()
            };
        } else if !s.index.bags.is_empty() && self.tracking.observed.len != 0 {
            self.invalidate();
        } else {
            let index = &s.contents[0].index;
            if !index.partial
                && let Some(items) = combine(
                    index
                        .stacks
                        .iter()
                        .filter(|l| !l.root && l.slot == BAG_CONTENTS)
                        .map(|l| (l.item, l.count)),
                )
            {
                self.bag = make_bag(id, self.context.actor, OBJECT, &items);
            } else if self.tracking.object == id && self.tracking.observed.source != TREE {
                self.bag = self.tracking.observed;
            }
        }
    }
}
