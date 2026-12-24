//! Read-only proof of the inventory associated with our streamed pickup,
//! plus a separate opt-in component request for a disposable test bag.
//! A model, a manifest and a carried bag are never inventory evidence.
use super::{Context, Natives, PED, call_native, peek_val};
use crate::economy::{INVENTORY_TABLE_SIZE, MANAGER};
use std::sync::atomic::{AtomicBool, Ordering};

const GET_OBJECT: usize = 0x4c13b20;
const IS_OBJECT: usize = 0x3c0d940;
const MODEL: usize = 0x3c0a460;
const INVENTORY: usize = 0x3e8a270;
const PED_INVENTORY: usize = 0x3e8a2d0;
const VALID: usize = 0x3e8a450;
const HANDLERS: &[(u64, usize)] = &[
    (0x9CF4DA51AF6643AA, GET_OBJECT),
    (0x5C8A0210F5D85AB9, IS_OBJECT),
    (0x6DEF2C9A2589560C, MODEL),
    (0x406BB357E4B54984, INVENTORY),
    (0x5C09919CEC2DCB5D, PED_INVENTORY),
    (0x966C9177B27F5C85, VALID),
];

// PED and the type-6 pickup resolver are already checked by world::service.
// GET_PICKUP_OBJECT copies both handle cells in and out. Its implementation
// resolves the pickup, checks the linked object's generation and returns a
// type-2 handle. The object inventory getter returns -1 for a missing owner.
const SITES: &[(usize, u128)] = &[
    (GET_OBJECT, 0x4778ce89480010798340ec8348535756),
    (0x4c13b4f, 0x10f8c50000b5d4e80229f8c50010f8c5),
    (0x4c13b5c, 0x480011f8c5f9894808468b480310f8c5),
    (0x4c1f14d, 0x000000e4888b6174c0854800c788aee8),
    (0x4c1f1a5, 0x68e95e30c48348c1014800000002b841),
    (IS_OBJECT, 0x483c78ce89480010798338ec83485756),
    (0x3c0d966, 0x4e8b480001f32de80129f8c50010f8c5),
    (MODEL, 0x483978ce89480010798338ec83485756),
    (0x3c0a486, 0x4e8b48fd04719de80129f8c50010f8c5),
    (INVENTORY, 0x483b78ce89480010798338ec83485756),
    (0x3e8a296, 0x4e8b48fe216aede80129f8c50010f8c5),
    (0x20a0db9, 0x1474c08548ff60388ce80000009c888b),
    (0x20a0dd2, 0xffffffffb80860ff4838c48348018b48),
    (PED_INVENTORY, 0x483b78ce89480010798338ec83485756),
    (0x3e8a2f6, 0x4e8b480001de4de80129f8c50010f8c5),
    (VALID, 0x483178ce89480010798328ec83485756),
    (0x3e8a472, 0x018948c0b60f084e8b48fe216888e808),
    (0x20a0d0e, 0x0fc08548feaa4036e808881ec30d8b48),
];
static ENABLED: AtomicBool = AtomicBool::new(false);
// Despite its name _INVENTORY_CAN_OBJECT_HAVE_INVENTORY may ATTACH a
// component. Its helper at 0x5dc38b0 checks the same component table entry
// (+0x5b) as the inventory getter and requests type 0x23 when absent.
const ENSURE: usize = 0x3e89330;
const COMPONENT_MANAGER: usize = 0xab56e30;
const BAG_MODEL: u64 = 0xCC8B2EC5037E818D;
const ENSURE_SITES: &[(usize, u128)] = &[
    (ENSURE, 0x483c78ce89480010798338ec83485756),
    (0x3e89356, 0x4e8b480002560de80129f8c50010f8c5),
    (0x3eae98f, 0x38c48348c0310775c08548fd48d23ce8),
    (0x3eae9a0, 0x4801f14f01e8c2894806ca84890d8b48),
    (0x5dc38b9, 0x8548fa588129e8d689480000009c8a8b),
    (0x5dc38dc, 0x448800000005402444c700000023b941),
    (0x5dc38fa, 0x5f48c483480000009c8e8bfa7667c1e8),
    (0x34b9f0, 0xf778e2c40a8739b4158d4800000511b8),
    (0x16a4650, 0xf778e2c40951ad54158d4800000511b8),
    (0x52a0c0, 0x58ec8148535557565441554156415741),
];
const ENSURE_HASH: u64 = 0x35495A6A573B5D01;
static ENSURE_READY: AtomicBool = AtomicBool::new(false);

pub(super) fn configure(natives: &Natives, image: &[u8]) {
    let ready = image.len() == 0xb06d000
        && HANDLERS
            .iter()
            .all(|&(hash, rva)| natives.find(hash) == Some(rva as u32))
        && SITES
            .iter()
            .all(|&(at, bytes)| image.get(at..at + 16) == Some(&bytes.to_le_bytes()[..]));
    ENABLED.store(ready, Ordering::Release);
    ENSURE_READY.store(
        ready
            && natives.find(ENSURE_HASH) == Some(ENSURE as u32)
            && ENSURE_SITES
                .iter()
                .all(|&(at, bytes)| image.get(at..at + 16) == Some(&bytes.to_le_bytes()[..])),
        Ordering::Release,
    );
}

const UNSUPPORTED: u32 = 1;
const NO_OBJECT: u32 = 2;
const WRONG_MODEL: u32 = 3;
pub(super) const NO_INVENTORY: u32 = 4;
const INVALID: u32 = 5;
const PLAYER: u32 = 6;
const CHANGED: u32 = 7;
pub(super) const VERIFIED: u32 = 8;

/// Only the ID is verified. This does not establish the presence of any
/// stacks or authorize writing into the inventory. Never retain a handle.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Evidence {
    pub(super) status: u32,
    pub(super) model: u64,
    pub(super) inventory: u32,
    /// True only in the component request that immediately observed a
    /// verified A3 inventory. Never inferred from a later callback.
    pub(super) initialized: bool,
}

impl Evidence {
    fn unavailable(status: u32, model: u64) -> Self {
        Self {
            status,
            model,
            inventory: 0,
            initialized: false,
        }
    }
}

pub(super) fn observe(ctx: &Context, pickup: [u64; 2], expected: u64) -> Evidence {
    sample(ctx, pickup, expected, false)
}

/// Only world::monitor may spend the one-shot permission, after an
/// unbound observation on a blocked, owned, explicitly enabled test bag.
pub(super) fn ensure_once(ctx: &Context, pickup: [u64; 2], expected: u64) -> Evidence {
    if !ENSURE_READY.load(Ordering::Acquire)
        || !ENSURE_SITES
            .iter()
            .all(|&(at, bytes)| peek_val::<u128>(ctx.base + at) == Some(bytes))
        || peek_val::<usize>(ctx.base + COMPONENT_MANAGER).unwrap_or(0) == 0
    {
        return Evidence::unavailable(UNSUPPORTED, 0);
    }
    sample(ctx, pickup, expected, true)
}

fn sample(ctx: &Context, pickup: [u64; 2], expected: u64, ensure: bool) -> Evidence {
    if !ENABLED.load(Ordering::Acquire)
        || !SITES
            .iter()
            .all(|&(at, bytes)| peek_val::<u128>(ctx.base + at) == Some(bytes))
    {
        return Evidence::unavailable(UNSUPPORTED, 0);
    }
    // VALID dereferences the manager without a null check. As in Probe::read,
    // require a live manager with a populated table before querying validity.
    if peek_val::<usize>(ctx.base + MANAGER)
        .filter(|&m| m != 0)
        .and_then(|m| m.checked_add(INVENTORY_TABLE_SIZE))
        .and_then(peek_val::<u32>)
        .unwrap_or(0)
        == 0
    {
        return Evidence::unavailable(INVALID, 0);
    }
    // SAFETY: owner-script callback in world::monitor, checked handler
    // registrations and ABI, only the pickup returned by this script.
    query(pickup, expected, ensure, |at, args| unsafe {
        call_native(ctx.base + at, args)
    })
}

fn query(
    pickup: [u64; 2],
    expected: u64,
    ensure: bool,
    mut call: impl FnMut(usize, &[u64]) -> [u64; 4],
) -> Evidence {
    if pickup[0] == 0 {
        return Evidence::unavailable(NO_OBJECT, 0);
    }
    let [a, b, ..] = call(GET_OBJECT, &pickup);
    let object = [a, b];
    if a == 0 || object == pickup || call(IS_OBJECT, &object)[0] != 1 {
        return Evidence::unavailable(NO_OBJECT, 0);
    }
    let model = call(MODEL, &object)[0];
    let fail = |status| Evidence::unavailable(status, model);
    if model == 0 || model != expected || (ensure && model != BAG_MODEL) {
        return fail(WRONG_MODEL);
    }
    let mut inventory = call(INVENTORY, &object)[0] as u32;
    let attach = ensure && inventory == u32::MAX;
    if !attach && matches!(inventory, 0 | u32::MAX) {
        return fail(NO_INVENTORY);
    }
    if !attach && call(VALID, &[inventory.into()])[0] != 1 {
        return fail(INVALID);
    }
    let [p, q, ..] = call(PED, &[]);
    if p == 0 || [p, q] == object {
        return fail(INVALID);
    }
    let player = call(PED_INVENTORY, &[p, q])[0] as u32;
    if matches!(player, 0 | u32::MAX) || call(VALID, &[player.into()])[0] != 1 {
        return fail(INVALID);
    }
    let reread = |call: &mut dyn FnMut(usize, &[u64]) -> [u64; 4]| {
        (call(GET_OBJECT, &pickup)[..2] == object
            && call(IS_OBJECT, &object)[0] == 1
            && call(MODEL, &object)[0] == model)
            .then(|| call(INVENTORY, &object)[0] as u32)
    };
    let mut acknowledged = false;
    if attach {
        if player >> 24 != 0xc0 || reread(&mut call) != Some(u32::MAX) {
            return fail(CHANGED);
        }
        // Even a true result says nothing about whether a live inventory
        // exists. Only the original pickup's actual readback is evidence.
        acknowledged = call(ENSURE, &object)[0] == 1;
        let Some(id) = reread(&mut call) else {
            return fail(CHANGED);
        };
        inventory = id;
        if matches!(inventory, 0 | u32::MAX) {
            return fail(NO_INVENTORY);
        }
    }
    if inventory == player || inventory >> 24 == 0xc0 {
        return fail(PLAYER);
    }
    // Re-resolve rather than trusting an entity across the player query.
    if reread(&mut call) != Some(inventory) || call(VALID, &[inventory.into()])[0] != 1 {
        return fail(CHANGED);
    }
    Evidence {
        status: VERIFIED,
        model,
        inventory,
        initialized: acknowledged && inventory >> 24 == 0xa3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAG: u32 = 0xa30000f6;
    const OTHER: u32 = 0xa20000f6;
    const ACTOR: u32 = 0xc0000001;
    const NONE: u32 = u32::MAX;

    /// Simulate a title in which the pickup, object and ped all have
    /// different second cells. The caller may only target the exact object.
    fn run(ids: &[u32], model: u64, ensure: bool, recycled_at: usize) -> (Evidence, usize) {
        simulate(ids, model, ensure, recycled_at, true)
    }

    fn simulate(
        ids: &[u32],
        model: u64,
        ensure: bool,
        recycled_at: usize,
        acknowledged: bool,
    ) -> (Evidence, usize) {
        let mut reads = ids.iter();
        let mut attachments = 0;
        let mut resolves = 0;
        let ev = query([1, 2], BAG_MODEL, ensure, |at, args| {
            let result = match at {
                GET_OBJECT => {
                    assert_eq!(args, [1, 2]);
                    resolves += 1;
                    return [3, if resolves == recycled_at { 44 } else { 4 }, 0, 0];
                }
                PED => {
                    assert!(args.is_empty());
                    return [5, 6, 0, 0];
                }
                PED_INVENTORY => {
                    assert_eq!(args, [5, 6]);
                    ACTOR.into()
                }
                VALID => {
                    assert_eq!(args.len(), 1);
                    u64::from(matches!(args[0] as u32, BAG | ACTOR | OTHER))
                }
                _ => {
                    assert_eq!(args, [3, 4]);
                    match at {
                        IS_OBJECT => 1,
                        MODEL => model,
                        INVENTORY => *reads.next().unwrap() as i32 as i64 as u64,
                        ENSURE => {
                            attachments += 1;
                            u64::from(acknowledged)
                        }
                        _ => panic!("unexpected native {at:X}"),
                    }
                }
            };
            [result, 0, 0, 0]
        });
        (ev, attachments)
    }

    #[test]
    fn passive_observation_never_requests_an_inventory() {
        for (ids, status) in [
            (&[NONE][..], NO_INVENTORY),
            (&[0], NO_INVENTORY),
            (&[ACTOR], PLAYER),
            (&[42], INVALID),
            (&[BAG, NONE], CHANGED),
            (&[BAG, BAG], VERIFIED),
        ] {
            let (ev, attachments) = run(ids, BAG_MODEL, false, 0);
            assert_eq!((ev.status, attachments), (status, 0));
            assert_eq!(ev.inventory, if status == VERIFIED { BAG } else { 0 });
            assert!(!ev.initialized);
        }
    }

    #[test]
    fn missing_entity_unrecognized_model_or_player_alias_cannot_be_modified() {
        for (object, is_object, model, expected) in [
            ([0, 0], 0, BAG_MODEL, NO_OBJECT),
            ([1, 2], 1, BAG_MODEL, NO_OBJECT),
            ([3, 4], 0, BAG_MODEL, NO_OBJECT),
            ([3, 4], 1, 0x6617D8869E9FB710, WRONG_MODEL),
            ([3, 4], 1, BAG_MODEL, INVALID),
        ] {
            // Even if the requested and actual model match, only the
            // verified bag model is eligible for the component probe.
            let ev = query([1, 2], model, true, |at, _| match at {
                GET_OBJECT | PED => [object[0], object[1], 0, 0],
                IS_OBJECT => [is_object, 0, 0, 0],
                MODEL => [model, 0, 0, 0],
                INVENTORY => [u64::MAX, 0, 0, 0],
                _ => panic!("unexpected native {at:X}"),
            });
            assert_eq!((ev.status, ev.inventory), (expected, 0));
            assert!(!ev.initialized);
        }
    }

    #[test]
    fn only_the_same_unbound_object_can_get_a_component() {
        for (ids, model, recycled, status, requests) in [
            (&[][..], 1, 0, WRONG_MODEL, 0),
            (&[0], BAG_MODEL, 0, NO_INVENTORY, 0),
            (&[ACTOR], BAG_MODEL, 0, PLAYER, 0),
            (&[BAG, BAG], BAG_MODEL, 0, VERIFIED, 0),
            (&[NONE], BAG_MODEL, 2, CHANGED, 0),
            (&[NONE, BAG], BAG_MODEL, 0, CHANGED, 0),
            (&[NONE, NONE], BAG_MODEL, 3, CHANGED, 1),
            (&[NONE, NONE, NONE], BAG_MODEL, 0, NO_INVENTORY, 1),
            (&[NONE, NONE, ACTOR], BAG_MODEL, 0, PLAYER, 1),
            (&[NONE, NONE, BAG, BAG], BAG_MODEL, 0, VERIFIED, 1),
        ] {
            let (ev, attachments) = run(ids, model, true, recycled);
            assert_eq!((ev.status, attachments), (status, requests));
            assert_eq!(ev.inventory, if status == VERIFIED { BAG } else { 0 });
            assert_eq!(ev.initialized, requests == 1 && status == VERIFIED);
        }
    }

    #[test]
    fn only_immediate_complete_a3_readback_reports_initialization() {
        let (denied, _) = simulate(&[NONE, NONE, BAG, BAG], BAG_MODEL, true, 0, false);
        assert_eq!(denied.status, VERIFIED);
        assert!(!denied.initialized);
        let (other, _) = run(&[NONE, NONE, OTHER, OTHER], BAG_MODEL, true, 0);
        assert_eq!(other.status, VERIFIED);
        assert!(!other.initialized);
        let (changed, _) = run(&[NONE, NONE, BAG, OTHER], BAG_MODEL, true, 0);
        assert_eq!(changed.status, CHANGED);
        assert!(!changed.initialized);
        let (missing, _) = run(&[NONE, NONE, NONE], BAG_MODEL, true, 0);
        let (late, _) = run(&[BAG, BAG], BAG_MODEL, false, 0);
        assert_eq!((missing.status, late.status), (NO_INVENTORY, VERIFIED));
        assert!(!missing.initialized && !late.initialized);
    }

    #[test]
    #[ignore = "requires local 1.0.2.1 executable"]
    fn verify_local_binding_handlers() {
        let exe = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let n = Natives::scan_pe_file(&exe);
        for &(hash, at) in HANDLERS.iter().chain(&[(ENSURE_HASH, ENSURE)]) {
            assert_eq!(n.find(hash), Some(at as u32), "native {hash:X}");
        }
        let (code, _) = crate::natives::pe_sections(&exe, true).unwrap();
        for &(at, signature) in SITES.iter().chain(ENSURE_SITES) {
            let bytes = code
                .iter()
                .find_map(|(base, section)| section.get(at.checked_sub(*base)?..)?.get(..16))
                .unwrap();
            assert_eq!(bytes, signature.to_le_bytes(), "site {at:X}");
        }
    }
}
