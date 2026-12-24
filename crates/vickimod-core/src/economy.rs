//! Opt-in diagnostics. The separate, isolated validation mode permits
//! manual wallet tests and confirmation of bounded SDK requests.
pub(crate) mod accounts;
pub(crate) mod catalog;
pub(crate) mod events;
mod evidence;
mod inspector;

/// Only the dedicated profile can accept non-keyboard test requests.
pub(crate) fn managed_playground() -> bool {
    std::env::var("VICKIMOD_PLAYGROUND_AUTOMATION").as_deref() == Ok("1")
        && std::env::var("VICKIMOD_PLAYGROUND_SESSION")
            .is_ok_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        && inspector::validation().is_some()
}
pub(crate) mod loot_spawn;
mod native;
mod nearby;
mod storage;
use crate::{
    host::with_host,
    memory::peek_val,
    natives::{Natives, call_native},
};
use parking_lot::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use vickimod_sdk::state::OwnerId;

// Each active channel drains every navigation key when polled. Keep all
// economy channels in one enum so a duplicate ID is a compile error.
#[repr(u32)]
pub(crate) enum InspectorChannel {
    Economy = 0xEC00_0001,
    Evidence = 0xEC00_0002,
    Loot = 0xEC00_0003,
    BuckMe = 0xEC00_0004,
}

pub(crate) const BANK_CHANNEL: u32 = InspectorChannel::BuckMe as u32;

const BAG: u32 = vickimod_sdk::loot::BAG;
fn bag_item(id: u32) -> bool {
    matches!(id, BAG | vickimod_sdk::loot::FILLABLE_BAG)
}
fn carry_slot(slot: u32) -> bool {
    matches!(slot, 0x2A0DE6F6 | 0x42ED18B0)
}
const BAG_CONTENTS: u32 = 0xE2F17C38;
const CASH: u32 = 0x7C40_7083;
const WALLET: u32 = 0x96F2_DE61;
const BANK: u32 = 0x545A_A73A;
const BANK_SECONDARY: u32 = 0x3CC9_BCDC;
const SAVINGS: u32 = 0x54A4_FBDB;
const STASH: u32 = 0xA176_8710;

// The underlying validity and quantity queries on 1.0.2.1 both dereference
// this global without a null check. Confirm their RIP-relative loads at setup.
const MANAGER: usize = 0x0A92_2BD8;
// The lookup at 0x00B44D50 exits early when the ID table is empty.
const INVENTORY_TABLE_SIZE: usize = 0x77C8;
const MANAGER_LOADS: [usize; 2] = [0x020A_0D0E, 0x03EA_7A0B];

fn manager_load(rva: usize, bytes: &[u8]) -> bool {
    bytes.len() == 7
        && bytes[..3] == [0x48, 0x8B, 0x0D]
        && i64::from(i32::from_le_bytes(bytes[3..].try_into().unwrap())) + rva as i64 + 7
            == MANAGER as i64
}

#[derive(Clone, Copy, Debug)]
struct Queries {
    ped_inventory: usize,
    valid: usize,
    quantity: usize,
    filled_slots: usize,
    first_carried: usize,
    model: usize,
    is_object: usize,
    object_inventory: usize,
    loot_cash: usize,
    looted: usize,
}

impl Queries {
    // Fail closed even if the scanner finds a hash on a different build.
    fn resolve(natives: &Natives) -> Option<Self> {
        let lookup = |hash, rva| natives.find(hash).filter(|&r| r == rva).map(|r| r as usize);
        Some(Self {
            ped_inventory: lookup(0x5C09_919C_EC2D_CB5D, 0x03E8_A2D0)?,
            valid: lookup(0x966C_9177_B27F_5C85, 0x03E8_A450)?,
            quantity: lookup(0xF130_826A_5222_E183, 0x03E8_A700)?,
            filled_slots: lookup(0x0A39_FD3B_B0CC_7794, 0x03C0_BBC0)?,
            first_carried: lookup(0xB0D3_D669_27F9_32D5, 0x04BC_AD20)?,
            model: lookup(0x6DEF_2C9A_2589_560C, 0x03C0_A460)?,
            is_object: lookup(0x5C8A_0210_F5D8_5AB9, 0x03C0_D940)?,
            object_inventory: lookup(0x406B_B357_E4B5_4984, 0x03E8_A270)?,
            loot_cash: lookup(0xFAEE_8DE1_90FD_4A1A, 0x03E866B0)?,
            looted: lookup(0xFD17_A8A9_721B_E166, 0x03C0DE70)?,
        })
    }

    fn read(
        self,
        ped: [u64; 2],
        trace: bool,
        mut call: impl FnMut(usize, &[u64]) -> [u64; 4],
    ) -> Result<Snapshot, &'static str> {
        let inventory = call(self.ped_inventory, &ped)[0] as u32;
        if matches!(inventory, 0 | u32::MAX) || call(self.valid, &[inventory.into()])[0] != 1 {
            return Err("player_inventory");
        }
        let mut quantity = |path: u32| {
            let value =
                call(self.quantity, &[inventory.into(), CASH.into(), path.into()])[0] as i64;
            (value >= 0).then_some(value)
        };
        let wallet = quantity(WALLET);
        let bank = quantity(BANK);
        let secondary = quantity(BANK_SECONDARY);
        let stash = quantity(STASH);
        let savings = quantity(SAVINGS);

        // The count filters some entity types. Record the first carried entity
        // independently, even at zero. Neither read identifies bag contents.
        let (filled_slots, carried) = if trace {
            let filled_slots = call(self.filled_slots, &ped)[0] as u32;
            let [a, b, ..] = call(self.first_carried, &ped);
            let carried = if a == 0 {
                Carried::None
            } else {
                let entity = [a, b];
                let model = call(self.model, &entity)[0];
                if call(self.is_object, &entity)[0] == 1 {
                    let id = call(self.object_inventory, &entity)[0] as u32;
                    let valid =
                        !matches!(id, 0 | u32::MAX) && call(self.valid, &[id.into()])[0] == 1;
                    Carried::Object {
                        model,
                        inventory: valid.then_some(id),
                    }
                } else {
                    Carried::Other { model }
                }
            };
            (filled_slots, carried)
        } else {
            (0, Carried::None)
        };
        Ok(Snapshot {
            inventory,
            wallet,
            bank,
            secondary,
            stash,
            savings,
            held: None,
            index: Default::default(),
            record: None,
            paths: vec![],
            contents: vec![],
            filled_slots,
            carried,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Carried {
    None,
    Other { model: u64 },
    Object { model: u64, inventory: Option<u32> },
}

#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    inventory: u32,
    wallet: Option<i64>,
    bank: Option<i64>,
    secondary: Option<i64>,
    stash: Option<i64>,
    savings: Option<i64>,
    held: Option<native::Balances>,
    index: storage::Index,
    record: Option<storage::Record>,
    paths: Vec<storage::Route>,
    contents: Vec<native::Contents>,
    filled_slots: u32,
    carried: Carried,
}

impl std::fmt::Display for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "inventory={:08X}", self.inventory)?;
        let h = self.held;
        for (name, value) in [
            ("wallet_cap", self.wallet),
            ("bank_primary_cap", self.bank),
            ("bank_secondary_cap", self.secondary),
            ("savings_cap", self.savings),
            ("stash_cap", self.stash),
            ("cash", h.and_then(|v| v.cash)),
            ("bank_primary", h.and_then(|v| v.bank)),
            ("bank_secondary", h.and_then(|v| v.secondary)),
            ("savings", h.and_then(|v| v.savings)),
            ("stash", h.and_then(|v| v.stash)),
        ] {
            match value {
                Some(v) => write!(f, " {name}={v}")?,
                None => write!(f, " {name}=unknown")?,
            }
        }
        write!(
            f,
            " cash_test={:?}",
            h.map_or("not ready", |v| v.blocked.unwrap_or("available"))
        )?;
        write!(f, " player_index=({})", self.index)?;
        if let Some(record) = &self.record {
            write!(f, " inventory_record=({record})")?;
        }
        for r in &self.paths {
            write!(f, " route={:08X}/{:?}/{:?}", r.key, r.held, r.cap)?;
        }
        for c in &self.contents {
            if let Some(v) = c.loot {
                write!(
                    f,
                    " entity_loot={:08X} cash_field={:?} looted={}",
                    c.id, v.cash, v.looted
                )?;
            }
            write!(f, " object_index={:08X}({})", c.id, c.index)?;
            write!(
                f,
                " contents={:08X}/{:016X} partial={} [",
                c.id, c.model, c.partial
            )?;
            for (hash, n, slot) in &c.items {
                write!(f, "{hash:08X}x{n}@{slot:08X} ")?;
            }
            write!(f, "]")?;
        }
        write!(f, " filled_slots={}", self.filled_slots)?;
        match self.carried {
            Carried::None => write!(f, " carried=none"),
            Carried::Other { model } => write!(f, " carried=other model={model:016X}"),
            Carried::Object { model, inventory } => {
                write!(f, " carried=object model={model:016X}")?;
                match inventory {
                    Some(id) => write!(f, " object_inventory={id:08X}"),
                    None => write!(f, " object_inventory=unavailable"),
                }
            }
        }
    }
}

#[derive(PartialEq, Eq)]
struct Observation {
    actor: OwnerId,
    slot: String,
    result: Result<Snapshot, &'static str>,
}

#[derive(Default)]
struct Trace {
    sampled: Option<Instant>,
    logged: Option<(Instant, Observation)>,
}

impl Trace {
    fn due(&mut self, now: Instant) -> bool {
        if self
            .sampled
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(500))
        {
            return false;
        }
        self.sampled = Some(now);
        true
    }

    fn checkpoint(&mut self, now: Instant, seq: u64, obs: Observation) -> Option<String> {
        if let Some((last, previous)) = &self.logged
            && *previous == obs
            && now.duration_since(*last) < Duration::from_secs(30)
        {
            return None;
        }
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let details = match &obs.result {
            Ok(values) => values.to_string(),
            Err(reason) => format!("unavailable={reason}"),
        };
        let line = format!(
            "native_economy utc_ms={ms} tick={seq} slot={} actor={:?} {details}",
            obs.slot, obs.actor
        );
        self.logged = Some((now, obs));
        Some(line)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Probe {
    nearby: bool,
    queries: Option<Queries>,
    trace: bool,
    writes: bool,
    bank_probe: bool,
}

impl Probe {
    pub(crate) fn configure(natives: &Natives, image: &[u8]) -> Option<Self> {
        if std::env::var("VICKIMOD_LOOT_UNIT_TEST").as_deref() == Ok("1")
            && inspector::validation().is_some()
            && std::env::var("VICKIMOD_PLAYGROUND_SESSION")
                .is_ok_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            loot_spawn::configure(natives, image);
            loot_spawn::world::configure(natives, image);
            crate::game_thread::prompts::configure(natives, image);
        }
        Self::from_setting(
            std::env::var("VICKIMOD_ECONOMY_TRACE").ok().as_deref(),
            natives,
            image,
        )
    }

    fn from_setting(setting: Option<&str>, natives: &Natives, image: &[u8]) -> Option<Self> {
        let trace = setting == Some("1");
        let queries = Queries::resolve(natives).filter(|_| {
            native::matches(image)
                && MANAGER_LOADS
                    .iter()
                    .all(|&at| manager_load(at, &image[at..at + 7]))
        });
        (trace || queries.is_some()).then(|| Self {
            nearby: trace
                && queries.is_some()
                && managed_playground()
                && nearby::configure(natives, image),
            queries,
            trace,
            writes: trace && inspector::validation().is_some(),
            bank_probe: trace
                && std::env::var("VICKIMOD_BUCKME_UNIT_TEST").as_deref() == Ok("1")
                && queries.is_some()
                && inspector::validation().is_some()
                && std::env::var("VICKIMOD_PLAYGROUND_SESSION")
                    .is_ok_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                && native::bank::matches(image),
        })
    }

    /// # Safety
    /// Run on the title thread with the same live image used in configure,
    /// and the player handle from this tick's successful position query.
    pub(crate) unsafe fn sample(self, base: usize, ped: [u64; 2], seq: u64) {
        if !self.trace && !accounts::requested() {
            return;
        }
        static TRACE: Mutex<Trace> = Mutex::new(Trace {
            sampled: None,
            logged: None,
        });
        let Some(mut trace) = TRACE.try_lock() else {
            return;
        };
        let now = Instant::now();
        if !trace.due(now) {
            return;
        }
        static INSPECTOR: std::sync::LazyLock<Mutex<inspector::Inspector>> =
            std::sync::LazyLock::new(Default::default);
        let epoch = accounts::epoch();
        let revision = crate::host::economy_revision();
        let subject = with_host(|h| {
            h.economy_subject()
                .map(|(actor, slot)| (actor, slot.to_owned()))
        });
        let mut carried = Vec::new();
        let mut obs = subject.map(|(actor, slot)| {
            let result = self.queries.ok_or("unsupported_build").and_then(|q| {
                let manager = peek_val::<usize>(base + MANAGER)
                    .filter(|m| *m != 0)
                    .ok_or("inventory_manager")?;
                if manager
                    .checked_add(INVENTORY_TABLE_SIZE)
                    .and_then(peek_val::<u32>)
                    .unwrap_or(0)
                    == 0
                {
                    return Err("inventory_manager");
                }
                let mut snap = q.read(ped, self.trace, |rva, args| unsafe {
                    call_native(base + rva, args)
                })?;
                unsafe {
                    native::read(base, manager, ped, q, &mut snap, self, &mut carried);
                }
                Ok(snap)
            });
            Observation {
                actor,
                slot,
                result,
            }
        });
        if let Some(o) = &obs
            && (revision != crate::host::economy_revision()
                || !with_host(|h| h.economy_subject() == Some((o.actor, o.slot.as_str()))))
        {
            obs = None;
        }
        accounts::publish(epoch, revision, now, obs.as_ref());
        if !self.trace {
            return;
        }
        storage::discovery::publish(now, revision, epoch, obs.as_ref());
        let (records, preview, summary) = events::drain(now, revision, epoch, obs.as_ref());
        if self.nearby {
            nearby::publish(now, epoch, revision, obs.as_ref(), carried);
        }
        let evidence = evidence::observe(now, obs.as_ref(), revision, preview, summary);
        if self.writes {
            loot_spawn::sample(now, obs.as_ref(), revision, epoch, base);
        }
        let trial = if self.bank_probe {
            inspector::bank::update(now, obs.as_ref(), revision, epoch, base)
        } else {
            None
        };
        let event = INSPECTOR
            .lock()
            .update(now, obs.as_ref(), revision, |id, held, change| {
                if !self.writes {
                    return None;
                }
                crate::host::with_economy_permit(revision, || unsafe {
                    native::submit(base, id, held, change)
                })?
            });
        with_host(|h| {
            if let Some(line) = trial {
                h.log(2, &format!("native_bank_test tick={seq} {line}"));
            }
            for record in records {
                h.log(2, &format!("native_inventory_event tick={seq} {record}"));
            }
            if let Some(note) = evidence {
                h.log(2, &format!("native_comparison tick={seq} {note}"));
            }
            if let Some(event) = event {
                let label = obs.as_ref().map_or_else(
                    || "unavailable".into(),
                    |o| format!("slot={} actor={:?}", o.slot, o.actor),
                );
                h.log(2, &format!("native_cash_test tick={seq} {label} {event}"));
            }
            if let Some(o) = obs {
                if let Some(line) = trace.checkpoint(now, seq, o) {
                    h.log(2, &line);
                }
            } else {
                trace.logged = None;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vickimod_sdk::hash::joaat_ci;

    const QUERIES: Queries = Queries {
        ped_inventory: 1,
        valid: 2,
        quantity: 3,
        first_carried: 4,
        model: 5,
        is_object: 6,
        object_inventory: 7,
        filled_slots: 8,
        loot_cash: 9,
        looted: 10,
    };

    #[test]
    fn known_hashes_and_fail_closed_resolution() {
        assert_eq!(joaat_ci("pathset_player_currency_bank_savings"), SAVINGS);
        assert_eq!(joaat_ci("currency_cash"), CASH);
        assert_eq!(joaat_ci("pathset_player_currency"), WALLET);
        assert_eq!(joaat_ci("pathset_player_currency_bank"), BANK);
        assert_eq!(joaat_ci("pathset_player_currency_stash"), STASH);
        let natives = Natives::default();
        for setting in [None, Some("0"), Some(""), Some("true")] {
            assert!(Probe::from_setting(setting, &natives, &[]).is_none());
        }
        assert!(matches!(
            Probe::from_setting(Some("1"), &natives, &[]),
            Some(Probe {
                queries: None,
                writes: false,
                ..
            })
        ));
        assert!(!manager_load(MANAGER_LOADS[0], &[]));
        assert!(!manager_load(
            MANAGER_LOADS[0],
            &[0x48, 0x8B, 0x0D, 0, 0, 0, 0]
        ));
    }

    #[test]
    fn account_subscriber_does_not_trigger_entity_queries() {
        let snap = QUERIES
            .read([1, 2], false, |query, _| match query {
                1 => [0xC0000002, 0, 0, 0],
                2 => [1, 0, 0, 0],
                3 => [111, 0, 0, 0],
                _ => panic!("unexpected entity query"),
            })
            .unwrap();
        assert_eq!(snap.savings, Some(111));
    }
    #[test]
    fn no_quantity_reads_without_a_valid_protagonist_inventory() {
        for id in [0, u32::MAX, 42] {
            let result = QUERIES.read([1, 2], true, |query, args| match query {
                1 => [id.into(), 0, 0, 0],
                2 if args == [42] => [0; 4],
                _ => panic!("unexpected query {query}"),
            });
            assert_eq!(result, Err("player_inventory"));
        }
    }

    #[test]
    fn reads_both_handle_slots_and_keeps_bank_components_separate() {
        let ped = [0xABCD, 123];
        let inventory = 0xC000_0011;
        let sample = QUERIES
            .read(ped, true, |query, args| {
                let value = match query {
                    1 if args == ped => inventory,
                    2 if args == [inventory] || args == [88] => 1,
                    3 if args[..2] == [inventory, u64::from(CASH)] => match args[2] as u32 {
                        WALLET => 0,
                        BANK => 1u64 << 40,
                        BANK_SECONDARY => 33,
                        STASH => u64::MAX,
                        SAVINGS => 123,
                        path => panic!("unexpected path {path}"),
                    },
                    4 if args == ped => return [66, 77, 0, 0],
                    5 if args == [66, 77] => 0xABCD_0000_FFFF_0001,
                    6 if args == [66, 77] => 1,
                    7 if args == [66, 77] => 88,
                    8 if args == ped => 2,
                    _ => panic!("unexpected query {query} {args:?}"),
                };
                [value, 0, 0, 0]
            })
            .unwrap();
        assert_eq!(sample.wallet, Some(0));
        assert_eq!(sample.bank, Some(1 << 40));
        assert_eq!(sample.secondary, Some(33));
        assert_eq!(sample.stash, None);
        assert_eq!(sample.filled_slots, 2);
        assert_eq!(
            sample.carried,
            Carried::Object {
                model: 0xABCD_0000_FFFF_0001,
                inventory: Some(88)
            }
        );
        assert!(
            sample
                .to_string()
                .contains("savings_cap=123 stash_cap=unknown cash=unknown")
        );
    }

    #[test]
    fn never_sums_possible_limits_as_balances() {
        for value in [u64::MAX, i64::MAX as u64] {
            let sample = QUERIES
                .read([1, 2], true, |query, args| match query {
                    1 | 2 => [1, 0, 0, 0],
                    3 if args[2] == BANK_SECONDARY as u64 => [value, 0, 0, 0],
                    3 => [1, 0, 0, 0],
                    4 | 8 => [0; 4],
                    _ => panic!("queried a nonexistent entity"),
                })
                .unwrap();
            assert_eq!(sample.carried, Carried::None);
            assert!(!sample.to_string().contains("bank_total"));
        }
    }

    #[test]
    fn never_assumes_a_carried_entity_is_a_bag_or_has_inventory() {
        for is_object in [false, true] {
            let sample = QUERIES
                .read([1, 2], true, |query, _| match query {
                    1..=4 => [1, 0, 0, 0],
                    5 => [22, 0, 0, 0],
                    6 => [u64::from(is_object), 0, 0, 0],
                    7 if is_object => [u64::MAX, 0, 0, 0],
                    8 => [0; 4],
                    _ => panic!("unexpected query {query}"),
                })
                .unwrap();
            let expected = if is_object {
                Carried::Object {
                    model: 22,
                    inventory: None,
                }
            } else {
                Carried::Other { model: 22 }
            };
            assert_eq!(sample.carried, expected);
        }
    }

    #[test]
    fn rate_limits_reads_and_repeats_but_reports_actor_and_slot_changes() {
        let mut trace = Trace::default();
        let now = Instant::now();
        assert!(trace.due(now));
        assert!(!trace.due(now + Duration::from_millis(499)));
        assert!(trace.due(now + Duration::from_millis(500)));
        let sample = |actor, slot: &str| Observation {
            actor,
            slot: slot.to_string(),
            result: Err("player_inventory"),
        };
        let mut log = |seconds, actor, slot| {
            trace.checkpoint(
                now + Duration::from_secs(seconds),
                seconds,
                sample(actor, slot),
            )
        };
        assert!(
            log(0, OwnerId::Jason, "A")
                .unwrap()
                .contains("slot=A actor=Jason unavailable=player_inventory")
        );
        assert!(log(1, OwnerId::Jason, "A").is_none());
        assert!(log(2, OwnerId::Lucia, "A").is_some());
        assert!(log(3, OwnerId::Lucia, "B").is_some());
        assert!(log(32, OwnerId::Lucia, "B").is_none());
        assert!(log(33, OwnerId::Lucia, "B").is_some());
    }

    #[test]
    #[ignore = "requires local v1.0.2.1 executable"]
    fn verify_local_economy_queries() {
        let exe = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let natives = Natives::scan_pe_file(&exe);
        Queries::resolve(&natives).expect("all handlers must match by hash and offset");
        let (code, _) = crate::natives::pe_sections(&exe, true).unwrap();
        let bytes = |rva: usize, len: usize| {
            code.iter()
                .find_map(|(base, section)| section.get(rva.checked_sub(*base)?..)?.get(..len))
                .unwrap()
        };
        assert_eq!(natives.find(0xB48FBC6D23CF4507), Some(0x3E8B290));
        for site in events::routes::SITES {
            assert_eq!(natives.find(site.hash), Some(site.rva as u32));
            assert_eq!(bytes(site.rva, 16), site.signature);
        }
        for &(at, entry) in events::ENTRIES {
            assert_eq!(bytes(at, entry.len()), entry, "entry {at:X}");
        }
        for &(at, expected) in native::SITES
            .iter()
            .chain(native::bank::CHECKS)
            .chain(events::CHECKS)
            .chain(events::paths::CHECKS)
        {
            assert_eq!(bytes(at, 16), expected.to_le_bytes(), "site {at:X}");
        }
        for at in MANAGER_LOADS {
            assert!(manager_load(at, bytes(at, 7)));
        }
        // These immediates are in the game's own bank, stash and wallet getters.
        for (at, path) in [
            (0xB7C94C, BANK),
            (0xB7C962, BANK_SECONDARY),
            (0xB7C9C6, STASH),
            (0xB7CA16, WALLET),
        ] {
            assert_eq!(bytes(at, 4), CASH.to_le_bytes());
            assert_eq!(bytes(at + 6, 4), path.to_le_bytes());
        }
    }
}
