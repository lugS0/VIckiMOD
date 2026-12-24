//! Verify that the title can route a validation preset exclusively to or from
//! checking. Neither lookup uses the default cash path. The returned slot
//! contains title-owned identities and must not outlive this call.
//! Observed conventions also documented by PengVIn and VISE (Kerosene).
use super::*;
pub(in crate::economy) const CHECKS: &[(usize, u128)] = &[
    (0x2ec2410, 0x89410288442724548D48D08928EC8348),
    (0x2eba520, 0x4400000148EC81485355575656415741),
    (0x15a4f20, 0x245C8D4800000218EC81485357565641),
    (0xbfe920, 0xB8AE058D4820EC834853575656415741),
    (0x5b66d00, 0xCCCCCCCCCCCCCCCCCCCCCCFC21BC8BE9),
    (0x1d82990, 0x89482F24448D4868EC83485357565641),
    (0x1d829c3, 0x78C1C4C28948244A10F8C5184210F8C5),
    (0x1d82a98, 0x078B48F98948C33C89480000016C8E89),
    (0x2ec1f69, 0x00000000902484C748000003C024948B),
    (0x2ec1f7c, 0x9C2484C60000009824948910254C8D4B),
    (0x2ec1f90, 0x1178C1C40110F8C500000088248C894C),
    (0x2ec1fa1, 0x8B000000B8249C89000000B024848948),
    (0x2ec1fd1, 0x1CE8C031450000008824948D48F1894C),
    (0x2ec48ae, 0xE1014D60244C8D4807CF204A0528F8C5),
    (0x2ec491b, 0x4C5024548B481E74000000016CBE8341),
    (0x2ec223e, 0xEE8951E8F289483824448D4C084F8B48),
    (0x4d9c130, 0xCCCCCCCCCCCCCCCCCCCCCC0000001BE9),
    (0x2ec1e97, 0x840000041AE820244411F8C508498B48),
    (0x2ec2312, 0x8548C0940FCF3949084E8B48107E8D4C),
    (0x2ec1f29, 0x22740000257C834B2A740030257C8343),
    (0x2ec1f4b, 0x0E750018257C834B08740010257C834B),
    (0x2ec488c, 0x6D7400213C834B7474C0853021448B43),
];
pub(in crate::economy) fn matches(image: &[u8]) -> bool {
    image.len() == 0xB06D000
        && CHECKS
            .iter()
            .all(|&(at, v)| image.get(at..at + 16) == Some(&v.to_le_bytes()[..]))
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(super) struct Slot {
    pub(super) owner: [u64; 2],
    pub(super) existing: [u64; 2],
    pub(super) quantity: i64,
    pub(super) reserved: u64,
    pub(super) id: u32,
    pub(super) pad: u32,
}
#[repr(C, align(16))]
pub(super) struct Slots {
    pub(super) capacity: u32,
    pub(super) count: u32,
    pub(super) data: *mut Slot,
    pub(super) local: [Slot; 4],
}
fn available(s: &Slot, delta: i64) -> bool {
    matches!(delta, -25 | -5 | -1 | 1 | 5 | 25)
        && delta.checked_abs() == Some(s.quantity)
        && matches!(s.id, 0x006854CF | 0x9E5F7B71)
        && !s.owner.contains(&0)
        && (delta > 0 || !s.existing.contains(&0))
}

// Both planners append rows even after the requested amount is exhausted
// (0x2EB84AC and 0x2EC2DAD). Count allocations, not visited storage paths.
// Never filter by account first: an extra allocation anywhere is ambiguous.
fn single_allocation(list: &Slots, delta: i64) -> Option<Slot> {
    if list.capacity as usize != list.local.len() {
        return None;
    }
    let rows = list.local.get(..list.count as usize)?;
    let mut allocated = rows.iter().filter(|s| s.quantity != 0);
    let slot = allocated.next()?;
    (allocated.next().is_none() && available(slot, delta)).then_some(*slot)
}

// SAFETY: verified 1.0.2.1 layout. Called from the sampling thread with a valid permit.
// 0x2EC1E97 and 0x2EC4860 use the same four inline slots. The fifth
// argument selects a registered path set instead of the wallet fallback.
unsafe fn route(
    base: usize,
    id: u32,
    held: Balances,
    delta: i64,
    diagnostic: &mut Option<String>,
) -> Option<(usize, Slot)> {
    if !CHECKS
        .iter()
        .chain(
            SITES
                .iter()
                .filter(|(at, _)| matches!(*at, PATH | CREDIT_ROUTE | DEBIT_ROUTE)),
        )
        .all(|&(at, v)| peek_val::<u128>(base + at) == Some(v))
        || !matches!(delta, -25 | -5 | -1 | 1 | 5 | 25)
        || held.blocked.is_some()
        || held.secondary != Some(0)
        || held.bank?.checked_add(delta)? < 0
    {
        return None;
    }
    let manager = peek_val::<usize>(base + super::super::MANAGER).filter(|m| *m != 0)?;
    let inv = unsafe { inventory(base, manager, id)? };
    if unsafe { balances(base, inv, id, true) } != held {
        return None;
    }
    let path = unsafe { bind!(base, PATH, unsafe extern "system" fn(u32) -> usize)(BANK) };
    if path == 0 {
        return None;
    }
    type Find = unsafe extern "system" fn(usize, u32, i64, *mut Slots, usize, usize) -> u8;
    let mut list = Slots {
        capacity: 4,
        count: 0,
        data: std::ptr::null_mut(),
        local: Default::default(),
    };
    list.data = list.local.as_mut_ptr();
    let find = unsafe {
        if delta > 0 {
            bind!(base, CREDIT_ROUTE, Find)
        } else {
            bind!(base, DEBIT_ROUTE, Find)
        }
    };
    let ok = unsafe { find(inv, CASH, delta.checked_abs()?, &mut list, path, 0) };
    if list.data != list.local.as_mut_ptr() {
        if !list.data.is_null() {
            // Only the title frees its out-of-line slot array.
            let free: unsafe extern "system" fn(*mut Slot) =
                unsafe { std::mem::transmute(base + 0x4d9c130) };
            unsafe {
                free(list.data);
            }
        }
        return None;
    }
    if ok != 0
        && let Some(slot) = single_allocation(&list, delta)
    {
        return Some((inv, slot));
    }
    // Only scalar diagnostics for a refused route. Do not log native identities.
    let rows: Vec<_> = list
        .local
        .iter()
        .take(list.count as usize)
        .map(|s| format!("{:08X}x{}", s.id, s.quantity))
        .collect();
    *diagnostic = Some(format!(
        "route_refused ok={ok} capacity={} count={} rows={rows:?}",
        list.capacity, list.count
    ));
    None
}

// Only scalar slot keys cross the arm/confirmation boundary. Never retain
// the query, transaction, native GUIDs or change storage between ticks.
pub(in crate::economy) unsafe fn preview(
    base: usize,
    id: u32,
    held: Balances,
    delta: i64,
    diagnostic: &mut Option<String>,
) -> Option<u32> {
    unsafe { route(base, id, held, delta, diagnostic) }.map(|(_, s)| s.id)
}

#[repr(C, align(16))]
struct Scratch<const N: usize>([u8; N]);

// 0x2EC1F69 builds this descriptor on the stack from the slot planner's
// existing-item identity. The append routine copies the fields synchronously.
#[repr(C)]
struct Removal {
    table: usize,
    reserved: u64,
    reason: u32,
    flags: u32,
    guid: [u64; 2],
    units: i64,
    item: u32,
    pad: u32,
}
const _: () = assert!(
    std::mem::offset_of!(Removal, guid) == 0x18
        && std::mem::offset_of!(Removal, item) == 0x30
        && size_of::<Removal>() == 0x38
);

// SAFETY: Checked by Probe::configure and the title's active executor. The
// report and submission observers must already be installed on this image.
pub(in crate::economy) unsafe fn send(
    base: usize,
    id: u32,
    held: Balances,
    delta: i64,
    expected_slot: u32,
) -> Option<u32> {
    if !super::super::events::bank_ready() {
        return None;
    }
    let (inv, s) = unsafe { route(base, id, held, delta, &mut None)? };
    if s.id != expected_slot
        || !CHECKS
            .iter()
            .all(|&(at, v)| peek_val::<u128>(base + at) == Some(v))
    {
        return None;
    }
    let invalid = peek_val::<u32>(base + INVALID_TX)?;
    let item = Scratch(peek_val::<[u8; 16]>(base + 0xABB6900)?);
    let reason = if delta > 0 { 0xBC9403C8 } else { 0x518E5C1C };
    type New = unsafe extern "system" fn(usize, u32, u8, u32) -> usize;
    type Append = unsafe extern "system" fn(usize, *const u8, u8);
    type Make = unsafe extern "system" fn(
        *mut u8,
        u32,
        i64,
        *const Slot,
        u32,
        u8,
        u32,
        *const u8,
        usize,
        u8,
    );
    type Destroy = unsafe extern "system" fn(*mut u8);
    type Commit = unsafe extern "system" fn(usize, *mut u32, *mut usize) -> u32;
    // SAFETY: one validated bank slot, no storage edits. Each builder
    // and destructor matches the supported title's corresponding call site.
    unsafe {
        let new: New = std::mem::transmute(base + 0x2EC2410);
        let mut tx = new(inv, reason, 0, 0);
        if tx == 0 {
            return None;
        }
        if delta > 0 {
            let make: Make = std::mem::transmute(base + 0x2EBA520);
            let append: Append = std::mem::transmute(base + 0x15A4F20);
            let destroy: Destroy = std::mem::transmute(base + 0xBFE920);
            let mut change = Scratch([0; 512]);
            make(
                change.0.as_mut_ptr(),
                CASH,
                s.quantity,
                &s,
                s.id,
                0,
                reason,
                item.0.as_ptr(),
                0,
                1,
            );
            append(tx, change.0.as_ptr(), 0);
            destroy(change.0.as_mut_ptr());
        } else {
            let append: Append = std::mem::transmute(base + 0x5B66D00);
            let change = Removal {
                table: base + 0x66E4B30,
                reserved: 0,
                reason,
                flags: 0,
                guid: s.existing,
                units: s.quantity,
                item: CASH,
                pad: 0,
            };
            append(tx, (&raw const change).cast(), 0);
        }
        if peek_val::<u32>(tx + 0x16C) != Some(1) {
            // The unsubmitted request still belongs to this call (0x2EC4943).
            let table = peek_val::<usize>(tx).filter(|&p| p != 0)?;
            let remove = peek_val::<usize>(table.checked_add(24)?)
                .filter(|p| (base..base + 0xB06D000).contains(p))?;
            let release: unsafe extern "system" fn(usize, u32) = std::mem::transmute(remove);
            release(tx, 1);
            return None;
        }
        // This call consumes tx. The original observer records the returned ID.
        let commit: Commit = std::mem::transmute(base + 0xDAABA0);
        let mut result = invalid;
        commit(inv, &mut result, &mut tx);
        (result != invalid && result != 0 && result != u32::MAX).then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan() -> Slots {
        let mut list = Slots {
            count: 4,
            capacity: 4,
            data: std::ptr::null_mut(),
            local: [Slot::default(); 4],
        };
        list.local[0] = Slot {
            id: 0x006854CF,
            quantity: 1,
            owner: [1, 2],
            existing: [3, 4],
            ..Default::default()
        };
        list.local[1].id = 0x9E5F7B71;
        list
    }

    #[test]
    fn four_rows_with_one_allocation_allow_both_unit_plans() {
        for pos in 0..4 {
            let mut list = plan();
            list.local.swap(0, pos);
            for delta in [-1, 1] {
                assert_eq!(single_allocation(&list, delta).unwrap().id, 0x006854CF);
            }
        }
        let mut list = plan();
        list.local[0].existing = [0, 0];
        assert!(single_allocation(&list, 1).is_some());
        assert!(single_allocation(&list, -1).is_none());
    }

    #[test]
    fn presets_need_the_whole_amount_on_one_checking_slot() {
        for d in [-25i64, -5, 5, 25] {
            let mut list = plan();
            list.local[0].quantity = d.abs();
            assert_eq!(single_allocation(&list, d).unwrap().quantity, d.abs());
            list.local[0].quantity -= 1;
            assert!(single_allocation(&list, d).is_none());
            list.local[1] = list.local[0];
            list.local[1].quantity = 1;
            assert!(single_allocation(&list, d).is_none());
        }
        for d in [i64::MIN, -26, -2, 0, 2, 100, i64::MAX] {
            let mut list = plan();
            list.local[0].quantity = d.saturating_abs();
            assert!(single_allocation(&list, d).is_none());
        }
    }

    #[test]
    fn refuses_extra_allocations_even_on_unrecognized_paths() {
        for delta in [-1, 1] {
            for quantity in [-1, 1, 2, i64::MAX] {
                let mut list = plan();
                list.local[3] = list.local[0];
                list.local[3].quantity = quantity;
                assert!(single_allocation(&list, delta).is_none());
                list.local[3].id = 0xF8248DC6;
                assert!(single_allocation(&list, delta).is_none());
            }
            let mut list = plan();
            list.local[0].quantity = 0;
            assert!(single_allocation(&list, delta).is_none());
            list.local[0].quantity = 1;
            list.local[0].id = 0xF8248DC6;
            assert!(single_allocation(&list, delta).is_none());
        }
    }

    #[test]
    fn checks_planner_bounds_before_reading_inline_rows() {
        let mut list = plan();
        for count in [0, 5, u32::MAX] {
            list.count = count;
            assert!(single_allocation(&list, 1).is_none());
        }
        list.count = 1;
        list.local[1] = list.local[0];
        assert!(single_allocation(&list, 1).is_some());
        list.capacity = 0;
        assert!(single_allocation(&list, 1).is_none());
    }

    #[test]
    fn single_unit_slots_require_existing_item_for_debit() {
        assert_eq!(size_of::<Slot>(), 0x38);
        assert_eq!(std::mem::offset_of!(Slot, id), 0x30);
        assert_eq!(std::mem::offset_of!(Slots, local), 16);
        let mut s = Slot {
            id: 0x006854CF,
            quantity: 1,
            owner: [1, 2],
            ..Default::default()
        };
        assert!(available(&s, 1));
        assert!(!available(&s, -1));
        s.existing = [3, 4];
        assert!(available(&s, -1));
        assert!(!available(&s, 2));
        s.quantity = 2;
        assert!(!available(&s, 1));
        s.quantity = 1;
        s.id = 0xF8248DC6;
        assert!(!available(&s, 1));
        s.id = 0;
        assert!(!available(&s, -1));
        assert!(!matches(&[]));
    }
}
