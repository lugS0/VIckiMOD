//! Read-only player inventory discovery. Never feed these candidates into
//! the tracked-bag, settlement or grant paths. Addresses live for one sample.
use super::super::{Observation, accounts, carry_slot};
use super::{BTreeSet, Stack, children, entries, field, stack};
use parking_lot::Mutex;
use std::time::{Duration, Instant};
use vickimod_sdk::loot::discovery::*;

const EQUIPMENT_ROOT: u32 = 0xADD53A2D;
const MAX_NODES: usize = 192;
const MAX_DEPTH: u32 = 5;

#[derive(Default)]
struct Walk {
    visited: BTreeSet<usize>,
    rows: Vec<Row>,
    path: Vec<usize>,
    cyclic: bool,
    partial: bool,
}

fn row(s: Stack, flags: u32) -> Row {
    Row {
        item: s.item,
        slot: s.slot,
        class_tag: s.class_tag.unwrap_or_default(),
        count: s.count,
        flags,
        ..Default::default()
    }
}
impl Walk {
    fn descend(&mut self, ptr: usize, parent: Stack, depth: u32, equipped: bool, kids: &[usize]) {
        if kids.is_empty() {
            return;
        }
        if depth > MAX_DEPTH {
            self.partial = true;
            return;
        }
        let start = self.rows.len();
        self.path.push(ptr);
        for &child in kids {
            if self.path.contains(&child) {
                self.partial = true;
                self.cyclic = true;
                break;
            }
            if self.visited.len() >= MAX_NODES {
                self.partial = true;
                break;
            }
            if !self.visited.insert(child) {
                continue;
            }
            let (Some(s), Some(next)) = (stack(child, false), children(child)) else {
                self.partial = true;
                continue;
            };
            let direct = parent.item == EQUIPMENT_ROOT;
            let mut flags = if direct {
                EQUIPMENT
            } else if equipped {
                CONTENT
            } else {
                0
            };
            if direct && carry_slot(s.slot) {
                flags |= CARRY;
            }
            if !next.is_empty() {
                flags |= CONTAINER;
            }
            let index = self.rows.len();
            self.rows.push(Row {
                parent: parent.item,
                parent_slot: parent.slot,
                depth,
                children: next.len() as u32,
                ..row(s, flags)
            });
            self.descend(child, s, depth + 1, equipped || direct, &next);
            if stack(child, false) != Some(s) || children(child).as_deref() != Some(&next) {
                self.partial = true;
                self.rows.truncate(index);
            }
        }
        self.path.pop();
        if children(ptr).as_deref() != Some(kids) {
            self.partial = true;
            self.rows.truncate(start);
        }
    }

    fn root(&mut self, ptr: usize) {
        if self.visited.len() >= MAX_NODES {
            self.partial = true;
            return;
        }
        if !self.visited.insert(ptr) {
            return;
        }
        let (Some(s), Some(kids)) = (stack(ptr, true), children(ptr)) else {
            self.partial = true;
            return;
        };
        let start = self.rows.len();
        self.cyclic = false;
        self.descend(ptr, s, 1, false, &kids);
        if self.cyclic || stack(ptr, true) != Some(s) {
            self.partial = true;
            self.rows.truncate(start);
        }
    }

    fn finish(mut self) -> Snapshot {
        // Prefer equipment and its contents when a full inventory exceeds the ABI.
        self.rows.sort_unstable_by_key(|r| {
            (
                r.flags & (EQUIPMENT | CONTENT) == 0,
                r.flags & CARRY == 0,
                r.flags & INDEXED != 0,
                r.depth,
                *r,
            )
        });
        let n = self.rows.len().min(MAX_ROWS);
        let mut result = Snapshot {
            len: n as u32,
            partial: u32::from(self.partial || n != self.rows.len()),
            ..Default::default()
        };
        result.entries[..n].copy_from_slice(&self.rows[..n]);
        result
    }
}

fn anchors(inv: usize, storage: usize) -> Option<([usize; 13], usize)> {
    Some((field(inv, 0x70)?, field(storage, 0x70)?))
}

pub(super) fn scan(
    inv: usize,
    storage: usize,
    table: usize,
    indexed: &BTreeSet<usize>,
    items: &[(usize, Stack)],
    partial: bool,
) -> Option<Box<Snapshot>> {
    let owned = anchors(inv, storage)?;
    let mut walk = Walk {
        partial,
        ..Default::default()
    };
    // An equipment node can be indexed directly as well as nested under a
    // root. Visit it first so unrelated inventory branches cannot hide it.
    for &(ptr, s) in items {
        if s.item == EQUIPMENT_ROOT
            && (owned.0.contains(&ptr) || ptr == owned.1 || indexed.contains(&ptr))
        {
            walk.root(ptr);
        }
    }
    for ptr in owned.0.into_iter().chain([owned.1]).filter(|&p| p != 0) {
        walk.root(ptr);
    }
    for &(ptr, s) in items {
        if !s.root && indexed.contains(&ptr) && !walk.visited.contains(&ptr) {
            walk.rows.push(row(s, INDEXED));
        }
    }
    let mut check = BTreeSet::new();
    if !indexed.is_empty() && (entries(table, &mut check).is_none() || &check != indexed) {
        return None;
    }
    if anchors(inv, storage)? != owned || field::<usize>(inv, 16)? != storage {
        return None;
    }
    Some(Box::new(walk.finish()))
}

struct Sample {
    at: Instant,
    revision: u64,
    epoch: u64,
    data: Snapshot,
}
static CACHE: Mutex<Option<Sample>> = Mutex::new(None);

pub(in crate::economy) fn publish(
    at: Instant,
    revision: u64,
    epoch: u64,
    obs: Option<&Observation>,
) {
    *CACHE.lock() = obs.and_then(|o| {
        let s = o.result.as_ref().ok()?;
        if !o.actor.is_campaign_protagonist() || s.inventory >> 24 != 0xc0 || revision == 0 {
            return None;
        }
        let mut data = *s.index.discovery.as_deref()?;
        data.actor = o.actor as u32;
        data.inventory = s.inventory;
        Some(Sample {
            data,
            at,
            revision,
            epoch,
        })
    });
}
extern "system" fn read() -> Snapshot {
    let guard = CACHE.lock();
    if let Some(s) = guard.as_ref()
        && s.epoch == accounts::epoch()
        && s.revision == crate::host::economy_revision()
        && s.at.elapsed() < Duration::from_secs(2)
        && crate::host::economy_current()
    {
        s.data
    } else {
        Snapshot::default()
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_loot_discovery_v1() -> *const DiscoveryV1 {
    static API: DiscoveryV1 = DiscoveryV1 {
        size: size_of::<DiscoveryV1>() as u32,
        version: 1,
        read,
    };
    &API
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_equipment_and_slots_require_verified_parent_edges() {
        let mut inv = [0usize; 28];
        let mut storage = [0usize; 16];
        let mut root = [0usize; 9];
        let mut container = [0usize; 9];
        let mut loot = [0usize; 9];
        let root_info = [0u32, 0, EQUIPMENT_ROOT, 0, 0];
        let container_info = [0u32, 0, 0x11112222, 0, 7];
        let item_info = [0u32, 0, 0x33334444, 0, 8];
        let equipped = [container.as_ptr() as usize];
        let contents = [loot.as_ptr() as usize];
        root[1] = equipped.as_ptr() as usize;
        root[2] = 1;
        root[7] = root_info.as_ptr() as usize;
        container[1] = contents.as_ptr() as usize;
        container[2] = 1;
        container[3] = 1;
        container[6] = root.as_ptr() as usize;
        container[7] = container_info.as_ptr() as usize;
        container[8] = 0x55556666;
        loot[3] = 9;
        loot[6] = container.as_ptr() as usize;
        loot[7] = item_info.as_ptr() as usize;
        loot[8] = 0x77778888;
        inv[2] = storage.as_ptr() as usize;
        inv[14] = root.as_ptr() as usize;
        storage[14] = root.as_ptr() as usize;
        let read = || {
            let r = super::super::Index::read(
                std::hint::black_box(&inv).as_ptr() as usize,
                true,
                |s, _| s + 0x60,
            );
            assert!(r.bags.is_empty());
            r.discovery.unwrap()
        };
        std::hint::black_box((
            &storage,
            &root,
            &container,
            &loot,
            &root_info,
            &container_info,
            &item_info,
            &equipped,
            &contents,
        ));
        let s = read();
        assert_eq!((s.partial, s.len), (0, 2));
        let a = s.entries[0];
        assert_eq!(
            (a.flags, a.item, a.slot, a.children),
            (EQUIPMENT | CONTAINER, 0x11112222, 0x55556666, 1)
        );
        let b = s.entries[1];
        assert_eq!(
            (b.flags, b.parent, b.parent_slot, b.depth),
            (CONTENT, a.item, a.slot, 2)
        );
        assert_eq!(
            (b.count, b.class_tag, b.slot, b.item),
            (9, 8, 0x77778888, 0x33334444)
        );
        loot[6] = 0;
        std::hint::black_box(&loot);
        let missing = read();
        assert_eq!((missing.partial, missing.len), (1, 0));
        container[2] = 0;
        container[8] = 0x2A0DE6F6;
        std::hint::black_box(&container);
        let empty = read();
        assert_eq!(
            (empty.partial, empty.len, empty.entries[0].flags),
            (0, 1, EQUIPMENT | CARRY)
        );
        let loopback = [root.as_ptr() as usize];
        container[1] = loopback.as_ptr() as usize;
        container[2] = 1;
        root[6] = container.as_ptr() as usize;
        std::hint::black_box((&root, &container, &loopback));
        let cycle = read();
        assert_eq!((cycle.partial, cycle.len), (1, 0));
        container[6] = 0;
        std::hint::black_box(&container);
        let invalid = read();
        assert_eq!((invalid.partial, invalid.len), (1, 0));
    }

    #[test]
    fn prioritizes_nested_candidates_and_marks_truncation() {
        let mut w = Walk::default();
        w.rows.resize(
            MAX_ROWS,
            Row {
                flags: INDEXED,
                ..Default::default()
            },
        );
        w.rows.push(Row {
            flags: CONTENT,
            depth: 2,
            ..Default::default()
        });
        let result = w.finish();
        assert_eq!(result.len as usize, MAX_ROWS);
        assert_eq!(result.partial, 1);
        assert_eq!(result.entries[0].flags, CONTENT);
    }

    // Presence of these handlers does not establish a calling convention
    // or authorize registration, creation, or movement of inventory items.
    #[test]
    #[ignore = "requires local executable"]
    fn verify_local_inventory_discovery_candidates() {
        let exe = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let natives = crate::natives::Natives::scan_pe_file(&exe);
        for (hash, rva) in [
            (0x77CCC02E92A2AE4E, 0x03E8E030), // item key validity
            (0x403064B9D68F2E29, 0x03E8D520), // compatible slot count
            (0x9312AD9E88DEF3EB, 0x03E8D580), // compatible slot details
            (0x60C53ABAFCC11B47, 0x03E8A0D0), // children in slot
            (0x4DA0A53541FEDA8E, 0x03E8A130), // child item
            (0x1CBF7518D855D957, 0x03E89E30), // resolve item at slot
            (0x89A26B655BE4EE2C, 0x03E89270), // add by GUID
            (0x7AD89F2F8CBCEE1D, 0x03E89DC0), // equip by GUID
            (0x6B17F62D4AAF7658, 0x03E8AFA0), // move item
            (0x65186BF78E105866, 0x03E8C990), // database collection
        ] {
            assert_eq!(natives.find(hash), Some(rva), "{hash:016X}");
        }
    }
}
