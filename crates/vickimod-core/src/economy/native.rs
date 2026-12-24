//! Private 1.0.2.1 bindings. All calls run synchronously on the title thread.
//! No pointers or entity handles survive the sample that acquired them.
use super::{
    BANK, BANK_SECONDARY, CASH, Carried, Queries, SAVINGS, STASH, Snapshot, call_native, peek_val,
};

macro_rules! sites {
    ($(($name:ident, $at:literal, $bytes:literal),)*) => {
        $(const $name: usize = $at;)*
        pub(super) const SITES: &[(usize, u128)] = &[$(($name, $bytes),)*];
    };
}
sites! {
(GROUP_CONTROL, 0x2EB7450, 0x8941DA75C93944C1FF4110711A043A43),
(LISTENER_CTOR, 0x1C0ACF2, 0x00E4868B00000528BE894803CE9639E8),
(RECORD_BALANCES, 0x2ECAE5B, 0xE896F2DE61B8417C407083BA084E8B48),
(RECORD_COPY, 0x2ECAF59, 0x0BECB841504E8D480000009024948D48),
(ITEM_TABLE, 0x2EB75F0, 0x950FCE8948A1212100FA8120EC834856),
(GROUP_SCAN, 0x2EB7410, 0xE8C68944CF894428EC83485357565641),
(GROUP_ITEM, 0x2EB74C8, 0x8D4C38588B481D74C08548101A448B48),
(STORAGE_ROOT, 0x2EB775E, 0xC0854870408B4810408B484824448B48),
(PATH_DEFINITION, 0x3338DB0, 0x90B70F5D74C085480787E7E8058B4856),
(RESOLVE, 0xB44D50, 0x894800007800B18D4820EC8348535756),
(LOCAL, 0x2EDE700, 0x009C888B0B74C0854807C78731058B48),
(READY, 0x129270, 0x000EE9C18948CA890A74D28548D08948),
(SUM, 0xB1EF00, 0x245489CE8948000000A0EC8148535756),
(WALLET_SUM, 0xB7CA10, 0x96F2DE61B8417C407083BA1074C98548),
(PATH, 0x3338D40, 0x90B70F5D74C085480787E858058B4856),
(ROUTE, 0x3339ED0, 0x0787D6C0058B481975D2854828EC8348),
(CREDIT, 0x11FC930, 0x8909940441058B01CC7EA78F0FC9854D),
(DEBIT, 0x2EC1E50, 0x58EC8148535557565441554156415741),
(ENTITY, 0x526E340, 0x481E74C08548FB1C8F86E820EC834856),
(CARRIED, 0x522CFB0, 0xCCCCCCCCCCCCCCCCCCCCCC0000000BE9),
(HANDLE, 0x445690, 0x9F68FFE8CF8948D6894828EC83485756),
(CREDIT_BODY, 0x2EC47E0, 0x48EC8148535557565441554156415741),
(DEBIT_ROUTE, 0x2EC22C0, 0x00000108EC8148535756544156415741),
(CREDIT_ROUTE, 0x8F8C70, 0x000110EC814853555756544156415741),
}
const INVALID_TX: usize = 0xAB3_CD80;

pub(super) fn matches(image: &[u8]) -> bool {
    image.len() >= INVALID_TX + 4
        && SITES
            .iter()
            .all(|&(at, expected)| image.get(at..at + 16) == Some(&expected.to_le_bytes()[..]))
}

macro_rules! bind {
    ($base:expr, $rva:ident, $sig:ty) => {
        std::mem::transmute::<usize, $sig>($base + $rva)
    };
}

#[path = "loot_spawn/award.rs"]
pub(super) mod award;
pub(super) mod bank;
#[path = "loot_spawn/preflight.rs"]
pub(in crate::economy) mod preflight;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Change(i64);
pub(super) const MAX_CHANGE: i64 = 100;
impl Change {
    pub(super) fn new(delta: i64) -> Option<Self> {
        (delta != 0 && delta.checked_abs()? <= MAX_CHANGE).then_some(Self(delta))
    }
    pub(super) fn delta(self) -> i64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Balances {
    pub cash: Option<i64>,
    pub bank: Option<i64>,
    pub secondary: Option<i64>,
    pub savings: Option<i64>,
    pub stash: Option<i64>,
    pub blocked: Option<&'static str>,
}

unsafe fn inventory(base: usize, manager: usize, id: u32) -> Option<usize> {
    let inv = unsafe {
        bind!(
            base,
            RESOLVE,
            unsafe extern "system" fn(usize, u32) -> usize
        )(manager, id)
    };
    if inv == 0 {
        return None;
    }
    let kind = peek_val::<u32>(inv.checked_add(12)?)?;
    let storage = peek_val::<usize>(inv.checked_add(16)?)?;
    let count =
        unsafe { bind!(base, READY, unsafe extern "system" fn(u32, usize) -> u32)(kind, storage) };
    (count != 0).then_some(inv)
}

// Both the add and remove planners resolve the default path from the
// currency item. Refuse any fallback to a bank path or unknown destination.
unsafe fn balances(base: usize, inv: usize, id: u32, enabled: bool) -> Balances {
    unsafe {
        let path = bind!(base, PATH, unsafe extern "system" fn(u32) -> usize);
        let sum = bind!(base, SUM, unsafe extern "system" fn(usize, u32, u32) -> i64);
        let held = |key| {
            if path(key) == 0 {
                return None;
            }
            let n = sum(inv, CASH, key);
            (n >= 0).then_some(n)
        };
        let cash = held(super::WALLET);
        let blocked = if !enabled {
            Some("read only profile")
        } else if id >> 24 != 0xC0
            || bind!(base, LOCAL, unsafe extern "system" fn() -> usize)() != inv
        {
            Some("local inventory mismatch")
        } else if peek_val::<usize>(inv + 0x198) != Some(inv) {
            Some("inventory owner mismatch")
        } else if cash
            != Some(bind!(
                base,
                WALLET_SUM,
                unsafe extern "system" fn(usize) -> i64
            )(inv))
        {
            Some("wallet mismatch")
        } else if bind!(base, ROUTE, unsafe extern "system" fn(u32, usize) -> usize)(CASH, 0)
            != path(super::WALLET)
        {
            Some("default route is not wallet")
        } else {
            None
        };
        Balances {
            cash,
            bank: held(BANK),
            secondary: held(BANK_SECONDARY),
            savings: held(SAVINGS),
            stash: held(STASH),
            blocked,
        }
    }
}

// SAFETY: only after matches(), on the sampling thread. Recheck the
// target and all observed holdings immediately before submitting the requested quantity.
pub(super) unsafe fn submit(
    base: usize,
    id: u32,
    expected: Balances,
    change: Change,
) -> Option<u32> {
    let manager = peek_val::<usize>(base + super::MANAGER).filter(|m| *m != 0)?;
    let inv = unsafe { inventory(base, manager, id)? };
    if expected.blocked.is_some() || unsafe { balances(base, inv, id, true) } != expected {
        return None;
    }
    if !expected
        .cash
        .is_some_and(|n| n.checked_add(change.delta()).is_some_and(|v| v >= 0))
    {
        return None;
    }
    let invalid = peek_val::<u32>(base + INVALID_TX)?;
    let mut tx = invalid;
    unsafe {
        match change.delta() {
            // As at 0x1D3F500, use the owning inventory, positive count
            // and default flags. The game builds the item placement plan.
            n if n > 0 => bind!(
                base,
                CREDIT,
                unsafe extern "system" fn(usize, *mut u32, u32, i64, u32, *const u8)
            )(inv, &mut tx, CASH, n, 0xBC94_03C8, &0),
            // Generic remove branch at 0x11FC909 takes the embedded
            // handler and a positive count. A negative add is rejected.
            n => bind!(
                base,
                DEBIT,
                unsafe extern "system" fn(usize, *mut u32, u32, i64, u32)
            )(inv + 0x190, &mut tx, CASH, -n, 0x518E_5C1C),
        }
    }
    (tx != invalid).then_some(tx)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Contents {
    pub loot: Option<EntityLoot>,
    pub id: u32,
    pub model: u64,
    pub items: Vec<(u32, i64, u32)>,
    pub partial: bool,
    pub index: super::storage::Index,
}

// The title returns an entity-local leftover cash field, not a dealer
// quote. A missing loot component returns -1. Zero can also mean no data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct EntityLoot {
    pub cash: Option<i32>,
    pub looted: bool,
}
impl EntityLoot {
    fn from_raw(amount: u64, flag: u64) -> Self {
        let n = amount as i32;
        Self {
            cash: (n >= 0).then_some(n),
            looted: flag == 1,
        }
    }
}
fn field<T: Copy>(ptr: usize, offset: usize) -> Option<T> {
    if ptr == 0 {
        return None;
    }
    peek_val(ptr.checked_add(offset)?)
}

impl Contents {
    // Bounded walk of inventory roots and descendants. Skip roots
    // themselves and preserve raw hashes, quantities and slots.
    fn collect(&mut self, inv: usize) -> Option<()> {
        let mut pending = Vec::new();
        for off in (0x70..0xd8).step_by(8) {
            let root = field::<usize>(inv, off)?;
            if root != 0 {
                pending.push(root);
            }
        }
        let mut seen = Vec::new();
        while let Some(parent) = pending.pop() {
            if seen.contains(&parent) {
                self.partial = true;
                continue;
            }
            seen.push(parent);
            let list = field::<usize>(parent, 8)?;
            let len = usize::from(field::<u16>(parent, 16)?);
            if len > 64 - self.items.len() {
                return None;
            }
            for n in 0..len {
                let item = field::<usize>(list, n * 8)?;
                if field::<usize>(item, 0x30)? != parent {
                    return None;
                }
                let info = field::<usize>(item, 0x38)?;
                self.items
                    .push((field(info, 8)?, field(item, 0x18)?, field(item, 0x40)?));
                pending.push(item);
            }
        }
        Some(())
    }
}

pub(super) unsafe fn read(
    base: usize,
    manager: usize,
    ped: [u64; 2],
    queries: Queries,
    out: &mut Snapshot,
    probe: super::Probe,
    carried: &mut Vec<vickimod_sdk::loot::nearby::Entry>,
) {
    let (enabled, trace) = (probe.writes, probe.trace);
    unsafe {
        // The ready check uses this same storage selector on 1.0.2.1.
        let select = bind!(
            base,
            ITEM_TABLE,
            unsafe extern "system" fn(usize, u32) -> usize
        );
        let index = |inv, player| {
            super::storage::Index::read(inv, player, |storage, kind| select(storage, kind))
        };
        if let Some(inv) = inventory(base, manager, out.inventory) {
            out.held = Some(balances(base, inv, out.inventory, enabled));
            // The capacity native falls back to the default path for
            // absent keys. Suppress that misleading wallet-sized limit.
            let path = bind!(base, PATH, unsafe extern "system" fn(u32) -> usize);
            for (key, cap) in [
                (super::WALLET, &mut out.wallet),
                (BANK, &mut out.bank),
                (BANK_SECONDARY, &mut out.secondary),
                (SAVINGS, &mut out.savings),
                (STASH, &mut out.stash),
            ] {
                if path(key) == 0 {
                    *cap = None;
                }
            }
            if !trace {
                return;
            }
            out.index = index(inv, true);
            out.record = super::storage::Record::read(base, inv);
            out.paths = super::storage::additional(base, |key| {
                let n = bind!(base, SUM, unsafe extern "system" fn(usize, u32, u32) -> i64)(
                    inv, CASH, key,
                );
                let cap = call_native(
                    base + queries.quantity,
                    &[out.inventory.into(), CASH.into(), key.into()],
                )[0] as i64;
                ((n >= 0).then_some(n), (cap >= 0).then_some(cap))
            });
        }
        if !trace {
            return;
        }
        let mut inspect = |model, id, handle: Option<[u64; 2]>| {
            if id == out.inventory || out.contents.iter().any(|c| c.id == id) {
                return;
            }
            let loot = handle.map(|h| {
                EntityLoot::from_raw(
                    call_native(base + queries.loot_cash, &h)[0],
                    call_native(base + queries.looted, &h)[0],
                )
            });
            let mut c = Contents {
                id,
                model,
                loot,
                items: Vec::new(),
                partial: false,
                index: Default::default(),
            };
            if inventory(base, manager, id)
                .and_then(|inv| {
                    c.index = index(inv, false);
                    c.partial = c.index.partial;
                    c.collect(inv)
                })
                .is_none()
            {
                c.partial = true;
            }
            out.contents.push(c);
        };
        let mut first = None;
        if let Carried::Object { model, inventory } = out.carried
            && (inventory.is_some() || probe.nearby)
        {
            let [a, b, ..] = call_native(base + queries.first_carried, &ped);
            let handle = [a, b];
            let same = a != 0 && call_native(base + queries.is_object, &handle)[0] == 1;
            let verified = same
                && inventory.is_some_and(|id| {
                    call_native(base + queries.object_inventory, &handle)[0] as u32 == id
                });
            if let Some(id) = inventory {
                inspect(model, id, verified.then_some(handle));
            }
            if probe.nearby && same && call_native(base + queries.model, &handle)[0] == model {
                first = Some(handle);
                carried.push(super::nearby::object(base, handle, model, verified));
            }
        } else if probe.nearby
            && let Carried::Other { model } = out.carried
        {
            carried.push(vickimod_sdk::loot::nearby::Entry {
                kind: vickimod_sdk::loot::nearby::CARRIED_OTHER,
                model,
                ..Default::default()
            });
        }
        if out.filled_slots < 2 {
            return;
        }
        // Same vickimod-element buffer as the first-object helper at 0x4BEB5A0.
        let entity = bind!(
            base,
            ENTITY,
            unsafe extern "system" fn(*const [u64; 2]) -> usize
        )(&ped);
        if entity == 0 {
            return;
        }
        let mut attached = [0usize; 6];
        let count = bind!(
            base,
            CARRIED,
            unsafe extern "system" fn(usize, *mut usize, u32) -> u32
        )(entity, attached.as_mut_ptr(), 6);
        for ptr in attached
            .into_iter()
            .take(count as usize)
            .filter(|p| *p != 0)
        {
            let mut handle = [0u64; 2];
            bind!(
                base,
                HANDLE,
                unsafe extern "system" fn(usize, *mut [u64; 2])
            )(ptr, &mut handle);
            if handle[0] == 0 || call_native(base + queries.is_object, &handle)[0] != 1 {
                continue;
            }
            let id = call_native(base + queries.object_inventory, &handle)[0] as u32;
            let valid = !matches!(id, 0 | u32::MAX)
                && call_native(base + queries.valid, &[id.into()])[0] == 1;
            let observe = probe.nearby && Some(handle) != first && carried.len() < 6;
            if valid || observe {
                let model = call_native(base + queries.model, &handle)[0];
                if valid {
                    inspect(model, id, Some(handle));
                }
                if observe {
                    carried.push(super::nearby::object(base, handle, model, valid));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loot_field_preserves_zero_and_missing() {
        assert_eq!(EntityLoot::from_raw(u32::MAX as u64, 0).cash, None);
        assert_eq!(
            EntityLoot::from_raw(0, 1),
            EntityLoot {
                cash: Some(0),
                looted: true
            }
        );
        assert_eq!(
            EntityLoot::from_raw(317, 0),
            EntityLoot {
                cash: Some(317),
                looted: false
            }
        );
    }
    #[test]
    fn reads_bounded_children_and_stops_at_bad_links() {
        let mut inv = [0usize; 28];
        let mut root = [0usize; 3];
        let mut item = [0usize; 9];
        let info = [0u32, 0, 0x12345678];
        let list = [item.as_ptr() as usize];
        inv[14] = root.as_ptr() as usize;
        root[1] = list.as_ptr() as usize;
        root[2] = 1;
        item[6] = inv[14];
        item[7] = info.as_ptr() as usize;
        item[3] = 2;
        item[8] = 7;
        let mut contents = Contents {
            id: 3,
            loot: None,
            model: 4,
            items: vec![],
            partial: false,
            index: Default::default(),
        };
        let address = std::hint::black_box(&inv).as_ptr() as usize;
        std::hint::black_box((&root, &item, &list, &info));
        contents.collect(address).unwrap();
        assert_eq!(contents.items, [(0x12345678, 2, 7)]);
        item[6] = 0;
        std::hint::black_box(&item);
        assert!(contents.collect(address).is_none());
        root[2] = 65;
        std::hint::black_box(&root);
        assert!(contents.collect(address).is_none());
    }
}
