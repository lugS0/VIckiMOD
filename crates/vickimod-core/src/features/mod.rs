//! Versioned services for optional ASIs, leaving the existing v7 table intact.
mod districts;
mod navigation;
mod standing;

use crate::{
    game_thread, host,
    memory::{DetourManager, peek_bytes},
    natives::call_native,
};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use vickimod_sdk::features::{Navigation, Services, StoryPolicy, VehicleLabel, VehicleLookup};

static GPS: OnceLock<Navigation> = OnceLock::new();
static STORY: OnceLock<StoryPolicy> = OnceLock::new();
static VEHICLES: OnceLock<VehicleLookup> = OnceLock::new();
static DISTRICTS: OnceLock<[u32; 48]> = OnceLock::new();
static EPOCH: AtomicU64 = AtomicU64::new(0);
static COOP: AtomicBool = AtomicBool::new(false);
static GPS_ACTIVE: AtomicBool = AtomicBool::new(false);
static STORY_ACTIVE: AtomicBool = AtomicBool::new(false);

fn register<T>(cell: &OnceLock<T>, value: T) -> bool {
    if cell.set(value).is_err() {
        return false;
    }
    host::with_host(|h| h.refresh_features());
    true
}
extern "system" fn navigation(n: Navigation) -> bool {
    register(&GPS, n)
}
extern "system" fn story(cb: StoryPolicy) -> bool {
    register(&STORY, cb)
}
extern "system" fn districts(ids: &[u32; 48]) -> bool {
    register(&DISTRICTS, *ids)
}
extern "system" fn vehicles(cb: VehicleLookup) -> bool {
    VEHICLES.set(cb).is_ok()
}
extern "system" fn label(model: u64, out: &mut VehicleLabel) -> bool {
    VEHICLES.get().is_some_and(|lookup| lookup(model, out))
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_features_v1() -> *const Services {
    static API: Services = Services {
        navigation,
        story,
        districts,
        vehicles,
        label,
        route_line: navigation::route_line,
    };
    &API
}
pub(crate) fn reset() {
    EPOCH.fetch_add(1, Ordering::AcqRel);
}
pub(crate) fn disable_story_for_coop() {
    COOP.store(true, Ordering::Release);
}

type Sites = &'static [(usize, &'static [u8])];
type Handlers = &'static [(u64, usize)];
fn matches(base: usize, sites: Sites, handlers: Handlers) -> bool {
    sites
        .iter()
        .all(|&(rva, s)| peek_bytes(base + rva, s.len()).as_deref() == Some(s))
        && handlers
            .iter()
            .all(|&(hash, rva)| game_thread::native_rva(hash) == Some(rva as u32))
}
#[derive(Default)]
pub(crate) struct InstallState {
    pub ready: bool,
    pub scripts: bool,
    navigation: bool,
    story: bool,
    districts: bool,
}
impl InstallState {
    pub fn install(&mut self, detours: &mut DetourManager, base: usize) -> Vec<(u8, String)> {
        let mut logs = Vec::new();
        if !self.ready {
            return logs;
        }
        let mut report = |name: &str, result: Result<(), String>| match result {
            Ok(()) => logs.push((2, format!("{name}: bridge ready"))),
            Err(e) => logs.push((1, format!("{name}: disabled ({e})"))),
        };
        if !self.districts
            && let Some(ids) = DISTRICTS.get()
        {
            self.districts = true;
            report("vickimod_districts", districts::install(base, detours, ids));
        }
        if !self.story && STORY.get().is_some() {
            self.story = true;
            let ok = matches(base, standing::SITES, standing::HANDLERS);
            STORY_ACTIVE.store(ok, Ordering::Release);
            report(
                "vickimod_story",
                ok.then_some(()).ok_or("unsupported player natives".into()),
            );
        }
        if !self.navigation && GPS.get().is_some() {
            self.navigation = true;
            let result = if self.scripts {
                navigation::install(base, detours)
            } else {
                Err("script context unavailable".into())
            };
            GPS_ACTIVE.store(result.is_ok(), Ordering::Release);
            report("vickimod_gps", result);
        }
        logs
    }
}
/// Only constructed on a valid player sample or a script callback, after site checks.
struct Game(usize);
impl Game {
    fn native(&self, rva: usize, args: &[u64]) -> [u64; 4] {
        // Each module verifies its handler hashes and RVAs before activation.
        unsafe { call_native(self.0 + rva, args) }
    }
    fn word(&self, rva: usize, args: &[u64]) -> u32 {
        self.native(rva, args)[0] as u32
    }
}
pub(crate) fn sample(base: usize, size: usize, driving: bool, pos: vickimod_sdk::math::Vec3) {
    let gps = GPS_ACTIVE.load(Ordering::Acquire);
    let story = STORY_ACTIVE.load(Ordering::Acquire) && !COOP.load(Ordering::Acquire);
    if !gps && !story {
        return;
    }
    let Some(clock) = crate::title_v1021::read_clock_snapshot_fast(base, size) else {
        return;
    };
    if gps {
        navigation::sample(base, !clock.on_mission, clock.clock_paused, driving, pos)
    }
    if story
        && !clock.clock_paused
        && let Some(policy) = STORY.get()
    {
        standing::sample(&Game(base), !clock.on_mission, *policy);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires local v1.0.2.1 executable"]
    fn verify_local_feature_sites() {
        use super::{districts, navigation, standing};
        use crate::natives::{Natives, pe_sections};
        let file = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let (code, _) = pe_sections(&file, true).unwrap();
        let natives = Natives::scan_pe_file(&file);
        for sites in [districts::SITES, navigation::SITES, standing::SITES] {
            for &(rva, s) in sites {
                assert!(
                    code.iter().any(|&(start, data)| rva >= start
                        && data.get(rva - start..rva - start + s.len()) == Some(s)),
                    "site {rva:x}"
                );
            }
        }
        for handlers in [navigation::HANDLERS, standing::HANDLERS] {
            for &(hash, rva) in handlers {
                assert_eq!(natives.find(hash), Some(rva as u32), "handler {hash:x}");
            }
        }
    }
}
