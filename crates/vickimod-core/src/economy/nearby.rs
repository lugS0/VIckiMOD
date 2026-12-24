//! Short-lived, read-only validation observations. No persistent entity IDs.
use super::{Natives, Observation, accounts, call_native, loot_spawn};
use parking_lot::Mutex;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use vickimod_sdk::{loot::nearby::*, math::Vec3};

const COORDS: usize = 0x3c09d00;
// Packed argument reads in the two object handlers and CREATE_PICKUP.
const CHECKS: &[(usize, &[u8])] = &[
    (0x4c129ee, &[0xc5, 0xf8, 0x10, 0x40, 8]),
    (0x4c12a98, &[0xc5, 0xf8, 0x10, 0x40, 8]),
    (
        0x4c12cd6,
        &0x10f8c5022978c1c458488b484010f8c5u128.to_le_bytes(),
    ),
    (
        COORDS,
        &0x4f78ce89480010798340ec8348535756u128.to_le_bytes(),
    ),
];
static ENABLED: AtomicBool = AtomicBool::new(false);
pub(super) fn configure(natives: &Natives, image: &[u8]) -> bool {
    let ok = image.len() == 0xb06d000
        && natives.find(crate::natives::GET_ENTITY_COORDS) == Some(COORDS as u32)
        && CHECKS
            .iter()
            .all(|&(a, b)| image.get(a..a + b.len()) == Some(b));
    ENABLED.store(ok, Ordering::Release);
    ok
}
pub(super) fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

/// # Safety
/// Only on the validated sampling thread, for a title-confirmed object
/// from the current player's current carried entity list.
pub(super) unsafe fn object(base: usize, h: [u64; 2], model: u64, inventory: bool) -> Entry {
    // SAFETY: same two-cell entity ABI as game_thread's vehicle sampler.
    let p = unsafe { call_native(base + COORDS, &[h[0], h[1], 1]) };
    let position = Vec3::new(
        f32::from_bits(p[0] as u32),
        f32::from_bits((p[0] >> 32) as u32),
        f32::from_bits(p[1] as u32),
    );
    Entry {
        kind: CARRIED_OBJECT,
        model,
        position,
        has_inventory: u32::from(inventory),
        ..Entry::default()
    }
}

const MAX_REQUESTS: usize = 48;
const RANGE: f32 = 30.;
struct Sample {
    at: Instant,
    epoch: u64,
    revision: u64,
    actor: u32,
    carried: Vec<Entry>,
    requests: VecDeque<(Instant, Entry)>,
}
static LAST: Mutex<Option<Sample>> = Mutex::new(None);

pub(super) fn record(
    at: Instant,
    epoch: u64,
    revision: u64,
    position: Vec3,
    model: Option<u64>,
    definition: Option<u32>,
) {
    let mut lock = LAST.lock();
    let Some(s) = lock.as_mut() else { return };
    let kind = match (model, definition) {
        (Some(m), None) if !matches!(m, 0 | u64::MAX) => OBJECT_REQUEST,
        (None, Some(d)) if !matches!(d, 0 | u32::MAX) => PICKUP_REQUEST,
        _ => return,
    };
    if (s.epoch, s.revision) != (epoch, revision) || !valid(position) {
        return;
    }
    if s.requests.len() == MAX_REQUESTS {
        s.requests.pop_front();
    }
    s.requests.push_back((
        at,
        Entry {
            kind,
            position,
            model: model.unwrap_or(0),
            definition: definition.unwrap_or(0),
            ..Default::default()
        },
    ));
}
pub(super) fn publish(
    at: Instant,
    epoch: u64,
    revision: u64,
    obs: Option<&Observation>,
    carried: Vec<Entry>,
) {
    let mut lock = LAST.lock();
    let Some(o) =
        obs.filter(|o| o.actor.is_campaign_protagonist() && o.result.is_ok() && revision != 0)
    else {
        *lock = None;
        return;
    };
    let actor = o.actor as u32;
    let mut requests = lock
        .take()
        .filter(|s| (s.epoch, s.revision, s.actor) == (epoch, revision, actor))
        .map(|s| s.requests)
        .unwrap_or_default();
    requests.retain(|(t, _)| at.saturating_duration_since(*t) < Duration::from_secs(8));
    *lock = Some(Sample {
        at,
        epoch,
        revision,
        actor,
        carried,
        requests,
    });
}

impl Sample {
    fn read(&self, now: Instant, player: Vec3, actor: u32, preview: Option<Entry>) -> Snapshot {
        let mut out = Snapshot::default();
        let elapsed = now.saturating_duration_since(self.at);
        if elapsed >= Duration::from_millis(1500) || actor != self.actor || !valid(player) {
            return out;
        }
        out.valid = 1;
        let mut rows = Vec::new();
        for (at, mut row) in self.requests.iter().copied() {
            let age = now.saturating_duration_since(at);
            if age < Duration::from_secs(8) && row.position.distance(player) <= RANGE {
                row.age_ms = age.as_millis() as u32;
                rows.push(row);
            }
        }
        rows.sort_by(|a, b| {
            a.position
                .distance(player)
                .total_cmp(&b.position.distance(player))
                .then(a.age_ms.cmp(&b.age_ms))
        });
        let carried = self.carried.iter().map(|entry| Entry {
            age_ms: elapsed.as_millis() as u32,
            ..*entry
        });
        for r in preview
            .into_iter()
            .chain(carried)
            .chain(rows)
            .take(MAX_ROWS)
        {
            out.rows[out.count as usize] = r;
            out.count += 1;
        }
        out
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_playground_camera_v1() -> Vec3 {
    if !enabled() || !crate::host::economy_current() {
        return Vec3::ZERO;
    }
    let (base, _) = crate::host::fast_title_image();
    crate::title_v1021::read_gameplay_camera_pos(base).unwrap_or(Vec3::ZERO)
}

#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_nearby_v1(player: Vec3, actor: u32) -> Snapshot {
    let now = Instant::now();
    let epoch = accounts::epoch();
    let revision = crate::host::economy_revision();
    if !enabled() || !crate::host::economy_current() {
        return Snapshot::default();
    }
    let preview = loot_spawn::world::observed(epoch, revision, now);
    let Some(lock) = LAST.try_lock() else {
        return Snapshot::default();
    };
    lock.as_ref()
        .filter(|s| s.epoch == epoch && s.revision == revision)
        .map_or_else(Snapshot::default, |s| s.read(now, player, actor, preview))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_nearest_requests_after_owner_evidence() {
        let now = Instant::now();
        let player = Vec3::new(3., 5., 8.);
        let row = Entry {
            kind: OBJECT_REQUEST,
            position: player,
            model: 99,
            ..Default::default()
        };
        let mut s = Sample {
            at: now,
            actor: 1,
            revision: 1,
            epoch: 1,
            carried: vec![Entry {
                kind: CARRIED_OBJECT,
                ..row
            }],
            requests: VecDeque::new(),
        };
        s.requests.push_back((now - Duration::from_secs(9), row));
        s.requests.push_back((
            now,
            Entry {
                position: Vec3::new(40., 50., 50.),
                ..row
            },
        ));
        assert_eq!(s.read(now, player, 1, None).count, 1);
        for n in (1..20).rev() {
            s.requests.push_back((
                now,
                Entry {
                    position: player + Vec3::new(n as f32, 0., 0.),
                    ..row
                },
            ));
        }
        let out = s.read(
            now,
            player,
            1,
            Some(Entry {
                kind: PREVIEW,
                ..row
            }),
        );
        assert_eq!(out.count, 8);
        assert_eq!(
            (out.rows[0].kind, out.rows[1].kind),
            (PREVIEW, CARRIED_OBJECT)
        );
        assert_eq!((out.rows[2].position.x, out.rows[7].position.x), (4., 9.));
        assert_eq!(s.read(now, player, 0, None).valid, 0);
        assert_eq!(
            s.read(now + Duration::from_secs(2), player, 1, None).valid,
            0
        );
    }
    #[test]
    #[ignore = "requires local 1.0.2.1 executable"]
    fn verify_local_nearby_sites() {
        let exe = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let natives = Natives::scan_pe_file(&exe);
        assert_eq!(
            natives.find(crate::natives::GET_ENTITY_COORDS),
            Some(COORDS as u32)
        );
        let (code, _) = crate::natives::pe_sections(&exe, true).unwrap();
        for &(at, expected) in CHECKS {
            let bytes = code
                .iter()
                .find_map(|(base, section)| {
                    section.get(at.checked_sub(*base)?..)?.get(..expected.len())
                })
                .unwrap();
            assert_eq!(bytes, expected);
        }
    }
}
