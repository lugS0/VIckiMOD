//! Bounded trial behind the same build and profile checks as cash credits.
//! 0x2EC483E..4860 plans a generic item with both path arguments null.
//! 0x2EC488C..48E9 checks the destination and creates the inventory change.
//! Only the original generic entry point may submit it, after a fresh plan.
use super::{
    bank::{Slot, Slots},
    *,
};
use crate::economy::BAG_CONTENTS;
use vickimod_sdk::loot_spawn::trial::{ITEMS, PRESETS};
// Additional checks on the exact planner setup (capacity, two null
// arguments), item reason and the submission call inside CREDIT_BODY.
const SITE_CHECKS: &[(usize, u128)] = &[
    (0x2ec4811, 0x5824448948ffffdbf4e8ea8900458a45),
    (0x2ec484e, 0x4411f8c500000004f040c748f8408948),
    (0x2ec485a, 0x04244c8b41fda3440be820244411f8c5),
    (0x2ec48c0, 0x44c74801482444c62024448930246c89),
    (0x2ec4925, 0x6269e8f989485824448d4c5024548b48),
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::economy) struct Route {
    pub owner: [u64; 2],
    pub existing: [u64; 2],
}
pub(in crate::economy) struct Request {
    pub delta: i64,
    pub approved: Option<Route>,
}
pub(in crate::economy) enum Outcome {
    Refused,
    Split,
    Changed,
    Preview(Route),
    Sent(u32),
}

#[cfg(test)]
fn valid(rows: &[Slot]) -> bool {
    valid_delta(rows, 1)
}
fn valid_delta(rows: &[Slot], delta: i64) -> bool {
    let mut nonzero = rows.iter().filter(|s| s.quantity != 0);
    let Some(slot) = nonzero.next() else {
        return false;
    };
    PRESETS.contains(&delta)
        && slot.quantity == delta.abs()
        && (delta > 0 || !slot.existing.contains(&0))
        && slot.id == BAG_CONTENTS
        && !slot.owner.contains(&0)
        && nonzero.next().is_none()
}

// SAFETY: synchronous title thread only. Caller holds the same world/save
// permit and has verified the equipment tree and catalog item.
pub(in crate::economy) unsafe fn run(
    base: usize,
    id: u32,
    held: Balances,
    item: u32,
    request: Request,
    diagnostic: &mut String,
) -> Option<Outcome> {
    let Request { delta, approved } = request;
    if !PRESETS.contains(&delta)
        || !ITEMS.iter().any(|i| i.0 == item)
        || held.blocked.is_some()
        || held.secondary != Some(0)
        || !bank::CHECKS
            .iter()
            .chain(SITE_CHECKS)
            .chain(SITES.iter().filter(|(at, _)| {
                matches!(
                    *at,
                    LOCAL
                        | RESOLVE
                        | READY
                        | WALLET_SUM
                        | SUM
                        | ROUTE
                        | PATH
                        | CREDIT
                        | CREDIT_ROUTE
                        | DEBIT
                        | DEBIT_ROUTE
                        | CREDIT_BODY
                )
            }))
            .all(|&(at, v)| peek_val::<u128>(base + at) == Some(v))
    {
        return None;
    }
    let manager = peek_val::<usize>(base + super::super::MANAGER).filter(|m| *m != 0)?;
    let inv = unsafe { inventory(base, manager, id)? };
    if unsafe { balances(base, inv, id, true) } != held {
        return None;
    }
    let mut list = Slots {
        capacity: 4,
        count: 0,
        data: std::ptr::null_mut(),
        local: Default::default(),
    };
    list.data = list.local.as_mut_ptr();
    type Find = unsafe extern "system" fn(usize, u32, i64, *mut Slots, usize, usize) -> u8;
    // 0x2EC1E97 issues the generic removal plan with two null paths,
    // using the inventory behind the embedded handler at +0x190.
    if delta < 0 && peek_val::<usize>(inv.checked_add(0x198)?) != Some(inv) {
        return None;
    }
    let find = unsafe {
        if delta > 0 {
            bind!(base, CREDIT_ROUTE, Find)
        } else {
            bind!(base, DEBIT_ROUTE, Find)
        }
    };
    let ok = unsafe { find(inv, item, delta.abs(), &mut list, 0, 0) };
    if list.data != list.local.as_mut_ptr() {
        if !list.data.is_null() {
            let free: unsafe extern "system" fn(*mut Slot) =
                unsafe { std::mem::transmute(base + 0x4d9c130) };
            unsafe { free(list.data) };
        }
        return None;
    }
    let rows = list.local.get(..list.count as usize)?;
    *diagnostic = format!(
        "planner={ok} rows={:?}",
        rows.iter()
            .map(|s| format!("{:08X}x{}", s.id, s.quantity))
            .collect::<Vec<_>>()
    );
    if rows.iter().filter(|s| s.quantity != 0).count() > 1 {
        return Some(Outcome::Split);
    }
    if ok != 1 || list.capacity != 4 || !valid_delta(rows, delta) {
        return Some(Outcome::Refused);
    }
    let slot = rows.iter().find(|s| s.quantity != 0)?;
    let route = Route {
        owner: slot.owner,
        existing: slot.existing,
    };
    let Some(previous) = approved else {
        return Some(Outcome::Preview(route));
    };
    if previous != route {
        return Some(Outcome::Changed);
    }
    let invalid = peek_val::<u32>(base + INVALID_TX)?;
    let mut tx = invalid;
    // Same generic item handlers and reason codes as observed collection
    // and generic removal. Never manufacture owners or bypass the planner.
    if delta > 0 {
        unsafe {
            bind!(
                base,
                CREDIT,
                unsafe extern "system" fn(usize, *mut u32, u32, i64, u32, *const u8)
            )(inv, &mut tx, item, delta, 0xC53CD33B, &0)
        }
    } else {
        unsafe {
            bind!(
                base,
                DEBIT,
                unsafe extern "system" fn(usize, *mut u32, u32, i64, u32)
            )(inv + 0x190, &mut tx, item, -delta, 0x518E5C1C)
        }
    };
    Some(Outcome::Sent(if tx == invalid { 0 } else { tx }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_allocations_require_exact_quantity_and_debit_identity() {
        for delta in PRESETS {
            let mut slot = Slot {
                id: BAG_CONTENTS,
                owner: [1, 2],
                quantity: delta.abs(),
                ..Default::default()
            };
            assert_eq!(valid_delta(&[slot], delta), delta > 0);
            slot.existing = [3, 4];
            assert!(valid_delta(&[Slot::default(), slot], delta));
            assert!(!valid_delta(&[slot, slot], delta));
            slot.quantity += 1;
            assert!(!valid_delta(&[slot], delta));
        }
    }
    #[test]
    fn accept_exactly_one_content_unit_and_no_split_or_fallback() {
        let slot = Slot {
            id: BAG_CONTENTS,
            quantity: 1,
            owner: [1, 2],
            ..Slot::default()
        };
        assert!(valid(&[Slot::default(), slot]));
        assert!(!valid(&[slot, slot]));
        for bad in [
            Slot {
                id: 0x006854CF,
                ..slot
            },
            Slot {
                quantity: 2,
                ..slot
            },
            Slot {
                owner: [0, 1],
                ..slot
            },
            Slot {
                quantity: -1,
                ..slot
            },
        ] {
            assert!(!valid(&[bad]));
        }
    }
}
