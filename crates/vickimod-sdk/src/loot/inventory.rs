//! SDK views over DiscoveryV1 and BagsV3. Nothing in a discovery snapshot
//! authorizes writes. Plans are bound to an explicit equipment position.
use super::discovery::{CARRY, CONTENT, EQUIPMENT, INDEXED, Row, Snapshot};
use crate::loot_spawn::trial::{
    ARMED, BagView, CONFIRMED, ITEMS, NO_ROUTE, POSITIONS, PRESETS, READY, REFUSED,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    A,
    B,
}
impl Slot {
    pub const ALL: [Self; 2] = [Self::A, Self::B];
    pub const fn id(self) -> u32 {
        POSITIONS[self as usize]
    }
}

/// The title may put an unknown or empty piece of equipment here.
/// Missing or ambiguous contents are distinct from an observed empty list.
pub struct Carrier<'a> {
    pub equipment: &'a Row,
    pub contents: Option<Vec<&'a Row>>,
}
impl Snapshot {
    pub fn carrier(&self, slot: Slot) -> Option<Carrier<'_>> {
        let mut found = self.rows().iter().filter(|r| {
            r.slot == slot.id() && r.flags & (CARRY | EQUIPMENT | INDEXED) == CARRY | EQUIPMENT
        });
        let node = found.next()?;
        if found.next().is_some() || node.item == 0 || node.count != 1 {
            return None;
        }
        let rows: Vec<_> = self
            .rows()
            .iter()
            .filter(|r| {
                r.flags & (CONTENT | INDEXED) == CONTENT
                    && r.parent_slot == slot.id()
                    && r.parent == node.item
                    && r.depth.checked_sub(1) == Some(node.depth)
            })
            .collect();
        Some(Carrier {
            equipment: node,
            contents: (rows.len() == node.children as usize).then_some(rows),
        })
    }
    pub fn carriers(&self) -> impl Iterator<Item = (Slot, Carrier<'_>)> {
        Slot::ALL
            .into_iter()
            .filter_map(|s| Some((s, self.carrier(s)?)))
    }
}

/// Validation-only change to an existing stack. A plan cannot grant
/// anything on its own. Core still resolves the native allocation twice.
#[derive(Clone, Copy, Debug)]
pub struct Change {
    pub item: u32,
    pub actor: u32,
    pub slot: u32,
    pub delta: i64,
    pub before: [i64; 2],
    pub containers: [u32; 2],
}
impl BagView {
    /// None means absent slot, unavailable snapshot or unsupported item.
    pub fn quantity(&self, slot: Slot, item: u32) -> Option<i64> {
        let b = slot as usize;
        let i = ITEMS.iter().position(|e| e.0 == item)?;
        (self.containers[b] != 0 && self.counts[b][i] >= 0).then_some(self.counts[b][i])
    }

    /// Select one explicit slot and supported signed quantity. Preserve
    /// the last unit, one-use budgets, and all existing Core restrictions.
    pub fn select(&self, slot: Slot, item: u32, delta: i64) -> Option<Change> {
        if self.trial.actor > 1
            || !matches!(self.trial.status, READY | REFUSED | NO_ROUTE | CONFIRMED)
            || self.spent & (1 << usize::from(delta < 0)) != 0
            || !PRESETS.contains(&delta)
        {
            return None;
        }
        let n = self.quantity(slot, item)?;
        if n <= 0 || !(1..i64::from(i32::MAX)).contains(&n.checked_add(delta)?) {
            return None;
        }
        Some(Change {
            item,
            actor: self.trial.actor,
            slot: slot.id(),
            delta,
            before: Slot::ALL.map(|s| self.quantity(s, item).unwrap_or(-1)),
            containers: self.containers,
        })
    }
}
impl Change {
    /// Match the complete quote after arming. Do not confirm a mismatch.
    pub fn matches_preview(&self, d: &BagView, sequence: u64) -> bool {
        let t = d.trial;
        sequence != 0
            && t.sequence == sequence
            && t.actor == self.actor
            && t.item == self.item
            && t.status == ARMED
            && d.requested == self.slot
            && d.routed == self.slot
            && d.delta == self.delta
            && d.before == self.before
            && d.containers == self.containers
            && POSITIONS
                .iter()
                .position(|s| *s == self.slot)
                .is_some_and(|i| t.before == self.before[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loot_spawn::trial::Trial;
    #[test]
    fn grouping_uses_parent_position_and_never_guesses_missing_children() {
        let mut s = Snapshot {
            inventory: 1,
            len: 4,
            partial: 1,
            ..Default::default()
        };
        for (i, slot) in Slot::ALL.into_iter().enumerate() {
            s.entries[i] = Row {
                item: 99,
                count: 1,
                slot: slot.id(),
                children: 1,
                depth: 2,
                flags: CARRY | EQUIPMENT,
                ..Default::default()
            };
            s.entries[i + 2] = Row {
                item: 10,
                parent: 99,
                parent_slot: slot.id(),
                count: 2 + i as i64,
                depth: 3,
                flags: CONTENT,
                ..Default::default()
            };
        }
        let values: Vec<_> = s
            .carriers()
            .map(|(_, c)| c.contents.unwrap()[0].count)
            .collect();
        assert_eq!(values, [2, 3]);
        s.len = 3;
        assert!(s.carrier(Slot::B).unwrap().contents.is_none());
        s.entries[1].children = 0;
        assert!(s.carrier(Slot::B).unwrap().contents.unwrap().is_empty());
        s.entries[1].slot = Slot::A.id();
        assert_eq!(s.carriers().count(), 0);
    }
    #[test]
    fn explicit_stack_selection_checks_budget_and_boundaries() {
        let mut d = BagView {
            trial: Trial {
                status: READY,
                ..Default::default()
            },
            containers: [100, 0],
            ..Default::default()
        };
        d.counts[0][0] = 5;
        let item = ITEMS[0].0;
        assert_eq!(d.quantity(Slot::B, item), None);
        assert_eq!(d.quantity(Slot::A, ITEMS[1].0), Some(0));
        assert_eq!(d.quantity(Slot::A, 99), None);
        for n in [0, 3, -5, i64::MAX] {
            assert!(d.select(Slot::A, item, n).is_none());
        }
        for n in [1, -1, 2, -2, 5, 10] {
            assert_eq!(d.select(Slot::A, item, n).unwrap().before, [5, -1]);
        }
        d.spent = 2;
        assert!(d.select(Slot::A, item, -1).is_none());
        d.trial.status = ARMED;
        assert!(d.select(Slot::A, item, 1).is_none());
    }
}
