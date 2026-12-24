//! Owner-script diagnostics. Probe only predicts one line at a time.
//! The separate validation fill requires a newly initialized object.
#[path = "preflight/fill.rs"]
mod fill;
use super::{
    bank::{self, Slot, Slots},
    *,
};
use crate::{
    economy::{BAG_CONTENTS, INVENTORY_TABLE_SIZE, MANAGER},
    script_context::Context,
};
pub(in crate::economy) use fill::Fill;
use vickimod_sdk::{
    loot::FILLABLE_BAG,
    loot_spawn::{trial::ITEMS, world::physical::Manifest},
};

// The title itself resolves a GUID against the specified inventory storage
// before binding it to a carriable entity (1.0.2.1, 0x3e961cd).
const LOOKUP: usize = 0x5416470;
const CHECKS: &[(usize, u128)] = &[
    (LOOKUP, 0x0e74d0894900087a83481874003a8348),
    (0x3e961cd, 0x854801580295e85024548d4810488b48),
    (0x8f8d85, 0x8d48019fc48d158d48025bf394058d48),
    (0x8f8da6, 0x8b48025be8dce8d88949f2894cf98948),
    (0x2eb8394, 0x24041178c1c400451078c1c420c58349),
    (0x2eb8707, 0x24bc8d4c7024748d4cd68948204a8d48),
    (0x2eb8120, 0x003a834868ec83485355575656415741),
    (0x2eb84ac, 0x04468b020f12a7e80729486024448948),
];

fn eligible(id: u32, m: Manifest) -> bool {
    id >> 24 == 0xa3 && m.model_item == FILLABLE_BAG && m.valid()
}

fn single(rows: &[Slot], count: u32) -> Option<&Slot> {
    let mut allocated = rows.iter().filter(|s| s.quantity != 0);
    let s = allocated.next()?;
    (count > 0
        && s.quantity == i64::from(count)
        && !s.owner.contains(&0)
        && allocated.next().is_none())
    .then_some(s)
}

/// Only call immediately after re-resolving the current spawned pickup in
/// world::monitor. No native identity crosses this callback or reaches logs.
pub(in crate::economy) fn probe(ctx: &Context, id: u32, m: Manifest) -> String {
    let prefix = "physical_bag preflight";
    if !eligible(id, m)
        || !crate::host::economy_current()
        || !CHECKS
            .iter()
            .chain(bank::CHECKS)
            .chain(SITES.iter().filter(|(rva, _)| {
                matches!(*rva, RESOLVE | READY | CREDIT_ROUTE | ROUTE | ITEM_TABLE)
            }))
            .all(|&(rva, v)| peek_val::<u128>(ctx.base + rva) == Some(v))
    {
        return format!("{prefix} unsupported");
    }
    let Some(manager) = peek_val::<usize>(ctx.base + MANAGER).filter(|&p| {
        p != 0
            && p.checked_add(INVENTORY_TABLE_SIZE)
                .and_then(peek_val::<u32>)
                .is_some_and(|n| n > 0)
    }) else {
        return format!("{prefix} manager unavailable");
    };
    // SAFETY: the owner callback has validated this object inventory twice.
    // The production lookup also requires a populated item table.
    let Some(inv) = (unsafe { inventory(ctx.base, manager, id) }) else {
        return format!("{prefix} inventory empty or unready");
    };
    let Some(storage) =
        peek_val::<usize>(inv + 16).filter(|&p| p != 0 && peek_val::<u32>(inv + 8) == Some(id))
    else {
        return format!("{prefix} inventory changed");
    };
    let mut out = String::from(prefix);
    for ((item, _), count) in ITEMS.into_iter().zip(m.counts).filter(|&(_, n)| n != 0) {
        if !crate::host::economy_current()
            || peek_val::<usize>(inv + 16) != Some(storage)
            || peek_val::<u32>(inv + 8) != Some(id)
        {
            return format!("{prefix} inventory changed");
        }
        // SAFETY: setup and thread checks above, fixed manifest allowlist.
        let result = unsafe { line(ctx.base, inv, storage, item, count) };
        out.push_str(&format!(" {item:08X}x{count}={result}"));
    }
    out
}

unsafe fn line(base: usize, inv: usize, storage: usize, item: u32, count: u32) -> String {
    let mut list = Slots {
        capacity: 4,
        count: 0,
        data: std::ptr::null_mut(),
        local: Default::default(),
    };
    list.data = list.local.as_mut_ptr();
    type Find = unsafe extern "system" fn(usize, u32, i64, *mut Slots, usize, usize) -> u8;
    type Lookup = unsafe extern "system" fn(usize, *const [u64; 2]) -> usize;
    // SAFETY: same default planner, scratch capacity and cleanup as award.rs.
    let ok =
        unsafe { bind!(base, CREDIT_ROUTE, Find)(inv, item, i64::from(count), &mut list, 0, 0) };
    if list.data != list.local.as_mut_ptr() {
        if !list.data.is_null() {
            let free: unsafe extern "system" fn(*mut Slot) =
                unsafe { std::mem::transmute(base + 0x4d9c130) };
            unsafe { free(list.data) };
        }
        return "overflow".into();
    }
    let Some(s) = list
        .local
        .get(..list.count as usize)
        .and_then(|r| single(r, count))
        .filter(|_| ok == 1 && list.capacity == 4)
    else {
        return "no-single-route".into();
    };
    if peek_val::<usize>(inv + 16) != Some(storage) {
        return "changed".into();
    }
    // SAFETY: use only the current planner's identity with the same storage.
    let owner = unsafe { bind!(base, LOOKUP, Lookup)(storage, &s.owner) };
    if owner == 0 || peek_val::<[u64; 2]>(owner + 0x20) != Some(s.owner) {
        return "unresolved-owner".into();
    }
    let Some(parent) = peek_val::<usize>(owner + 0x38)
        .filter(|&p| p != 0)
        .and_then(|p| peek_val::<u32>(p + 8))
    else {
        return "unresolved-parent".into();
    };
    format!(
        "slot-{:08X},parent-{parent:08X},contents-{}",
        s.id,
        s.id == BAG_CONTENTS
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn world_only_and_no_split_or_partial_route() {
        let mut m = Manifest {
            model_item: FILLABLE_BAG,
            counts: [1, 0, 0, 0, 0, 0],
        };
        assert!(eligible(0xa3000003, m));
        for bad in [0, 0xc0000003, 0xd0000001, 0xb0000002, u32::MAX] {
            assert!(!eligible(bad, m));
        }
        m.counts[0] = 13;
        assert!(!eligible(0xa3000003, m));
        let s = Slot {
            owner: [1, 2],
            quantity: 1,
            ..Default::default()
        };
        assert!(single(&[s, Slot::default()], 1).is_some());
        assert!(single(&[s, s], 2).is_none());
        assert!(single(&[s], 2).is_none());
        assert!(single(&[Slot { owner: [0, 1], ..s }], 1).is_none());
    }
    #[test]
    #[ignore = "requires local 1.0.2.1 executable"]
    fn verify_local_object_planner() {
        let exe = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let (code, _) = crate::natives::pe_sections(&exe, true).unwrap();
        for &(at, v) in CHECKS.iter().chain(fill::WRITE_SITES) {
            assert!(code.iter().any(|&(rva, bytes)| at >= rva
                && bytes.get(at - rva..at - rva + 16) == Some(&v.to_le_bytes()[..])));
        }
    }
}
