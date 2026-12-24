//! Validation-only tap on the game's inventory reports. Both callbacks
//! forward once. Only copy numeric fields, never retain title pointers.
//! These are inventory events, not proof that BuckMe posted a payment.
use super::CASH;
mod links;
pub(in crate::economy) mod paths;
pub(in crate::economy) mod routes;
mod tracker;
use crate::memory::{DetourManager, DetourSpec, peek_val};
use parking_lot::Mutex;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicUsize, Ordering::*},
    time::Instant,
};

const REPORT: usize = 0x02ECB1F0;
const INFO: usize = 0x03EA5FD0;
const REPORT_ENTRY: &[u8] = &[
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0xd8,
    0, 0, 0,
];
const INFO_ENTRY: &[u8] = &[0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x89, 0xd7, 0x89, 0xca];
pub(super) const CHECKS: &[(usize, u128)] = &[
    (0x3EA6019, 0x518b00000114908908518b2c75104239),
    (0x2ECB334, 0x49c8894ce8894d3c244c8d48204d8b4d),
    (0x14502F0, 0x08488944044089441089c057f8c54024),
    (0x13F48A5, 0x00000114878b48f9894800000c0c8689),
    (0x2ECAEF0, 0x41fa8948f189485024448d4c24244c8d),
];
pub(super) const ENTRIES: &[(usize, &[u8])] = &[(REPORT, REPORT_ENTRY), (INFO, INFO_ENTRY)];
static ORIGINAL_REPORT: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_INFO: AtomicUsize = AtomicUsize::new(0);
pub(super) fn bank_ready() -> bool {
    ORIGINAL_REPORT.load(Acquire) != 0 && paths::installed()
}
const LIMIT: usize = 64;
static BUFFER: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());
static DROPPED: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn install(
    mgr: &mut DetourManager,
    base: usize,
    len: usize,
) -> Result<(usize, usize), String> {
    if super::inspector::validation().is_none()
        || std::env::var("VICKIMOD_ECONOMY_TRACE").as_deref() != Ok("1")
    {
        return Ok((0, 0));
    }
    if len != 0xB06D000
        || crate::game_thread::native_rva(0xB48FBC6D23CF4507) != Some(0x3E8B290)
        || CHECKS
            .iter()
            .any(|&(at, v)| peek_val::<u128>(base + at) != Some(v))
        || ENTRIES.iter().any(|&(at, bytes)| {
            crate::memory::peek_bytes(base + at, bytes.len()).as_deref() != Some(bytes)
        })
    {
        return Err("unrecognized inventory report layout".into());
    }
    BUFFER.lock().reserve(LIMIT);
    let count = mgr.install_all_atomic(&[
        DetourSpec {
            name: "inventory report",
            target: base + REPORT,
            entry: REPORT_ENTRY,
            rip_relative: &[],
            hook: report as *const () as usize,
            original: &ORIGINAL_REPORT,
        },
        DetourSpec {
            name: "inventory metadata",
            target: base + INFO,
            entry: INFO_ENTRY,
            rip_relative: &[],
            hook: info as *const () as usize,
            original: &ORIGINAL_INFO,
        },
    ])?;
    match routes::install(mgr, base) {
        Ok(n) => paths::install(mgr,base).map(|extra|(count,n+extra)).map_err(|err|format!("installed {count} inventory and {n} script observers, skipped native paths: {err}")),
        Err(e) => Err(format!(
            "inventory installed but route tracing skipped: {e}"
        )),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Line {
    item: u32,
    parent: u32,
    slot: u32,
    quantity: i64,
    delta: i64,
}
#[derive(Clone, Debug)]
pub(in crate::economy) struct Event {
    at: Instant,
    revision: u64,
    epoch: u64,
    id: u32,
    kind: u32,
    code: u32,
    tags: [u32; 3],
    balances: [i64; 3],
    source_kind: u32,
    origin: u32,
    attributes: [u32; 8],
    attribute_count: usize,
    total: u32,
    lines: [Line; 20],
    metadata: Option<bool>,
    inventory: u32,
}
fn read<T: Copy>(ptr: usize, offset: usize) -> Option<T> {
    if ptr == 0 {
        return None;
    }
    peek_val(ptr.checked_add(offset)?)
}
// A unit request can receive the first child report (00140000 -> 00140100).
// Scope that observation to this one-change trial. Keep raw IDs everywhere
// else: sibling reports are distinct, including in the settlement tracker.
#[derive(Default)]
pub(in crate::economy) struct BankReceipt {
    pub submitted: bool,
    pub report: Option<u32>,
}
impl BankReceipt {
    pub fn complete(&self) -> bool {
        self.submitted && self.report.is_some()
    }

    // Drain already restricted both streams to this world and save revision.
    // Require the submit hook to independently echo the full return value.
    pub fn collect(
        &mut self,
        trial: vickimod_sdk::buckme::Trial,
        since: Instant,
        side: [Option<i64>; 2],
        submissions: impl Iterator<Item = (Instant, u32)>,
        events: &[Event],
    ) -> bool {
        for (at, id) in submissions {
            if id == trial.transaction && at >= since {
                if self.submitted {
                    return false;
                }
                self.submitted = true;
            }
        }
        for e in events {
            if e.at < since {
                continue;
            }
            if let Some(valid) = e.bank_match(trial) {
                if !valid
                    || self.report.is_some()
                    || side != [Some(e.balances[0]), Some(e.balances[2])]
                {
                    return false;
                }
                self.report = Some(e.id);
            }
        }
        true
    }
}

impl Event {
    // An inventory credit may be reported as the first child of its
    // submission. Require the observed single-item collection shape.
    pub(super) fn loot_match(
        &self,
        trial: vickimod_sdk::loot_spawn::trial::Trial,
        delta: i64,
        container: u32,
        since: Instant,
        balances: [i64; 3],
    ) -> Option<Result<u32, ()>> {
        let tx = trial.transaction;
        if self.at < since
            || self.metadata.is_some()
            || (self.id != tx && (tx & 0xffff != 0 || self.id >> 16 != tx >> 16))
        {
            return None;
        }
        let l = self.lines[0];
        let ok = (self.id == tx || self.id == tx | 0x100)
            && self.total == 1
            && matches!(self.source_kind, 1 | 5)
            && matches!(
                (trial.actor, self.origin),
                (0, 0xD058819F) | (1, 0x072B3FF4)
            )
            && vickimod_sdk::loot_spawn::trial::PRESETS.contains(&delta)
            && (self.kind, self.code)
                == if delta > 0 {
                    // The generic item credit used by award::run. Ordinary
                    // world collection has a different kind (0x97039A97).
                    (0x34D4637E, 0xC53CD33B)
                } else {
                    (0x46EC9CB9, 0x518E5C1C)
                }
            && self.tags == [0, 0, trial.item]
            && self.balances == balances
            // The trial bound this parent to an equipment owner before dispatch.
            && super::storage::supported_container(container, true)
            && l.parent == container
            && l.slot == super::BAG_CONTENTS
            && l.item == trial.item
            && l.delta == delta
            && trial.before.checked_add(delta) == Some(l.quantity);
        Some(ok.then_some(self.id).ok_or(()))
    }

    fn bank_match(&self, t: vickimod_sdk::buckme::Trial) -> Option<bool> {
        if self.metadata.is_some() || matches!(t.transaction, 0 | u32::MAX) {
            return None;
        }
        let exact = self.id == t.transaction;
        if !exact {
            if t.transaction & 0xffff != 0 || self.id >> 16 != t.transaction >> 16 {
                return None;
            }
            // Never mask the whole index byte or infer success from the
            // balance. Only the observed first child of a one-change order.
            if self.id != (t.transaction | 0x100) {
                return Some(false);
            }
        }
        // Preserve the original direct-ID unit check. For larger presets
        // require the observed native metadata even on an exact ID match.
        if (!exact || !matches!(t.delta, -1 | 1))
            && (self.source_kind != 1
                || self.origin == 0
                || self.tags != [0, 0, CASH]
                || !matches!(
                    (t.delta, self.kind, self.code),
                    (1 | 5 | 25, 0x34D4637E, 0xBC9403C8) | (-1 | -5 | -25, 0x46EC9CB9, 0x518E5C1C)
                ))
        {
            return Some(false);
        }
        let l = self.lines[0];
        Some(
            self.total == 1
                && (self.origin == 0
                    || matches!((t.actor, self.origin), (0, 0xD058819F) | (1, 0x072B3FF4)))
                && self.balances[1] == t.expected
                && l.item == CASH
                && l.delta == t.delta
                && l.quantity >= 0
                && l.slot == t.slot
                && matches!(
                    (l.parent, l.slot),
                    (0x26457C8E, 0x006854CF) | (0x00FC0216, 0x9E5F7B71)
                ),
        )
    }
    fn new(id: u32) -> Self {
        Self {
            at: Instant::now(),
            revision: crate::host::economy_revision(),
            epoch: super::accounts::epoch(),
            id,
            kind: 0,
            code: 0,
            tags: [0; 3],
            balances: [0; 3],
            source_kind: 0,
            origin: 0,
            attributes: [0; 8],
            attribute_count: 0,
            total: 0,
            lines: [Line::default(); 20],
            metadata: None,
            inventory: 0,
        }
    }
    // 0x13F4540 initializes the record. 0x144FCD0 appends up to twenty
    // 0x90-byte rows. 0x14502D0 stores the item, slot and signed difference.
    fn from_report(record: usize) -> Option<Self> {
        let mut e = Self::new(read(record, 0xc28)?);
        e.total = read(record, 0xc08)?;
        if e.total > 20 {
            return None;
        }
        // The caller records wallet, combined bank and stash just before
        // constructing the rows. The combined field is not a chequing quote.
        e.balances = read(record, 0xa8)?;
        e.source_kind = read(record, 0x58)?;
        // 0x13F48A5 stores the origin code, then appends bounded u32
        // attributes at +0x60. Neither is a verified business identity.
        e.origin = read(record, 0xc0c).unwrap_or_default();
        if let Some(n @ 1..=8) = read::<u32>(record, 0x80)
            && let Some(values) = read(record, 0x60)
        {
            e.attribute_count = n as usize;
            e.attributes = values;
        }
        e.kind = read(record, 0x44)?;
        e.code = read(record, 0x40)?;
        e.tags = [
            read(record, 0xc10)?,
            read(record, 0xc14)?,
            read(record, 0xc0)?,
        ];
        for (n, line) in e.lines.iter_mut().take(e.total as usize).enumerate() {
            let p = record.checked_add(0xc8 + n * 0x90)?;
            *line = Line {
                parent: read(p, 4)?,
                item: read(p, 8)?,
                slot: read(p, 12)?,
                quantity: read(p, 16)?,
                delta: read(p, 24)?,
            };
        }
        Some(e)
    }
    fn render(&self) -> String {
        if let Some(ok) = self.metadata {
            return format!(
                "info tx={} inventory={:08X} accepted={} tags={:08X?}",
                self.id, self.inventory, ok, self.tags
            );
        }
        let mut text = format!(
            "report tx={} source_kind={:08X} kind={:08X} code={:08X} tags={:08X?} reason={:08X} wallet={} combined={} stash={} rows={}",
            self.id,
            self.source_kind,
            self.kind,
            self.code,
            &self.tags[..2],
            self.tags[2],
            self.balances[0],
            self.balances[1],
            self.balances[2],
            self.total
        );
        text.push_str(&format!(
            " origin={:08X} attributes={:08X?}",
            self.origin,
            &self.attributes[..self.attribute_count]
        ));
        for line in self.lines.iter().take(self.total as usize) {
            use std::fmt::Write;
            let _ = write!(
                text,
                " [item={:08X} parent={:08X} slot={:08X} qty={} delta={:+}]",
                line.item, line.parent, line.slot, line.quantity, line.delta
            );
        }

        text
    }
}
fn push(e: Option<Event>) {
    if let Some(e) = e
        && let Some(mut buffer) = BUFFER.try_lock()
        && buffer.len() < LIMIT
    {
        buffer.push_back(e);
    } else {
        DROPPED.fetch_add(1, Relaxed);
    }
}

unsafe extern "system" fn report(listener: usize, tx: usize, record: usize, id: usize) -> usize {
    // SAFETY: pinned Win64 member function. Caller owns the stack record
    // until this returns. All inspection occurs after the original.
    let original = unsafe {
        std::mem::transmute::<usize, unsafe extern "system" fn(usize, usize, usize, usize) -> usize>(
            ORIGINAL_REPORT.load(Acquire),
        )
    };
    let result = unsafe { original(listener, tx, record, id) };
    push(Event::from_report(record));
    result
}
unsafe extern "system" fn info(inv: u32, tx: u32, data: usize) -> u8 {
    // 0x3EA5FD0 returns AL. A true result means only that the title
    // accepted the metadata structure. Never read a rejected structure.
    let original = unsafe {
        std::mem::transmute::<usize, unsafe extern "system" fn(u32, u32, usize) -> u8>(
            ORIGINAL_INFO.load(Acquire),
        )
    };
    let result = unsafe { original(inv, tx, data) };
    let mut e = Event::new(tx);
    e.inventory = inv;
    e.metadata = Some(result != 0);
    if result != 0
        && let Some(p) = read::<usize>(data, 0)
    {
        e.tags = [
            read(p, 8).unwrap_or(0),
            read(p, 16).unwrap_or(0),
            read(p, 20).unwrap_or(0),
        ];
    }
    push(Some(e));
    result
}

pub(super) fn drain(
    now: Instant,
    revision: u64,
    epoch: u64,
    obs: Option<&super::Observation>,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut logs = Vec::new();
    let mut preview = Vec::new();
    let dropped = DROPPED.swap(0, Relaxed);
    if dropped > 0 {
        logs.push(format!("dropped={dropped}"));
    }
    let batch = BUFFER.lock().drain(..).collect::<Vec<_>>();
    let mut current = Vec::new();
    for event in batch {
        let age = now.saturating_duration_since(event.at).as_millis();
        logs.push(format!(
            "rev={} age_ms={age} {}",
            event.revision,
            event.render()
        ));
        if event.revision != revision || event.epoch != epoch || age > 2000 {
            continue;
        }
        if let Some(ok) = event.metadata {
            preview.push(format!("Tx {} info accepted {ok}", event.id));
        } else if event.total == 0 {
            preview.push(format!("Tx {} code {:08X}", event.id, event.code));
        } else {
            for line in event.lines.iter().take(event.total as usize) {
                let name = if line.item == CASH {
                    "Cash".into()
                } else {
                    super::catalog::label(line.item)
                };
                preview.push(format!("Tx {}  {name}  {:+}", event.id, line.delta));
            }
        }
        current.push(event);
    }
    let summary = tracker::observe(now, revision, epoch, obs, &current, dropped > 0, &mut logs);
    let mut calls = Vec::new();
    routes::drain(now, &mut logs, &mut calls);
    let paths_lost = paths::drain(now, &mut logs, &mut calls);
    let submissions = calls
        .iter()
        .filter(|l| {
            l.via == "inventory_submission"
                && (l.rev, l.epoch) == (revision, epoch)
                && now.saturating_duration_since(l.at) < std::time::Duration::from_secs(2)
        })
        .map(|l| (l.at, l.tx));
    super::loot_spawn::reports(&current, submissions.clone(), dropped > 0 || paths_lost);
    super::inspector::bank::reports(
        revision,
        epoch,
        &current,
        submissions,
        dropped > 0 || paths_lost,
    );
    links::match_reports(
        now,
        (revision, epoch),
        &current,
        &calls,
        dropped > 0,
        &mut logs,
    );
    (logs, preview, summary)
}

#[cfg(test)]
pub(super) fn loot_report(at: Instant) -> Event {
    // Observed single-unit collection on the copied profile.
    bag_report(
        at,
        vickimod_sdk::loot::FILLABLE_BAG,
        vickimod_sdk::loot::WEED,
        1,
    )
}
#[cfg(test)]
pub(super) fn removal_report(at: Instant, container: u32, item: u32, count: i64) -> Event {
    let mut e = bag_report(at, container, item, count);
    e.kind = 0x46EC9CB9;
    e.code = 0x518E5C1C;
    e.lines[0].delta = -1;
    e
}
#[cfg(test)]
pub(super) fn bag_report(at: Instant, container: u32, item: u32, count: i64) -> Event {
    let mut e = unit_report(at);
    e.kind = 0x34D4637E;
    e.code = 0xC53CD33B;
    e.tags = [0, 0, item];
    e.lines[0] = Line {
        item,
        parent: container,
        slot: super::BAG_CONTENTS,
        quantity: count,
        delta: 1,
    };
    e
}

// Observed BuckMe +1 on the copied profile. No user data or live state needed.
#[cfg(test)]
pub(in crate::economy) fn unit_report(at: Instant) -> Event {
    let mut e = Event::new(0x0014_0100);
    e.at = at;
    e.source_kind = 1;
    e.origin = 0xD058819F;
    e.kind = 0x34D4637E;
    e.code = 0xBC9403C8;
    e.tags = [0, 0, CASH];
    e.total = 1;
    e.balances = [11496, 468900, 0];
    e.lines[0] = Line {
        item: CASH,
        parent: 0x26457C8E,
        slot: 0x006854CF,
        quantity: 14641,
        delta: 1,
    };
    e
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equipped_weed_credit_matches_generic_item_report_only() {
        use vickimod_sdk::loot::WEED;
        let at = Instant::now();
        let trial = vickimod_sdk::loot_spawn::trial::Trial {
            actor: 1,
            transaction: 0x0015_0000,
            item: WEED,
            before: 9,
            ..Default::default()
        };
        let mut report = bag_report(at, 0x970D49AE, WEED, 10);
        report.id = 0x0015_0100;
        report.origin = 0x072B3FF4;
        report.kind = 0x34D4637E;
        report.code = 0xC53CD33B;
        report.lines[0].slot = 0xE2F17C38;
        let check = |e: &Event| e.loot_match(trial, 1, 0x970D49AE, at, report.balances);
        assert_eq!(check(&report), Some(Ok(report.id)));
        let mut other = report.clone();
        other.kind = 0x97039A97;
        assert_eq!(check(&other), Some(Err(())));
        other = report.clone();
        other.code = 0xBC9403C8;
        assert_eq!(check(&other), Some(Err(())));
    }

    #[test]
    fn loot_match_requires_exact_delta_kind_quantity_and_owner() {
        use vickimod_sdk::loot::{FILLABLE_BAG, WEED};
        use vickimod_sdk::loot_spawn::trial::{PRESETS, Trial};
        let now = Instant::now();
        let t = Trial {
            item: WEED,
            transaction: 0x140000,
            before: 20,
            ..Default::default()
        };
        for delta in PRESETS {
            let mut e = bag_report(now, FILLABLE_BAG, WEED, t.before + delta);
            e.lines[0].delta = delta;
            if delta < 0 {
                e.kind = 0x46EC9CB9;
                e.code = 0x518E5C1C;
            }
            let check = |e: &Event| e.loot_match(t, delta, FILLABLE_BAG, now, [11496, 468900, 0]);
            assert_eq!(check(&e), Some(Ok(e.id)));
            for n in 0..6 {
                let mut other = e.clone();
                match n {
                    0 => other.lines[0].quantity += 1,
                    1 => other.lines[0].delta *= -1,
                    2 => other.kind = 0,
                    3 => other.code = 0,
                    4 => other.lines[0].parent = 0,
                    _ => other.total += 1,
                }
                assert_eq!(check(&other), Some(Err(())));
            }
        }
    }
    #[test]
    fn first_child_rejects_siblings_wrong_context_and_duplicates() {
        let t = vickimod_sdk::buckme::Trial {
            transaction: 0x0014_0000,
            actor: 0,
            delta: 1,
            expected: 468900,
            slot: 0x006854CF,
            ..Default::default()
        };
        let at = Instant::now();
        let e = unit_report(at);
        let side = [Some(11496), Some(0)];
        let submit = || std::iter::once((at, t.transaction));
        for n in 0..9 {
            let mut wrong = e.clone();
            match n {
                0 => wrong.id += 0x100,
                1 => wrong.id += 1,
                2 => wrong.origin = 0,
                3 => wrong.code = 0,
                4 => wrong.tags[2] = 0,
                5 => wrong.source_kind = 7,
                6 => wrong.balances[0] += 1,
                7 => wrong.balances[2] += 1,
                _ => wrong.lines[0].delta = -1,
            }
            assert!(!BankReceipt::default().collect(t, at, side, submit(), &[wrong]));
        }
        let mut receipt = BankReceipt::default();
        let event = std::slice::from_ref(&e);
        assert!(receipt.collect(t, at, side, std::iter::once((at, t.transaction + 1)), event));
        assert!(!receipt.complete());
        assert!(receipt.collect(t, at, side, submit(), &[]));
        assert!(receipt.complete());
        assert!(!receipt.collect(t, at, side, submit(), &[]));
        assert!(!receipt.collect(t, at, side, std::iter::empty(), event));
        let mut stale = BankReceipt::default();
        assert!(stale.collect(
            t,
            at + std::time::Duration::from_millis(1),
            side,
            submit(),
            event
        ));
        assert!(!stale.complete());
        let mut wrong = e.clone();
        wrong.id += 0x10000;
        assert_eq!(wrong.bank_match(t), None);
        let mut debit = e;
        debit.kind = 0x46EC9CB9;
        debit.code = 0x518E5C1C;
        debit.lines[0].delta = -1;
        assert_eq!(
            debit.bank_match(vickimod_sdk::buckme::Trial { delta: -1, ..t }),
            Some(true)
        );
    }

    #[test]
    fn preset_report_requires_native_metadata_and_full_signed_amount() {
        for delta in [-25, -5, 5, 25] {
            let mut e = unit_report(Instant::now());
            if delta < 0 {
                e.kind = 0x46EC9CB9;
                e.code = 0x518E5C1C;
            }
            e.lines[0].delta = delta;
            for transaction in [e.id, e.id - 0x100] {
                let t = vickimod_sdk::buckme::Trial {
                    transaction,
                    delta,
                    expected: e.balances[1],
                    slot: e.lines[0].slot,
                    ..Default::default()
                };
                assert_eq!(e.bank_match(t), Some(true));
                let mut wrong = e.clone();
                wrong.code = 0;
                assert_eq!(wrong.bank_match(t), Some(false));
                wrong = e.clone();
                wrong.lines[0].delta = delta.signum();
                assert_eq!(wrong.bank_match(t), Some(false));
            }
        }
    }

    #[test]
    fn trial_needs_matching_id_origin_slot_and_signed_amount() {
        let t = vickimod_sdk::buckme::Trial {
            transaction: 77,
            actor: 1,
            expected: 129,
            delta: -1,
            slot: 0x006854CF,
            ..Default::default()
        };
        let mut e = Event::new(77);
        e.balances[1] = 129;
        e.total = 1;
        e.lines[0] = Line {
            item: CASH,
            parent: 0x26457C8E,
            slot: t.slot,
            quantity: 129,
            delta: -1,
        };
        assert_eq!(e.bank_match(t), Some(true));
        e.origin = 0x072B3FF4;
        assert_eq!(e.bank_match(t), Some(true));
        {
            let mut wrong = e.clone();
            wrong.id = 78;
            assert_eq!(wrong.bank_match(t), None);
        }
        for i in 0..6 {
            let mut wrong = e.clone();
            match i {
                0 => wrong.origin = 0xD058819F,
                1 => wrong.lines[0].delta = 1,
                2 => wrong.lines[0].slot = 0x9E5F7B71,
                3 => wrong.balances[1] = 130,
                4 => wrong.total = 2,
                _ => wrong.lines[0].item = 0,
            }
            assert_eq!(wrong.bank_match(t), Some(false));
        }
    }
    #[test]
    fn forwards_once_preserves_rejection_and_bounds_backlog() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "system" fn fake_report(
            listener: usize,
            tx: usize,
            r: usize,
            id: usize,
        ) -> usize {
            CALLS.fetch_add(1, Relaxed);
            // The caller provides a writable stack record.
            unsafe {
                *((r + 0xc28) as *mut u8) = 51;
            }
            listener + tx + id
        }
        unsafe extern "system" fn fake_info(inv: u32, tx: u32, data: usize) -> u8 {
            CALLS.fetch_add(1, Relaxed);
            u8::from(inv == 17 && tx == 51 && data != 0)
        }
        ORIGINAL_REPORT.store(fake_report as *const () as usize, Release);
        ORIGINAL_INFO.store(fake_info as *const () as usize, Release);
        let mut bytes = [0u8; 0xc30];
        let fields = [0u32, 0, 31, 0, 41, 52];
        let ptr = fields.as_ptr() as usize;
        unsafe {
            assert_eq!(report(2, 4, bytes.as_mut_ptr() as usize, 8), 14);
            assert_eq!(info(17, 51, &ptr as *const usize as usize), 1);
            assert_eq!(info(17, 52, 0), 0);
        }
        ORIGINAL_REPORT.store(0, Release);
        ORIGINAL_INFO.store(0, Release);
        std::hint::black_box((&fields, &ptr));
        assert_eq!(CALLS.load(Relaxed), 3);
        let (logs, _, _) = drain(Instant::now(), 0, 0, None);
        assert!(logs[0].contains("report tx=51"));
        assert!(logs[1].contains("accepted=true tags=[0000001F, 00000029, 00000034]"));
        assert!(logs[2].contains("accepted=false"));
        for id in 0..=LIMIT {
            push(Some(Event::new(id as u32)));
        }
        let (logs, preview, _) = drain(Instant::now(), u64::MAX, 0, None);
        assert_eq!(logs.len(), LIMIT + 1);
        assert_eq!(logs[0], "dropped=1");
        assert!(preview.is_empty());
        paths::verify_paths();
    }
    #[test]
    fn bounded_record_decodes_item_and_signed_difference() {
        let mut r = [0u8; 0xc30];
        r[0xc28..0xc2c].copy_from_slice(&123u32.to_le_bytes());
        r[0xc08] = 1;
        r[0x80] = 1;
        r[0x60] = 25;
        r[0xc0c] = 35;
        r[0xb0..0xb8].copy_from_slice(&489740i64.to_le_bytes());
        r[0xd0..0xd4].copy_from_slice(&CASH.to_le_bytes());
        r[0xd8..0xe0].copy_from_slice(&100i64.to_le_bytes());
        r[0xe0..0xe8].copy_from_slice(&(-116i64).to_le_bytes());
        let e = Event::from_report(std::hint::black_box(&r).as_ptr() as usize).unwrap();
        assert_eq!(
            (e.id, e.lines[0].item, e.lines[0].quantity, e.lines[0].delta),
            (123, CASH, 100, -116)
        );
        assert_eq!(e.balances, [0, 489740, 0]);
        assert!(e.render().contains("origin=00000023 attributes=[00000019]"));
        r[0x80] = 9;
        assert_eq!(
            Event::from_report(std::hint::black_box(&r).as_ptr() as usize)
                .unwrap()
                .attribute_count,
            0
        );
        r[0xc08] = 20;
        assert!(
            Event::from_report(std::hint::black_box(&r).as_ptr() as usize)
                .unwrap()
                .render()
                .matches("[item=")
                .count()
                == 20
        );
        r[0xc08] = 21;
        assert!(Event::from_report(std::hint::black_box(&r).as_ptr() as usize).is_none());
        assert!(Event::from_report(0).is_none());
    }
}
