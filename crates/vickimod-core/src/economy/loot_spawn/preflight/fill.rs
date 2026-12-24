//! Temporary validation pickup only. The A3 object has a storage root of
//! its own. Original unattended items were observed directly in E2F17C38
//! under F3A2B841, without a player equipment or bag item in between.
use super::*;
use crate::{
    economy::{events, storage},
    host,
    script_context::Owner,
};

const ROOT: u32 = 0xf3a2b841;
const NONE: u32 = 0xa1212100;
const REASON: u32 = 0xc53cd33b;
// Storage root and GUID, transaction construction/cleanup, direct commit.
// 0xDAABA0 is hooked by Core, so check its body and require that observer.
pub(super) const WRITE_SITES: &[(usize, u128)] = &[
    (0x2eb7770, 0x30247c834830244429f8c5204010f8c5),
    (0x5416480, 0xc03100000012e9c18968518b4860418b),
    (0x5416558, 0xc4c35e415e5f5b38c4834820c6448b48),
    (0x2ec2460, 0x8b48cf894930ec834853575656415741),
    (0x2ec2511, 0x30c48348f0894cfe26b5b6e820245c89),
    (0x112dad0, 0xa0f29f0d8b44ce894420ec8348535756),
    (0x112db00, 0x000000017887c76600000018e8078948),
    (0xbfe4e0, 0x0000cfe8ce8948d78920ec8348535756),
    (0x2ec48c0, 0x44c74801482444c62024448930246c89),
    (0x2ec48db, 0x32e860244429f8c5f9894c38244c8948),
    (0x2ec48ee, 0x4cfe6e0623e8fa894cf1894c00458a45),
    (0x2ec4925, 0x6269e8f989485824448d4c5024548b48),
    (0x2ec4943, 0x058b1850ff00000001baf1894c068b49),
    (0x2eba5c5, 0x086f89f057894cf87f8948011078c1c4),
    (0x2eba5e6, 0x48104389f04b8948f85b89480311f8c5),
    (0xdaabb9, 0x000046e81f7ec7894c000000016cba83),
    (0xdaac10, 0xce8948d78948018b4830ec8348535756),
    (0xdaac23, 0x2f245c8d483d75c0840422b2e6e8c189),
    (0xdaac3c, 0xfff18948068b48000001bbe8104e8b48),
    (0xdaae00, 0x8d4830ec834853555756544156415741),
    (0x4e9b520, 0xccccccccccccccccccccccccc308418b),
    (0x4fd5f10, 0xcccccccccccccccccccccc0000000be9),
    (0x4fd5f20, 0x0c75c08400000024e8ce8920ec834856),
    (0x4fd5f50, 0xc3c0940fc0000000f981ff000000e181),
    (0x4fd5f60, 0xc3c0940fd0000000f981ff000000e181),
];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    owner: Owner,
    id: u32,
    serial: u64,
    manifest: Manifest,
    revision: u64,
}

#[derive(Default)]
pub(in crate::economy) struct Fill {
    key: Option<Key>,
    submitted: bool,
    done: bool,
    locked: bool,
}

impl Fill {
    pub(in crate::economy) fn invalidate(&mut self) {
        self.done = false;
        self.locked = true;
    }
    pub(in crate::economy) fn verified(&self) -> bool {
        self.done && !self.locked
    }
    pub(in crate::economy) fn attempted(&self) -> bool {
        self.submitted
    }

    fn stop(&mut self, msg: &str) -> Option<String> {
        self.invalidate();
        Some(format!("physical_bag fill locked {msg}"))
    }

    /// Only world::monitor supplies an ID. It must originate in ensure_once
    /// on this blocked pickup and be revalidated every owner callback.
    pub(in crate::economy) fn sample(
        &mut self,
        ctx: &Context,
        id: u32,
        m: Manifest,
        serial: u64,
    ) -> Option<String> {
        if self.locked {
            return None;
        }
        let key = Key {
            owner: ctx.owner,
            id,
            serial,
            manifest: m,
            revision: host::economy_revision(),
        };
        if !eligible(id, m)
            || serial == 0
            || !host::economy_current()
            || self.key.is_some_and(|old| old != key)
            || std::env::var("VICKIMOD_PHYSICAL_BAG_FILL").as_deref() != Ok("1")
            || !events::bank_ready()
            || (self.key.is_none() && !crate::economy::managed_playground())
        {
            return self.stop("invalid context");
        }
        self.key = Some(key);
        let object = match Object::read(ctx.base, id) {
            Ok(object) => object,
            Err(msg) => return self.stop(msg),
        };
        if self.attempted() {
            let exact = object.counts == m.counts;
            if !exact && (self.done || object.counts != [0; 6]) {
                return self.stop("unexpected stack readback");
            }
            if exact && !self.done {
                self.done = true;
                return Some(format!(
                    "physical_bag fill verified counts={:?}",
                    object.counts
                ));
            }
            return None;
        }
        if object.counts != [0; 6] {
            return self.stop("nonempty destination");
        }
        // Do not retry a refused, partial or uncertain submission.
        // world::service holds the non-reentrant economy permit for this callback.
        if host::economy_revision() != key.revision || !host::economy_current() {
            return self.stop("save changed");
        }
        self.submitted = true;
        match object.send(m) {
            Some(tx) => Some(format!(
                "physical_bag fill submitted tx={tx} counts={:?}",
                m.counts
            )),
            _ => self.stop("submission refused or unconfirmed"),
        }
    }
}

// Never retained across callbacks.
#[derive(PartialEq, Eq)]
struct Object {
    base: usize,
    id: u32,
    inv: usize,
    root: [u64; 2],
    counts: [u32; 6],
}
fn contents(index: &storage::Index) -> Option<[u32; 6]> {
    if index.partial || index.visited != index.stacks.len() || index.visited > 7 {
        return None;
    }
    let mut counts = [0; 6];
    let mut seen = false;
    for row in &index.stacks {
        if row.root {
            if seen
                || row.item != ROOT
                || row.slot != NONE
                || row.count != 1
                || row.class_tag != Some(0x7b7bb1d7)
            {
                return None;
            }
            seen = true;
        } else {
            let i = ITEMS.iter().position(|&(key, _)| key == row.item)?;
            if row.slot != BAG_CONTENTS
                || row.class_tag != Some(0xfe403402)
                || counts[i] != 0
                || !(1..=12).contains(&row.count)
            {
                return None;
            }
            counts[i] = row.count as u32;
        }
    }
    seen.then_some(counts)
}

impl Object {
    fn read(base: usize, id: u32) -> Result<Self, &'static str> {
        let mut stage = "signatures";
        Self::inspect(base, id, &mut stage).ok_or(stage)
    }

    fn inspect(base: usize, id: u32, stage: &mut &'static str) -> Option<Self> {
        if id >> 24 != 0xa3
            || !WRITE_SITES
                .iter()
                .chain(CHECKS)
                .chain(bank::CHECKS)
                .chain(SITES.iter().filter(|(r, _)| {
                    matches!(*r, RESOLVE | READY | ITEM_TABLE | STORAGE_ROOT | LOCAL)
                }))
                .all(|&(r, v)| peek_val::<u128>(base + r) == Some(v))
        {
            return None;
        }
        *stage = "inventory manager";
        let manager = peek_val::<usize>(base + MANAGER).filter(|&p| p != 0)?;
        if field::<u32>(manager, INVENTORY_TABLE_SIZE)? == 0 {
            return None;
        }
        // SAFETY: same inventory lookup and selector as Probe::read.
        *stage = "inventory empty or unready";
        let inv = unsafe { inventory(base, manager, id)? };
        *stage = "object inventory ID or dispatch table";
        let table = field::<usize>(inv, 0)?;
        if field::<u32>(inv, 8)? != id
            || table != base + 0x6393b60
            || field::<usize>(table, 8)? != base + 0x4e9b520
        {
            return None;
        }
        *stage = "storage missing or aliased to local player";
        let storage = field::<usize>(inv, 16)?;
        let local = unsafe { bind!(base, LOCAL, unsafe extern "system" fn() -> usize)() };
        if local == 0 || inv == local || field::<usize>(local, 16)? == storage {
            return None;
        }
        *stage = "storage root identity";
        let ptr = field::<usize>(storage, 0x70)?;
        let root = field::<[u64; 2]>(ptr, 0x20)?;
        if root.contains(&0) || field::<u32>(field::<usize>(ptr, 0x38)?, 8)? != ROOT {
            return None;
        }
        // SAFETY: lookup by the same storage's own root, exactly as at 2EB785B.
        let lookup = unsafe {
            bind!(
                base,
                LOOKUP,
                unsafe extern "system" fn(usize, *const [u64; 2]) -> usize
            )
        };
        *stage = "storage root lookup";
        if unsafe { lookup(storage, &root) } != ptr {
            return None;
        }
        let select = unsafe {
            bind!(
                base,
                ITEM_TABLE,
                unsafe extern "system" fn(usize, u32) -> usize
            )
        };
        let index = storage::Index::read(inv, false, |s, k| unsafe { select(s, k) });
        *stage = "unexpected root, class or stack";
        if index.partial {
            *stage = "partial inventory index";
            return None;
        }
        let counts = contents(&index)?;
        *stage = "storage root child count";
        let n = usize::from(field::<u16>(ptr, 16)?);
        if n + 1 != index.visited {
            return None;
        }
        *stage = "child owner, item, slot or count mismatch";
        let mut remaining = counts;
        for i in 0..n {
            let child = field::<usize>(field::<usize>(ptr, 8)?, 8 * i)?;
            let item = field::<u32>(field::<usize>(child, 0x38)?, 8)?;
            let j = ITEMS.iter().position(|&(k, _)| k == item)?;
            if field::<usize>(child, 0x30)? != ptr
                || field::<u32>(child, 0x40)? != BAG_CONTENTS
                || remaining[j] == 0
                || field::<i64>(child, 0x18)? != i64::from(remaining[j])
            {
                return None;
            }
            remaining[j] = 0;
        }
        *stage = "inventory changed while sampling";
        if remaining != [0; 6]
            || field::<usize>(storage, 0x70)? != ptr
            || field::<usize>(inv, 16)? != storage
        {
            return None;
        }
        Some(Self {
            base,
            id,
            inv,
            root,
            counts,
        })
    }

    fn send(&self, m: Manifest) -> Option<u32> {
        if self.counts != [0; 6]
            || !eligible(self.id, m)
            || Self::read(self.base, self.id).ok()? != *self
        {
            return None;
        }
        #[repr(C, align(16))]
        struct Scratch<const N: usize>([u8; N]);
        type New = unsafe extern "system" fn(usize, u32, u8, u32) -> usize;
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
        type Append = unsafe extern "system" fn(usize, *const u8, u8);
        type Destroy = unsafe extern "system" fn(*mut u8);
        type Release = unsafe extern "system" fn(usize, u32);
        type Submit = unsafe extern "system" fn(usize, *mut u32, *mut usize) -> u32;
        let base = self.base;
        let mut result = peek_val::<u32>(base + INVALID_TX)?;
        let invalid = result;
        let item = Scratch(peek_val::<[u8; 16]>(base + 0xabb6900)?);
        if field::<usize>(base + 0x6394710, 24)? != base + 0xbfe4e0 {
            return None;
        }
        // SAFETY: Same 1.0.2.1 constructor, append and cleanup calls as the
        // checked credit path at 2EC48AE. Each change has the object's own
        // root GUID and contents slot. There is no generic planner fallback.
        unsafe {
            let new: New = std::mem::transmute(base + 0x2ec2410);
            let make: Make = std::mem::transmute(base + 0x2eba520);
            let append: Append = std::mem::transmute(base + 0x15a4f20);
            let destroy: Destroy = std::mem::transmute(base + 0xbfe920);
            let release: Release = std::mem::transmute(base + 0xbfe4e0);
            let commit: Submit = std::mem::transmute(base + 0xdaaba0);
            let mut tx = new(self.inv, REASON, 0, 0);
            if tx == 0 || field::<usize>(tx, 0) != Some(base + 0x6394710) {
                return None;
            }
            let mut appended = 0u32;
            for ((hash, _), n) in ITEMS.into_iter().zip(m.counts).filter(|&(_, n)| n > 0) {
                let mut change = Scratch([0; 512]);
                let slot = Slot {
                    owner: self.root,
                    id: BAG_CONTENTS,
                    quantity: i64::from(n),
                    ..Default::default()
                };
                make(
                    change.0.as_mut_ptr(),
                    hash,
                    slot.quantity,
                    &slot,
                    slot.id,
                    0,
                    REASON,
                    item.0.as_ptr(),
                    0,
                    1,
                );
                append(tx, change.0.as_ptr(), 0);
                destroy(change.0.as_mut_ptr());
                appended += 1;
                if field::<u32>(tx, 0x16c) != Some(appended) {
                    release(tx, 1);
                    return None;
                }
            }
            if appended == 0
                || Self::read(base, self.id).as_ref() != Ok(self)
                || !host::economy_current()
            {
                release(tx, 1);
                return None;
            }
            // The submit routine consumes tx. A returned ID never marks
            // success. Only an exact read on a later owner tick can do so.
            commit(self.inv, &mut result, &mut tx);
        }
        (result != invalid && !matches!(result, 0 | u32::MAX)).then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_object_or_exact_detached_contents_only() {
        use storage::{Index, Stack};
        let root = Stack {
            item: ROOT,
            class_tag: Some(0x7b7bb1d7),
            slot: NONE,
            count: 1,
            root: true,
        };
        let child = Stack {
            item: ITEMS[0].0,
            class_tag: Some(0xfe403402),
            slot: BAG_CONTENTS,
            count: 10,
            root: false,
        };
        let mut index = Index {
            stacks: vec![root],
            visited: 1,
            ..Default::default()
        };
        assert_eq!(contents(&index), Some([0; 6]));
        index.stacks.push(child);
        index.visited = 2;
        assert_eq!(contents(&index), Some([10, 0, 0, 0, 0, 0]));
        for bad in [
            Stack {
                slot: 0x2a0de6f6,
                ..child
            },
            Stack {
                item: CASH,
                ..child
            },
            Stack { count: -1, ..child },
            Stack { count: 13, ..child },
            root,
        ] {
            index.stacks[1] = bad;
            assert_eq!(contents(&index), None);
        }
        index.stacks = vec![root, child, child];
        index.visited = 3;
        assert_eq!(contents(&index), None);
        index.stacks.pop();
        index.visited = 2;
        index.partial = true;
        assert_eq!(contents(&index), None);
    }
}
