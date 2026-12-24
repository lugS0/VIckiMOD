//! Secondary observation of the game's indexed inventory. A tree walk
//! alone misses detached stacks and the root at storage + 0x70.
//! Copy bounded data on the sampling thread. Never retain game pointers.
pub(super) mod discovery;
use super::{CASH, peek_val};
use crate::memory::peek_bytes;
use std::collections::{BTreeMap, BTreeSet};

const GROUP: usize = 0x190;
const MAX_GROUPS: usize = 256;
const MAX_ITEMS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Stack {
    pub item: u32,
    pub class_tag: Option<u32>,
    pub slot: u32,
    pub count: i64,
    pub root: bool,
}
// The credit and debit planners copy a node's 16-byte identity at +0x20
// (1.0.2.1 sites 2EB8707, 2EB8394, 2EC2CB1 and 2EC2D5F). Keep it
// private to Core. An object handle or container model cannot identify a slot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct BagKeys {
    pub owner: [u64; 2],
    pub stacks: BTreeMap<u32, [u64; 2]>,
}
const EQUIPMENT: u32 = 0xADD53A2D;

// An empty, unrecognized piece of equipment may not be a bag.
pub(super) fn supported_container(id: u32, has_contents: bool) -> bool {
    !matches!(
        id,
        0 | u32::MAX
            | EQUIPMENT
            | super::CASH
            | super::WALLET
            | super::BANK
            | super::BANK_SECONDARY
            | super::SAVINGS
            | super::STASH
    ) && !vickimod_sdk::loot_spawn::trial::ITEMS
        .iter()
        .any(|&(i, _)| i == id)
        && (has_contents || super::bag_item(id))
}

fn bag_keys(ptr: usize, bag: Stack, kids: &[usize], rows: &[Stack]) -> Option<BagKeys> {
    let parent = field::<usize>(ptr, 0x30)?;
    let equipped = children(parent)?;
    if field::<u32>(field::<usize>(parent, 0x38)?, 8)? != EQUIPMENT
        || !equipped.contains(&ptr)
        || bag.count != 1
        || !super::carry_slot(bag.slot)
        || !supported_container(bag.item, !kids.is_empty())
        || kids.len() != rows.len()
    {
        return None;
    }
    let owner = field::<[u64; 2]>(ptr, 0x20)?;
    let mut stacks = BTreeMap::new();
    for (&child, row) in kids.iter().zip(rows) {
        let key = field::<[u64; 2]>(child, 0x20)?;
        if stack(child, false)? != *row
            || row.slot != super::BAG_CONTENTS
            || row.item == bag.item
            || stacks.insert(row.item, key).is_some()
        {
            return None;
        }
    }
    (field::<[u64; 2]>(ptr, 0x20)? == owner
        && stack(ptr, false)? == bag
        && field::<usize>(ptr, 0x30)? == parent
        && children(parent)? == equipped
        && children(ptr)? == kids)
        .then_some(BagKeys { owner, stacks })
}
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Index {
    pub discovery: Option<Box<vickimod_sdk::loot::discovery::Snapshot>>,
    pub stacks: Vec<Stack>,
    pub candidates: Vec<Stack>,
    pub keys: BTreeMap<u32, BagKeys>,
    pub bags: Vec<(u32, u32, Vec<Stack>)>,
    pub visited: usize,
    pub partial: bool,
}
impl std::fmt::Display for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "visited={} partial={} [", self.visited, self.partial)?;
        for (slot, id, items) in &self.bags {
            write!(f, "bag_slot={slot:08X} container={id:08X} ")?;
            for item in items {
                write!(f, "{:08X}x{} ", item.item, item.count)?;
            }
        }
        for s in &self.stacks {
            write!(
                f,
                "{}{:08X}x{}@{:08X} ",
                if s.root { "root/" } else { "" },
                s.item,
                s.count,
                s.slot
            )?;
            if let Some(tag) = s.class_tag {
                write!(f, "tag={tag:08X} ")?;
            }
        }
        write!(f, "]")
    }
}
fn word(bytes: &[u8], offset: usize) -> usize {
    usize::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}
fn field<T: Copy>(ptr: usize, off: usize) -> Option<T> {
    if ptr == 0 {
        return None;
    }
    peek_val(ptr.checked_add(off)?)
}

// 0x2EB7410 walks 16 signed control bytes followed by 16 24-byte
// records. At 0x2EB74C8 the final word of each occupied record is
// the item pointer. Reject changing headers and inconsistent counts.
fn entries(table: usize, seen: &mut BTreeSet<usize>) -> Option<()> {
    let head = peek_bytes(table, 16)?;
    let groups = u32::from_le_bytes(head[..4].try_into().ok()?) as usize;
    let count = u32::from_le_bytes(head[4..8].try_into().ok()?) as usize;
    if groups > MAX_GROUPS || count > groups * 16 || count > MAX_ITEMS {
        return None;
    }
    if groups == 0 {
        return Some(());
    }
    let data = peek_bytes(word(&head, 8), groups * GROUP)?;
    if peek_bytes(table, 16)? != head {
        return None;
    }
    let mut total = 0;
    for group in data.as_chunks::<GROUP>().0 {
        for (n, tag) in group[..16].iter().enumerate() {
            // 0x2EB7450 tests signed overflow of 0 - control.
            // Only the empty sentinel 0x80 overflows.
            if *tag == 0x80 {
                continue;
            }
            let ptr = word(group, 0x20 + n * 24);
            if ptr == 0 || !ptr.is_multiple_of(8) || total >= MAX_ITEMS {
                return None;
            }
            seen.insert(ptr);
            total += 1;
        }
    }
    (total == count).then_some(())
}
fn stack(ptr: usize, root: bool) -> Option<Stack> {
    let item = peek_bytes(ptr, 0x44)?;
    let info = word(&item, 0x38);
    let hash = field::<u32>(info, 8)?;
    let class_tag = field::<u32>(info, 0x10);
    let count = i64::from_le_bytes(item[0x18..0x20].try_into().ok()?);
    let slot = u32::from_le_bytes(item[0x40..].try_into().ok()?);
    if hash == 0 || count < 0 || field::<usize>(ptr, 0x38)? != info {
        return None;
    }
    Some(Stack {
        item: hash,
        class_tag,
        slot,
        count,
        root,
    })
}
// Only descend through the player equipment root and the title carry slots.
// Bound every array and verify both parent links and the array header.
fn children(ptr: usize) -> Option<Vec<usize>> {
    let list = field::<usize>(ptr, 8)?;
    let n = field::<u16>(ptr, 16)?;
    if n > 64 {
        return None;
    }
    let mut result = Vec::new();
    for i in 0..usize::from(n) {
        let child = field::<usize>(list, i * 8)?;
        if child == 0 || result.contains(&child) || field::<usize>(child, 0x30)? != ptr {
            return None;
        }
        result.push(child);
    }
    (field::<usize>(ptr, 8)? == list && field::<u16>(ptr, 16)? == n).then_some(result)
}
fn carried_stacks(
    roots: &BTreeSet<usize>,
    keys: &mut BTreeMap<u32, BagKeys>,
) -> Vec<(u32, u32, Vec<Stack>)> {
    let mut bags = Vec::new();
    let mut pending: Vec<_> = roots.iter().copied().map(|p| (p, 0u8)).collect();
    let mut visited = BTreeSet::new();
    while let Some((ptr, depth)) = pending.pop() {
        if !visited.insert(ptr) {
            continue;
        }
        if visited.len() > 160 {
            return Vec::new();
        }
        let Some(info) = field::<usize>(ptr, 0x38) else {
            continue;
        };
        let Some(id) = field::<u32>(info, 8) else {
            continue;
        };
        if let Some(slot) = field::<u32>(ptr, 0x40).filter(|&slot| super::carry_slot(slot)) {
            let Some(bag) = stack(ptr, false).filter(|b| b.item == id && b.slot == slot) else {
                return Vec::new();
            };
            let Some(kids) = children(ptr) else {
                return Vec::new();
            };
            let Some(mut stacks) = kids
                .iter()
                .map(|&p| stack(p, false))
                .collect::<Option<Vec<_>>>()
            else {
                return Vec::new();
            };
            if stacks.iter().any(|s| s.slot != super::BAG_CONTENTS)
                || children(ptr).as_ref() != Some(&kids)
            {
                return Vec::new();
            }
            if let Some(k) = bag_keys(ptr, bag, &kids, &stacks) {
                keys.insert(slot, k);
            } else if !super::bag_item(id) {
                // Unidentified equipment stays discovery-only. Do not
                // authorize another slot while its peer is unresolved.
                return Vec::new();
            }
            stacks.sort_unstable();
            bags.push((slot, id, stacks));
        } else if (depth == 0 || id == EQUIPMENT)
            && depth < 2
            && let Some(kids) = children(ptr)
        {
            pending.extend(kids.into_iter().map(|p| (p, depth + 1)));
        }
    }
    bags.sort_unstable();
    bags
}
impl Index {
    pub(super) fn read(inv: usize, player: bool, select: impl FnOnce(usize, u32) -> usize) -> Self {
        let mut index = Self::default();
        if index.collect(inv, player, select).is_none() {
            index.discovery = None;
            index.partial = true;
        }
        index
    }
    fn collect(
        &mut self,
        inv: usize,
        player: bool,
        select: impl FnOnce(usize, u32) -> usize,
    ) -> Option<()> {
        let storage = field::<usize>(inv, 16).filter(|v| *v != 0)?;
        let kind = field::<u32>(inv, 12)?;
        let table = select(storage, kind);
        let mut pointers = BTreeSet::new();
        let mut roots = BTreeSet::new();
        if entries(table, &mut pointers).is_none() {
            self.partial = true;
        }
        let indexed = if player && !self.partial {
            pointers.clone()
        } else {
            BTreeSet::new()
        };
        let mut items = Vec::new();
        // Inventory-owned roots and the storage root are separate. Include
        // storage children even when the normal selector returns a subtable.
        let storage_root = field::<usize>(storage, 0x70)?;
        if storage_root != 0 {
            roots.insert(storage_root);
            let len = usize::from(field::<u16>(storage_root, 16)?);
            if len <= 64 {
                let list = field::<usize>(storage_root, 8)?;
                for n in 0..len {
                    if let Some(p) = field::<usize>(list, n * 8).filter(|p| *p != 0) {
                        pointers.insert(p);
                    } else {
                        self.partial = true;
                    }
                }
            } else {
                self.partial = true;
            }
        }
        for off in (0x70..0xd8).step_by(8) {
            if let Some(root) = field::<usize>(inv, off).filter(|p| *p != 0) {
                roots.insert(root);
            }
        }
        if player {
            self.bags = carried_stacks(&roots, &mut self.keys);
        }
        pointers.extend(roots.iter().copied());
        for ptr in pointers {
            let root = roots.contains(&ptr);
            let Some(s) = stack(ptr, root) else {
                self.partial = true;
                continue;
            };
            if player {
                items.push((ptr, s));
            }
            self.visited += 1;
            // Restrict player logs to currency and high-count candidates.
            // Bag inventories retain all readable records, including roots.
            if !player || s.item == CASH || s.count >= 1000 {
                self.stacks.push(s);
            } else if !s.root {
                self.candidates.push(s);
            }
        }
        if player {
            self.discovery = discovery::scan(inv, storage, table, &indexed, &items, self.partial);
        }
        self.stacks.sort_unstable();
        self.candidates.sort_unstable();
        if field::<usize>(inv, 16)? != storage {
            self.discovery = None;
            self.stacks.clear();
            self.candidates.clear();
            self.bags.clear();
            self.keys.clear();
            return None;
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_bag_checks_parent_links_and_distinct_slots() {
        let mut root = [0usize; 9];
        let mut bag = [0usize; 9];
        let mut child = [0usize; 9];
        let root_info = [0u32, 0, 0xADD53A2D, 0, 0];
        let bag_info = [0u32, 0, super::super::BAG, 0, 0];
        let info = [0u32, 0, 0x961EDE90, 0, 0];
        let r = root.as_ptr() as usize;
        let b = bag.as_ptr() as usize;
        let bags = [b];
        let children = [child.as_ptr() as usize];
        root[7] = root_info.as_ptr() as usize;
        root[1] = bags.as_ptr() as usize;
        root[2] = 1;
        bag[7] = bag_info.as_ptr() as usize;
        bag[6] = r;
        bag[8] = 0x2A0DE6F6;
        bag[3] = 1;
        bag[1] = children.as_ptr() as usize;
        bag[2] = 1;
        child[3] = 44;
        child[6] = b;
        child[7] = info.as_ptr() as usize;
        child[8] = super::super::BAG_CONTENTS as usize;
        std::hint::black_box((
            &root, &bag, &child, &root_info, &bag_info, &info, &bags, &children,
        ));
        let roots = BTreeSet::from([r]);
        bag[4] = 11;
        bag[5] = 22;
        child[4] = 33;
        child[5] = 44;
        std::hint::black_box((&bag, &child));
        let mut keys = BTreeMap::new();
        let result = carried_stacks(&roots, &mut keys);
        assert_eq!(keys[&0x2A0DE6F6].owner, [11, 22]);
        assert_eq!(keys[&0x2A0DE6F6].stacks[&0x961EDE90], [33, 44]);
        let custom_info = [0u32, 0, 0xABCDEF77, 0, 0];
        bag[7] = custom_info.as_ptr() as usize;
        std::hint::black_box((&bag, &custom_info));
        let mut custom = BTreeMap::new();
        assert_eq!(carried_stacks(&roots, &mut custom)[0].1, 0xABCDEF77);
        assert_eq!(custom, keys);
        bag[2] = 0;
        std::hint::black_box(&bag);
        custom.clear();
        assert!(carried_stacks(&roots, &mut custom).is_empty());
        assert!(custom.is_empty());
        bag[2] = 1;
        bag[3] = 2;
        std::hint::black_box(&bag);
        carried_stacks(&roots, &mut custom);
        assert!(custom.is_empty());
        bag[3] = 1;
        std::hint::black_box(&bag);
        bag[6] = 0;
        std::hint::black_box(&bag);
        assert!(carried_stacks(&roots, &mut BTreeMap::new()).is_empty());
        bag[6] = r;
        std::hint::black_box(&bag);
        assert_eq!(result[0].2[0].count, 44);
        child[6] = r;
        std::hint::black_box(&child);
        assert!(carried_stacks(&roots, &mut BTreeMap::new()).is_empty());
    }
    #[test]
    fn reads_alternate_root_and_detached_records_once() {
        let mut inv = [0usize; 28];
        let mut storage = [0usize; 16];
        let mut root = [0usize; 9];
        let info = [0u32, 0, CASH, 0, 1];
        let mut child = [0usize; 9];
        let mut detached = [0usize; 9];
        let other = [0u32, 0, 0x12345678, 0, 2];
        let mut group = [0u8; GROUP];
        group[..16].fill(0x80);
        let list = [child.as_ptr() as usize];
        root[1] = list.as_ptr() as usize;
        root[2] = 1;
        root[7] = other.as_ptr() as usize;
        child[7] = info.as_ptr() as usize;
        child[3] = 489814;
        detached[7] = other.as_ptr() as usize;
        detached[3] = 3;
        for (n, p) in [(0, list[0]), (15, detached.as_ptr() as usize)] {
            group[n] = if n == 0 { 0 } else { 0x7f };
            let start = 0x20 + n * 24;
            group[start..start + 8].copy_from_slice(&p.to_le_bytes());
        }
        inv[2] = storage.as_ptr() as usize;
        storage[12] = 1 + (2usize << 32);
        storage[13] = group.as_ptr() as usize;
        storage[14] = root.as_ptr() as usize;
        std::hint::black_box((
            &storage, &root, &list, &child, &detached, &group, &info, &other,
        ));
        let read = |player| {
            Index::read(
                std::hint::black_box(&inv).as_ptr() as usize,
                player,
                |s, _| s + 0x60,
            )
        };
        let result = read(false);
        assert!(!result.partial);
        assert_eq!(result.visited, 3);
        assert_eq!(result.stacks.iter().filter(|s| s.root).count(), 1);
        assert!(result.stacks.iter().any(|s| s.count == 3));
        assert_eq!(read(true).stacks.len(), 1);
        assert!(read(true).candidates.iter().any(|s| s.class_tag == Some(2)));
        storage[12] = MAX_GROUPS + 1;
        std::hint::black_box(&storage);
        let alternate = read(false);
        assert!(alternate.partial);
        assert!(alternate.stacks.iter().any(|s| s.count == 489814));
    }
    #[test]
    fn unreadable_or_inconsistent_table_never_reports_empty_success() {
        let mut set = BTreeSet::new();
        for head in [[1usize, 0], [1 << 32, 0], [usize::MAX, 0]] {
            assert!(entries(std::hint::black_box(&head).as_ptr() as usize, &mut set).is_none());
        }
        assert!(Index::read(0, false, |_, _| panic!()).partial);
    }
}

// The optional transaction listener is installed at inventory + 0x528
// by 0x1C0ACF2. 0x2ECAD00 captures wallet, combined bank and stash into
// the record at listener + 0x10. This cache may lag or coalesce events.
// It is independent evidence, never a BuckMe history entry or receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Record {
    kind: u32,
    code: u32,
    cash: i64,
    combined: i64,
    stash: i64,
}
impl Record {
    pub(super) fn read(base: usize, inv: usize) -> Option<Self> {
        let listener = field::<usize>(inv, 0x528)?;
        if field::<usize>(listener, 0)? != base.checked_add(0x6397030)?
            || field::<usize>(listener, 8)? != inv
        {
            return None;
        }
        let start = listener.checked_add(0x50)?;
        let raw = peek_bytes(start, 0x80)?;
        if peek_bytes(start, 0x80)? != raw || field::<usize>(inv, 0x528)? != listener {
            return None;
        }
        let kind = u32::from_le_bytes(raw[4..8].try_into().ok()?);
        if kind == 0 {
            return None;
        }
        Some(Self {
            kind,
            code: u32::from_le_bytes(raw[..4].try_into().ok()?),
            cash: word(&raw, 0x68) as i64,
            combined: word(&raw, 0x70) as i64,
            stash: word(&raw, 0x78) as i64,
        })
    }
}
impl std::fmt::Display for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "kind={:08X} code={:08X} cash={} combined={} stash={}",
            self.kind, self.code, self.cash, self.combined, self.stash
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Route {
    pub key: u32,
    pub held: Option<i64>,
    pub cap: Option<i64>,
}

// Check candidate names against the title's *registered* path sets.
// Passing an absent path to the capacity query can yield a wallet
// fallback. Never call the quantity helpers for speculative hashes.
fn candidates() -> &'static BTreeSet<u32> {
    static NAMES: std::sync::LazyLock<BTreeSet<u32>> = std::sync::LazyLock::new(|| {
        let mut keys = BTreeSet::new();
        for prefix in [
            "player_currency",
            "currency",
            "player_cash",
            "player",
            "player_currency_bank",
            "player_bank",
            "bank",
            "shared_currency",
            "player_currency_shared",
        ] {
            for suffix in [
                "savings",
                "savings_account",
                "checking",
                "checking_account",
                "chequing",
                "bank",
                "bank_savings",
                "saving",
                "deposit",
                "shared",
                "account",
                "reserve",
                "cash",
                "buckme",
                "buckme_savings",
                "savings_bank",
                "vault",
                "shared_bank",
            ] {
                keys.insert(vickimod_sdk::hash::joaat_ci(&format!(
                    "pathset_{prefix}_{suffix}"
                )));
            }
        }
        for k in [
            super::WALLET,
            super::BANK,
            super::BANK_SECONDARY,
            super::SAVINGS,
            super::STASH,
        ] {
            keys.remove(&k);
        }
        keys
    });
    &NAMES
}
pub(super) fn additional(
    base: usize,
    query: impl FnMut(u32) -> (Option<i64>, Option<i64>),
) -> Vec<Route> {
    // 0x3338D40 checks this sorted table with a 32-byte stride.
    let Some(manager) = field::<usize>(base, 0xABB75A0) else {
        return vec![];
    };
    registered(manager, query).unwrap_or_default()
}
fn registered(
    manager: usize,
    mut query: impl FnMut(u32) -> (Option<i64>, Option<i64>),
) -> Option<Vec<Route>> {
    let ptr = field::<usize>(manager, 0xb0)?;
    let len = usize::from(field::<u16>(manager, 0xb8)?);
    if len == 0 || len > 8192 {
        return None;
    }
    let raw = peek_bytes(ptr, len * 32)?;
    let mut matched = Vec::new();
    for row in raw.as_chunks::<32>().0 {
        let key = u32::from_le_bytes(row[..4].try_into().ok()?);
        if candidates().contains(&key) {
            matched.push(key);
        }
    }
    if field::<usize>(manager, 0xb0)? != ptr || usize::from(field::<u16>(manager, 0xb8)?) != len {
        return None;
    }
    matched.sort_unstable();
    matched.dedup();
    Some(
        matched
            .into_iter()
            .take(8)
            .map(|key| {
                let (held, cap) = query(key);
                Route { key, held, cap }
            })
            .collect(),
    )
}

#[cfg(test)]
mod account_tests {
    use super::*;
    #[test]
    fn candidates_require_present_distinct_keys() {
        let key = *candidates().first().unwrap();
        let table = [
            [super::super::BANK as usize, 0, 0, 0],
            [key as usize, 0, 0, 0],
            [key as usize, 0, 0, 0],
        ];
        let mut manager = [0usize; 24];
        manager[22] = table.as_ptr() as usize;
        manager[23] = 3;
        std::hint::black_box(&table);
        let routes = registered(std::hint::black_box(&manager).as_ptr() as usize, |k| {
            assert_eq!(k, key);
            (Some(987), None)
        })
        .unwrap();
        assert_eq!(
            routes,
            [Route {
                key,
                held: Some(987),
                cap: None
            }]
        );
    }
    #[test]
    fn record_requires_listener_ownership_and_type() {
        let mut inv = [0usize; 166];
        let mut listener = [0usize; 26];
        let addr = inv.as_ptr() as usize;
        inv[165] = listener.as_ptr() as usize;
        listener[0] = 0x6397031;
        listener[1] = addr;
        listener[10] = 5 << 32 | 23;
        listener[23] = 17;
        listener[24] = 421;
        listener[25] = 89;
        std::hint::black_box((&inv, &listener));
        assert_eq!(
            Record::read(1, addr),
            Some(Record {
                kind: 5,
                code: 23,
                cash: 17,
                combined: 421,
                stash: 89
            })
        );
        listener[1] = 0;
        std::hint::black_box(&listener);
        assert!(Record::read(1, addr).is_none());
    }
}
