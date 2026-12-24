//! One handoff per verified validation bag. Once released, pending ownership
//! belongs to the game. Never remove the pickup or grant fallback contents.
use super::*;
use crate::economy::{self, storage};
use physical::{AMBIGUOUS, DECLINED, EQUIPPED, OFFERED, RELEASED, TASK_SENT};
use std::sync::atomic::{AtomicBool, Ordering};
use vickimod_sdk::{loot::FILLABLE_BAG, loot_spawn::trial::ITEMS};

const OBJECT_HANDLE: usize = 0x4c13b20;
const INVENTORY: usize = 0x3e8a270;
const ACTOR_INVENTORY: usize = 0x3e8a2d0;
const MODEL: usize = 0x3c0a460;
const SLOTS: usize = 0x3c0bbc0;
const FIRST: usize = 0x4bcad20;
const CARRIER: usize = 0x4bca7e0;
const ATTACHED: usize = 0x3c0db60;
const CAN_PICK: usize = 0x4bc7270;
const CARRIABLE: usize = 0x44be8f0;
const OPTIMAL: usize = 0x3c09480;
const TASK: usize = 0x44c45b0;
const BLOCKED: usize = 0x44be870;
const CARRY_STATE: usize = 0x3c08ec0;
const HANDLERS: &[(u64, usize)] = &[
    (0x9CF4DA51AF6643AA, OBJECT_HANDLE),
    (0x406BB357E4B54984, INVENTORY),
    (0x5C09919CEC2DCB5D, ACTOR_INVENTORY),
    (0x6DEF2C9A2589560C, MODEL),
    (0x0A39FD3BB0CC7794, SLOTS),
    (0xB0D3D66927F932D5, FIRST),
    (0x3720BA1186BBC2A9, CARRIER),
    (0x12D3576537BEEAC2, ATTACHED),
    (0xFA97E4101A5D2F1E, CAN_PICK),
    (0xBC363069F33018D4, CARRIABLE),
    (0x1B73B694CB0FF758, OPTIMAL),
    (0x0CA3380A0F4B08A6, TASK),
    (0x3822B391DCEA772F, BLOCKED),
    (0x3C9102249E6EBDF6, CARRY_STATE),
];
const SITES: &[(usize, u128)] = &[
    (0x3c0bbc0, 0x483b78ce89480010798338ec83485756),
    (0x4bcad20, 0x486178ce89480010798338ec83485756),
    (0x4bca7e0, 0x4778ce89480010798340ec8348535756),
    (0x3c0db60, 0x483c78ce89480010798338ec83485756),
    (0x4bc7270, 0x484a78ce89480010798348ec83485756),
    (0x44be8f0, 0x483c78ce89480010798338ec83485756),
    (0x3c09480, 0x483e78ce89480010798338ec83485756),
    (0x44c45b0, 0x485178ce89480010798358ec83485756),
    (0x44be870, 0x485278ce89480010798348ec83485756),
    (0x3c08ec0, 0x483b78ce89480010798338ec83485756),
    (0x44c45db, 0x78c1c428488b4430508b44184010f8c5),
    (0x44c45f1, 0x0272aee820245489440129f8c510508b),
    (0x44eb974, 0x4cf089496024748d4c0669400d0d8b48),
    (0x44ebb75, 0x202444c74801402444c6e98941da8948),
    (0x44ebb9d, 0x48ef89440000012024ac8bfd18946ee8),
    (0x44ebd10, 0xc1c4457503f883667404f8833046b60f),
    (0x44ebe87, 0x720ae5ba0ffd6e774ee8fa894cd98948),
    (0x1b6fbe0, 0x74c13845c1920f41d0a30f4828418b48),
    (0x4c19250, 0xd38920244c8d480110f8c530ec834853),
    (0x4c13b20, 0x4778ce89480010798340ec8348535756),
    (0x3e8a270, 0x483b78ce89480010798338ec83485756),
    (0x3e8a2d0, 0x483b78ce89480010798338ec83485756),
    (0x3c0a460, 0x483978ce89480010798338ec83485756),
    (0x2eb75f0, 0x950fce8948a1212100fa8120ec834856),
    (0xb44d50, 0x894800007800b18d4820ec8348535756),
];
static READY_HANDLERS: AtomicBool = AtomicBool::new(false);
pub(super) fn configure(natives: &Natives, image: &[u8]) {
    READY_HANDLERS.store(
        HANDLERS
            .iter()
            .all(|&(h, r)| natives.find(h) == Some(r as u32))
            && SITES
                .iter()
                .all(|&(r, v)| image.get(r..r + 16) == Some(&v.to_le_bytes()[..])),
        Ordering::Release,
    );
}
fn supported(base: usize) -> bool {
    READY_HANDLERS.load(Ordering::Acquire)
        && SITES
            .iter()
            .all(|&(r, v)| peek_val::<u128>(base + r) == Some(v))
}
fn enabled() -> bool {
    std::env::var("VICKIMOD_PHYSICAL_BAG_HANDOFF").as_deref() == Ok("1")
        && !physical_api::vickimod_core_physical_loot_v1().is_null()
        && economy::managed_playground()
}

type Handle = [u64; 2];
#[derive(Default)]
pub(super) struct Handoff {
    serial: u64,
    status: u32,
    since: Option<Instant>,
    actor: Handle,
    actor_id: u32,
    object: Handle,
    object_id: u32,
    proof: Option<(u32, u32, storage::BagKeys)>,
    equipment_epoch: u64,
    diagnostics: usize,
}
impl Handoff {
    fn offer(&mut self, serial: u64, snap: physical::Snapshot, now: Instant) -> bool {
        if serial == 0
            || serial == self.serial
            || self.released()
            || serial != snap.serial
            || !snap.present
            || !snap.bound
            || snap.binding != binding::VERIFIED
            || snap.manifest.model_item != FILLABLE_BAG
            || !snap.manifest.valid()
        {
            return false;
        }
        *self = Self {
            serial,
            status: OFFERED,
            since: Some(now),
            ..Default::default()
        };
        true
    }
    pub(super) fn released(&self) -> bool {
        matches!(self.status, RELEASED | TASK_SENT)
    }
    pub(super) fn expired(&self, now: Instant) -> bool {
        self.since
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(20))
    }
    pub(super) fn close(&mut self, uncertain: bool) {
        if self.released() || (uncertain && self.status == OFFERED) {
            self.status = AMBIGUOUS;
        }
        if self.status == OFFERED {
            self.status = DECLINED;
        }
        // Retain the terminal result and its equipment identity for the
        // validation drop check. Never retain a native object or player handle.
        *self = Self {
            serial: self.serial,
            status: self.status,
            actor_id: self.actor_id,
            equipment_epoch: self.equipment_epoch,
            proof: if self.status == EQUIPPED {
                self.proof.take()
            } else {
                None
            },
            ..Default::default()
        };
    }
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_physical_handoff_v1(serial: u64, request: bool) -> u32 {
    if serial == 0 {
        return 0;
    }
    if !request {
        let s = STATE.lock();
        return if serial == s.handoff.serial {
            s.handoff.status
        } else {
            0
        };
    }
    if !enabled() || !host::economy_current() || !READY_HANDLERS.load(Ordering::Acquire) {
        return 0;
    }
    let mut s = STATE.lock();
    let now = Instant::now();
    let snap = s.physical_read(now, accounts::epoch(), host::economy_revision());
    if s.handoff.offer(serial, snap, now) {
        OFFERED
    } else {
        0
    }
}

/// Read-only check of the original validation bag against fresh player data.
/// Never infer identity from the model, container type or quantities alone.
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_physical_equipped_v1(serial: u64, actor: u32) -> u32 {
    if serial == 0 || actor > 1 || !enabled() {
        return 0;
    }
    let (inventory, proof, manifest, epoch) = {
        let s = STATE.lock();
        let h = &s.handoff;
        if h.status != EQUIPPED
            || h.serial != serial
            || s.physical.serial != serial
            || s.stage != READY
        {
            return 0;
        }
        let Some(proof) = h.proof.clone() else {
            return 0;
        };
        (h.actor_id, proof, s.physical.manifest, h.equipment_epoch)
    };
    super::super::trial::equipped_demo(actor, inventory, &proof, manifest, epoch).unwrap_or(0)
}

pub(super) fn near(p: Vec3, q: Vec3) -> bool {
    valid(p) && valid(q) && (1.0..=9.).contains(&p.dist_sq_2d(q)) && (p.z - q.z).abs() <= 2.
}
fn pair(v: [u64; 4]) -> Handle {
    [v[0], v[1]]
}
pub(super) fn detached(ctx: &Context, s: &State, l: Live, object: bool) -> bool {
    if !object || !supported(ctx.base) {
        return false;
    }
    let Some(r) = s.recipe else {
        return false;
    };
    let ev = binding::observe(ctx, l.handle, r.model);
    if ev.status != binding::VERIFIED || Some(ev.inventory) != s.cleanup_inventory {
        return false;
    }
    // SAFETY: the same owned, typed pickup and associated model/inventory
    // were verified by binding::observe in this script callback.
    unsafe {
        let obj = pair(call_native(ctx.base + OBJECT_HANDLE, &l.handle));
        obj[0] != 0
            && call_native(ctx.base + INVENTORY, &obj)[0] as u32 == ev.inventory
            && pair(call_native(ctx.base + CARRIER, &obj)) == [0; 2]
            && call_native(ctx.base + ATTACHED, &obj)[0] == 0
            && call_native(ctx.base + CARRY_STATE, &obj)[0] == 0
    }
}

// Match native::inventory lookup and storage selector. No game pointer
// outlives the current owner callback.
fn index(base: usize, id: u32) -> Option<storage::Index> {
    let manager = peek_val::<usize>(base + economy::MANAGER).filter(|&m| m != 0)?;
    if peek_val::<u32>(manager.checked_add(economy::INVENTORY_TABLE_SIZE)?)? == 0 {
        return None;
    }
    type Query = unsafe extern "system" fn(usize, u32) -> usize;
    // SAFETY: signatures and actor/object inventory ids checked by caller.
    unsafe {
        let resolve: Query = std::mem::transmute(base + 0xb44d50);
        let select: Query = std::mem::transmute(base + 0x2eb75f0);
        let inv = resolve(manager, id);
        if inv == 0
            || peek_val::<u32>(inv.checked_add(8)?)? != id
            || peek_val::<usize>(inv.checked_add(16)?)? == 0
        {
            return None;
        }
        Some(storage::Index::read(
            inv,
            id >> 24 == 0xc0,
            |storage, kind| select(storage, kind),
        ))
    }
}

fn proof(
    actor: &storage::Index,
    object: &storage::Index,
    m: physical::Manifest,
) -> Option<(u32, u32, storage::BagKeys)> {
    // Unrelated player records can be partial. BagKeys separately rechecks
    // every equipment parent, slot, child GUID and quantity. Detached A3
    // must have returned to the single empty root, with no duplicate loot.
    let [(slot, bag, rows)] = actor.bags.as_slice() else {
        return None;
    };
    let [root] = object.stacks.as_slice() else {
        return None;
    };
    if object.partial
        || object.visited != 1
        || !root.root
        || root.item != 0xf3a2b841
        || root.count != 1
        || root.slot != 0xa1212100
        // The model token selects the ground object. The game can use
        // a different item for its equipped container (e.g. BAG). The
        // caller checks the carried object, model and inventory directly.
        || m.model_item != FILLABLE_BAG
        || !m.valid()
        || !economy::carry_slot(*slot)
        || !storage::supported_container(*bag, !rows.is_empty())
        || actor.keys.len() != 1
    {
        return None;
    }
    let keys = actor.keys.get(slot)?;
    if keys.owner.contains(&0) || keys.stacks.len() != rows.len() {
        return None;
    }
    let mut counts = [0; 6];
    for row in rows {
        let i = ITEMS.iter().position(|&(id, _)| id == row.item)?;
        if row.slot != economy::BAG_CONTENTS
            || counts[i] != 0
            || row.count <= 0
            || keys.stacks.get(&row.item)?.contains(&0)
        {
            return None;
        }
        counts[i] = u32::try_from(row.count).ok()?;
    }
    (counts == m.counts).then(|| (*slot, *bag, keys.clone()))
}

pub(super) fn release(ctx: &Context, s: &mut State, l: Live, q: Request, now: Instant) -> bool {
    if s.handoff.status != OFFERED {
        return false;
    }
    s.handoff.status = DECLINED;
    let Some(object_id) = s.initialized_inventory else {
        return false;
    };
    if !enabled()
        || !supported(ctx.base)
        || s.handoff.serial != s.physical.serial
        || !player(ctx).is_some_and(|p| near(p, q.point))
        || !s
            .handoff
            .since
            .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(2))
    {
        s.logs
            .push_back("physical_bag handoff declined, stale or outside 1–3m".into());
        return false;
    }
    // SAFETY: registered and fingerprinted title handlers, current owner,
    // freshly rechecked detached A3 with the exact manifest.
    unsafe {
        let actor = pair(call_native(ctx.base + PED, &[]));
        let obj = pair(call_native(ctx.base + OBJECT_HANDLE, &l.handle));
        if actor[0] == 0 || obj[0] == 0 {
            return false;
        }
        let [p, t] = actor;
        let [a, b] = obj;
        let actor_id = call_native(ctx.base + ACTOR_INVENTORY, &actor)[0] as u32;
        let slots = call_native(ctx.base + SLOTS, &actor)[0];
        let empty = pair(call_native(ctx.base + FIRST, &actor)) == [0; 2];
        let carriable = call_native(ctx.base + CARRIABLE, &obj)[0] == 1;
        let can = call_native(ctx.base + CAN_PICK, &[p, t, a, b])[0] == 1;
        let blocked = call_native(ctx.base + BLOCKED, &[a, b, p, t, 0])[0] != 0;
        let config = call_native(ctx.base + OPTIMAL, &[a, b, 0])[0] as u32;
        s.logs.push_back(format!("physical_bag handoff slots={slots} empty={empty} carriable={carriable} can_pick={can} blocked={blocked} config={config:08X}"));
        // The runtime bit at +ED is set by carry assignment (2F86494).
        // Before assignment only the title-selected config can substitute.
        let task = !matches!(config, 0 | u32::MAX);
        if !(carriable || task)
            || !can
            || blocked
            || slots != 0
            || !empty
            || actor_id >> 24 != 0xc0
            || !index(ctx.base, actor_id)
                .is_some_and(|i| i.visited > 0 && i.bags.is_empty() && i.keys.is_empty())
            || !detached(ctx, s, l, true)
            || pair(call_native(ctx.base + OBJECT_HANDLE, &l.handle)) != obj
            || pair(call_native(ctx.base + PED, &[])) != actor
            || call_native(ctx.base + ACTOR_INVENTORY, &actor)[0] as u32 != actor_id
            || q.revision != host::economy_revision()
            || q.epoch != accounts::epoch()
        {
            return false;
        }
        // Reserve ownership BEFORE the irreversible transition. BLOCK(...,
        // false) clears the collection bit through 4C19250 -> 1B6FBE0.
        s.handoff = Handoff {
            serial: s.physical.serial,
            status: if task { TASK_SENT } else { RELEASED },
            actor,
            actor_id,
            object: obj,
            object_id,
            since: Some(now),
            ..Default::default()
        };
        s.observed = None;
        s.physical.bound = false;
        s.next = Some(now + Duration::from_millis(150));
        call_native(ctx.base + BLOCK, &[l.handle[0], l.handle[1], 0]);
        // TASK_CARRIABLE (44C45DB..44C45FD): object, title-selected
        // configuration, carrier, zero mode/flags. Never task a replacement.
        if task
            && detached(ctx, s, l, true)
            && pair(call_native(ctx.base + OBJECT_HANDLE, &l.handle)) == obj
            && pair(call_native(ctx.base + PED, &[])) == actor
            && call_native(ctx.base + CAN_PICK, &[p, t, a, b])[0] == 1
        {
            call_native(ctx.base + TASK, &[a, b, config.into(), p, t, 0, 0]);
        } else {
            s.handoff.status = RELEASED;
        }
        s.logs.push_back(format!(
            "physical_bag handoff released status={}",
            s.handoff.status
        ));
        true
    }
}

pub(super) fn poll(ctx: &Context, s: &mut State, now: Instant) {
    s.next = Some(now + Duration::from_millis(200));
    let h = &mut s.handoff;
    if !supported(ctx.base) || h.serial != s.physical.serial {
        s.change(UNCERTAIN, "handoff lost context");
        return;
    }
    // SAFETY: fresh player and first carried object only. Never dereference
    // a stored pickup handle or issue a second command after release.
    unsafe {
        let actor = pair(call_native(ctx.base + PED, &[]));
        if actor != h.actor
            || call_native(ctx.base + ACTOR_INVENTORY, &actor)[0] as u32 != h.actor_id
        {
            s.change(UNCERTAIN, "handoff player changed");
            return;
        }
        let obj = pair(call_native(ctx.base + FIRST, &actor));
        let inventory = if obj == h.object {
            call_native(ctx.base + INVENTORY, &obj)[0] as u32
        } else {
            0
        };
        let carrier = obj == h.object && pair(call_native(ctx.base + CARRIER, &obj)) == actor;
        let slots = call_native(ctx.base + SLOTS, &actor)[0];
        let age = now
            .saturating_duration_since(h.since.unwrap_or(now))
            .as_secs();
        if [0, 1, 3, 10, 18]
            .get(h.diagnostics)
            .is_some_and(|&t| age >= t)
        {
            let a = index(ctx.base, h.actor_id);
            let o = index(ctx.base, h.object_id);
            s.logs.push_back(format!("physical_bag handoff age={age} slots={slots} same_object={} same_inventory={} carrier={carrier} expected={:?} equipped={:?} A3={:?}",obj==h.object,inventory==h.object_id,s.physical.manifest.counts,a.as_ref().map(|i|&i.bags),o.as_ref().map(|i|&i.stacks)));
            h.diagnostics += 1;
        }
        if obj != h.object
            || inventory != h.object_id
            || slots != 1
            || !carrier
            || !s
                .recipe
                .is_some_and(|r| call_native(ctx.base + MODEL, &obj)[0] == r.model)
        {
            h.proof = None;
            return;
        }
        let exact = index(ctx.base, h.actor_id)
            .zip(index(ctx.base, h.object_id))
            .and_then(|(a, o)| proof(&a, &o, s.physical.manifest));
        if exact.is_some() && exact == h.proof {
            h.status = EQUIPPED;
            h.equipment_epoch = accounts::epoch();
            s.change(READY, "whole bag equipped, exact player contents verified");
        } else {
            h.proof = exact;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> physical::Snapshot {
        physical::Snapshot {
            serial: 8,
            bound: true,
            present: true,
            binding: binding::VERIFIED,
            manifest: physical::Manifest {
                model_item: FILLABLE_BAG,
                counts: [1, 2, 0, 0, 0, 0],
            },
            ..Default::default()
        }
    }

    #[test]
    fn missing_offer_keeps_the_collection_locked_until_cleanup_is_known() {
        for (stage, status) in [(UNCERTAIN, AMBIGUOUS), (REMOVED, DECLINED)] {
            let mut s = State::default();
            assert!(s.handoff.offer(8, snapshot(), Instant::now()));
            s.change(REMOVING, "");
            assert_eq!(s.handoff.status, OFFERED);
            s.change(stage, "");
            assert_eq!(s.handoff.status, status);
        }
        let mut s = State::default();
        assert!(s.handoff.offer(8, snapshot(), Instant::now()));
        s.change(UNCERTAIN, "");
        assert_eq!(s.handoff.status, AMBIGUOUS);
    }

    #[test]
    fn release_owns_cleanup_and_terminal_result_survives_expiry() {
        let now = Instant::now();
        let mut s = State {
            stage: READY,
            ..Default::default()
        };
        assert!(s.begin(FILLABLE_BAG, Vec3::new(1., 2., 3.), now));
        s.physical = snapshot();
        s.change(VISIBLE, "");
        let q = s.request.unwrap();
        assert!(!s.handoff.offer(7, snapshot(), now));
        assert!(!s.handoff.offer(
            8,
            physical::Snapshot {
                bound: false,
                ..snapshot()
            },
            now
        ));
        assert!(s.handoff.offer(8, snapshot(), now));
        assert!(!s.handoff.offer(8, snapshot(), now));
        s.handoff.status = TASK_SENT;
        s.cancel();
        assert_eq!(s.stage, VISIBLE);
        assert!(!s.remove_physical(8, false, now, q.epoch, q.revision));
        s.expire(now + Duration::from_secs(21), q.epoch, q.revision);
        assert_eq!(s.stage, UNCERTAIN);
        assert_eq!(s.handoff.status, AMBIGUOUS);
        assert!(!s.begin(FILLABLE_BAG, Vec3::new(1., 2., 3.), now));
        s.handoff.status = EQUIPPED;
        s.change(READY, "");
        assert_eq!((s.handoff.serial, s.handoff.status), (8, EQUIPPED));
    }

    #[test]
    fn exact_equipment_and_empty_source_are_both_mandatory() {
        let mut m = snapshot().manifest;
        m.counts = [3, 2, 0, 0, 0, 0];
        let mut a = storage::Index::default();
        let slot = 0x2a0de6f6;
        let mut keys = storage::BagKeys {
            owner: [1, 2],
            ..Default::default()
        };
        let mut rows = Vec::new();
        for (n, &(item, _)) in ITEMS.iter().take(2).enumerate() {
            rows.push(storage::Stack {
                item,
                slot: economy::BAG_CONTENTS,
                count: m.counts[n].into(),
                root: false,
                class_tag: Some(0xfe403402),
            });
            keys.stacks.insert(item, [item.into(), 4]);
        }
        a.keys.insert(slot, keys);
        a.bags.push((slot, FILLABLE_BAG, rows));
        let mut o = storage::Index {
            visited: 1,
            stacks: vec![storage::Stack {
                item: 0xf3a2b841,
                slot: 0xa1212100,
                count: 1,
                root: true,
                class_tag: Some(0x7b7bb1d7),
            }],
            ..Default::default()
        };
        let original = proof(&a, &o, m).unwrap();
        a.bags[0].1 = economy::CASH;
        assert!(proof(&a, &o, m).is_none());
        // Live pickup had a carry bag in slot A and the reverse stack order.
        a.bags[0].1 = vickimod_sdk::loot::BAG;
        a.bags[0].2.reverse();
        let carried = proof(&a, &o, m).unwrap();
        assert_ne!(carried, original);
        assert_eq!(carried, proof(&a, &o, m).unwrap());
        assert_eq!((carried.0, carried.1), (slot, 0x970d49ae));
        o.partial = true;
        assert!(proof(&a, &o, m).is_none());
        o.partial = false;
        o.stacks.push(a.bags[0].2[0]);
        assert!(proof(&a, &o, m).is_none());
        o.stacks.pop();
        a.bags[0].2[0].count += 1;
        assert!(proof(&a, &o, m).is_none());
    }

    #[test]
    #[ignore = "requires local 1.0.2.1 executable"]
    fn verify_local_handoff_handlers() {
        let exe = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let n = Natives::scan_pe_file(&exe);
        for &(hash, at) in HANDLERS {
            assert_eq!(n.find(hash), Some(at as u32), "native {hash:X}");
        }
        let (code, _) = crate::natives::pe_sections(&exe, true).unwrap();
        for &(at, signature) in SITES {
            let bytes = code
                .iter()
                .find_map(|(base, section)| section.get(at.checked_sub(*base)?..)?.get(..16))
                .unwrap();
            assert_eq!(bytes, signature.to_le_bytes(), "site {at:X}");
        }
    }
}
