//! The loot catalog and pickup registry use different identifiers.
//! Never synthesize a placement from a matching label alone. Query the
//! title's exact resolver and check the returned definition's own key.
use super::*;
use six_sdk::{
    hash::{joaat_ci, joaat_cs},
    loot::{FILLABLE_BAG, WEED},
};
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Recipe {
    pub key: u32,
    pub model: u64,
}

pub(super) fn allowed(item: u32) -> bool {
    item == FILLABLE_BAG
        || six_sdk::loot_spawn::trial::ITEMS
            .iter()
            .any(|i| i.0 == item)
}

pub(super) fn select(item: u32, mut registered: impl FnMut(u32) -> bool) -> Option<Recipe> {
    if !allowed(item) {
        return None;
    }
    // The title must recognize the exact key. Only unique English names
    // get name probes. Two visually different jewelry items share a label.
    let names: &[&str] = match item {
        FILLABLE_BAG => &["PICKUP_CUSTOM_SCRIPT"],
        WEED => &["PICKUP_WEED", "PICKUP_DRUGS_WEED", "PICKUP_NARCOTICS_WEED"],
        0x0E75D177 => &["PICKUP_MARKED_BILLS", "PICKUP_MONEY_MARKED_BILLS"],
        0xF0C21B48 => &["PICKUP_PRECIOUS_JEWELRY"],
        0x8F9D8CFA => &[
            "PICKUP_PILLS",
            "PICKUP_DRUGS_PILLS",
            "PICKUP_NARCOTICS_PILLS",
        ],
        _ => &[],
    };
    // Probe both title hash conventions. Multiple distinct matches are
    // ambiguous even if they came from different spellings of one alias.
    let mut keys = Vec::new();
    if item != FILLABLE_BAG {
        keys.push(item);
    }
    for name in names {
        keys.extend([joaat_ci(name), joaat_cs(name.as_bytes())]);
    }
    keys.sort_unstable();
    keys.dedup();
    keys.retain(|&k| k != 0 && registered(k));
    let [key] = keys.as_slice() else { return None };
    Some(Recipe {
        key: *key,
        // Display proxy only. This model does not carry an inventory.
        model: if item == FILLABLE_BAG {
            0xCC8B2EC5037E818D
        } else {
            0
        },
    })
}

// Sampling is diagnostic only. It must never select a substitute definition.
const SAMPLE: usize = 128;

fn payload_key(p: usize) -> Option<u32> {
    if p == 0 {
        return None;
    }
    peek_val(p.checked_add(8)?)
}

fn sample_primary(root: usize, arena: usize, log: &mut String) {
    if root == 0 {
        log.push_str(" primary=absent");
        return;
    }
    let Some(n) = root.checked_add(0x14).and_then(peek_val::<u32>) else {
        log.push_str(" primary=unreadable");
        return;
    };
    let _ = write!(log, " primary={n}");
    if n == 0 {
        return;
    }
    if n > 4096 || arena == 0 {
        log.push_str(" skipped");
        return;
    }
    let bytes = (n as usize).min(SAMPLE) * 4;
    let Some(offsets) = root
        .checked_add(0x18)
        .and_then(peek_val::<usize>)
        .and_then(|table| crate::memory::peek_bytes(table, bytes))
    else {
        log.push_str(" unreadable");
        return;
    };
    // 0x1789705..0x178979f uses offsets into the title arena. Record
    // keys survive unloading. Never follow a dormant payload.
    for &off in offsets.as_chunks::<4>().0 {
        let delta = u32::from_le_bytes(off) as usize;
        let Some(row) = arena
            .checked_add(delta)
            .filter(|_| delta != 0)
            .and_then(peek_val::<[u8; 36]>)
        else {
            log.push_str(" ?");
            continue;
        };
        let key = u32::from_le_bytes(row[32..36].try_into().unwrap());
        let p = usize::from_le_bytes(row[16..24].try_into().unwrap());
        let _ = write!(log, " {key:08X}=");
        if row[0x19] != 1 || p == 0 {
            log.push_str("inactive");
            continue;
        }
        match payload_key(p) {
            Some(k) if k == key => log.push_str("loaded"),
            Some(k) => {
                let _ = write!(log, "mismatch-{k:08X}");
            }
            None => log.push_str("unreadable"),
        }
    }
}

fn sample_fallback(count: u16, table: usize, log: &mut String) {
    let _ = write!(log, " fallback={count}");
    if count == 0 {
        return;
    }
    if count > 4096 || table == 0 {
        log.push_str(" skipped");
        return;
    }
    // 0x17897A1..0x17897CA searches this sorted array by payload key.
    for i in 0..usize::from(count).min(SAMPLE) {
        match table
            .checked_add(i * 8)
            .and_then(peek_val::<usize>)
            .and_then(payload_key)
        {
            Some(k) => {
                let _ = write!(log, " {k:08X}");
            }
            None => log.push_str(" ?"),
        }
    }
}

pub(super) fn lookup(ctx: &Context, item: u32, log: &mut String) -> Option<Recipe> {
    let base = ctx.base;
    // SAFETY: pinned 1.0.2.1 lookup, called synchronously by 0x4C205A7
    // and 0x3341D9D with a single u32 key. Return consumed immediately.
    let resolve: unsafe extern "system" fn(u32) -> usize =
        unsafe { std::mem::transmute(base + 0x17896e0) };
    let mut hits = 0;
    let recipe = select(item, |k| {
        let p = unsafe { resolve(k) };
        let _ = write!(log, " probe={k:08X}/");
        match payload_key(p) {
            Some(id) if id == k => {
                hits += 1;
                log.push_str("match");
                true
            }
            Some(id) => {
                let _ = write!(log, "mismatch-{id:08X}");
                false
            }
            None => {
                log.push_str(if p == 0 { "absent" } else { "unreadable" });
                false
            }
        }
    });
    let _ = write!(log, " matches={hits}");
    if let (Some(root), Some(arena)) = (peek_val(base + 0x856e320), peek_val(base + 0xab83ec0)) {
        sample_primary(root, arena, log);
    } else {
        log.push_str(" primary=unreadable");
    }
    if let (Some(n), Some(table)) = (peek_val(base + 0x856e210), peek_val(base + 0x856e208)) {
        sample_fallback(n, table, log);
    } else {
        log.push_str(" fallback=unreadable");
    }
    recipe
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sample_distinguishes_loaded_inactive_and_mismatched_records() {
        let payload = [0_u32, 0, 0xabcdef01];
        let ptr = payload.as_ptr() as usize;
        let mut arena = [0_u8; 160];
        for (off, key) in [(4, 0xabcdef01_u32), (44, 2), (84, 3)] {
            arena[off + 16..off + 24].copy_from_slice(&ptr.to_le_bytes());
            arena[off + 25] = u8::from(off != 44);
            arena[off + 32..off + 36].copy_from_slice(&key.to_le_bytes());
        }
        let offsets = [4_u32, 44, 84, 0];
        let mut header = [0_u8; 32];
        header[20..24].copy_from_slice(&4_u32.to_le_bytes());
        header[24..].copy_from_slice(&(offsets.as_ptr() as usize).to_le_bytes());
        let mut log = String::new();
        sample_primary(header.as_ptr() as usize, arena.as_ptr() as usize, &mut log);
        let pointers = [ptr, 0];
        sample_fallback(2, pointers.as_ptr() as usize, &mut log);
        assert_eq!(
            log,
            " primary=4 ABCDEF01=loaded 00000002=inactive 00000003=mismatch-ABCDEF01 ? fallback=2 ABCDEF01 ?"
        );
        std::hint::black_box((&payload, &offsets, &arena, &pointers));
    }

    #[test]
    fn empty_and_oversized_tables_never_follow_pointers() {
        let mut log = String::new();
        let mut header = [0_u8; 32];
        sample_primary(0, 0, &mut log);
        sample_primary(header.as_ptr() as usize, 1, &mut log);
        header[20..24].copy_from_slice(&4097_u32.to_le_bytes());
        sample_primary(header.as_ptr() as usize, 1, &mut log);
        sample_fallback(0, 0, &mut log);
        sample_fallback(u16::MAX, 1, &mut log);
        assert_eq!(
            log,
            " primary=absent primary=0 primary=4097 skipped fallback=0 fallback=65535 skipped"
        );
    }

    #[test]
    fn marked_bills_require_one_exact_definition() {
        let upper = joaat_cs(b"PICKUP_MARKED_BILLS");
        let lower = joaat_ci("PICKUP_MARKED_BILLS");
        assert_ne!(upper, lower);
        for key in [upper, lower] {
            assert_eq!(
                select(0x0E75D177, |k| k == key),
                Some(Recipe { key, model: 0 })
            );
        }
        assert_eq!(select(0x0E75D177, |k| [upper, lower].contains(&k)), None);
        assert_eq!(
            select(0x0E75D177, |k| k == joaat_ci("PICKUP_CUSTOM_SCRIPT")),
            None
        );
    }

    #[test]
    fn catalog_does_not_imply_a_known_world_pickup() {
        assert!(select(WEED, |_| false).is_none());
        assert!(select(WEED, |_| true).is_none());
        assert!(select(0x961EDE90, |k| k == joaat_ci("PICKUP_JEWELRY")).is_none());
        assert!(select(0x7C407083, |_| panic!("wallet")).is_none());
        let weed = select(WEED, |k| k == joaat_ci("PICKUP_WEED")).unwrap();
        assert_eq!(weed.model, 0);
        assert_ne!(weed.key, WEED);
        assert!(select(FILLABLE_BAG, |k| k == FILLABLE_BAG).is_none());
        let proxy = select(FILLABLE_BAG, |k| k == joaat_ci("PICKUP_CUSTOM_SCRIPT")).unwrap();
        assert_eq!(proxy.model, 0xCC8B2EC5037E818D);
    }
}
