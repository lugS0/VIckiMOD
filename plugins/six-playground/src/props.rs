//! One managed, visual-only prop. The render service copies meshes on submit.
//! No stock model IDs, permanent registrations, HUD sprites or game objects.
mod crate_mesh;

use super::{Frame, HostV1, OK, Value, Vec3, bridge, experiments, json};
use six_sdk::assets::{Catalog, Material, Provider, Vertex};
use std::{
    ffi::c_void,
    ptr,
    time::{Duration, Instant},
};

const ASSET: &str = "six_playground.crate";
const ATLAS: &str = "six_playground.crate_skin";
const TTL: Duration = Duration::from_secs(60);

// Host extension, optional even on ABI v1. Keep the pinned plugin SDK usable
// with older releases. No pointer in a submission outlives the call.
#[repr(C)]
struct Submission {
    serial: u64,
    position: [f32; 3],
    heading: f32,
    vertices: *const Vertex,
    vertex_count: usize,
    indices: *const u16,
    index_count: usize,
    rgba: *const u8,
    width: u32,
    height: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Stats {
    serial: u64,
    draws: u64,
    status: u32,
    depth: u32,
}

#[repr(C)]
struct Service {
    size: u32,
    version: u32,
    submit: unsafe extern "system" fn(*mut c_void, *const Submission) -> i32,
    read: unsafe extern "system" fn(*mut c_void, *mut Stats) -> i32,
}

struct Renderer {
    table: &'static Service,
    context: usize,
}

impl Renderer {
    fn query(host: &'static HostV1) -> Option<Self> {
        if std::env::var("SIX_PLAYGROUND_AUTOMATION").as_deref() != Ok("1")
            || std::env::var("VODKA_WORLD_PROPS").as_deref() != Ok("1")
            || bridge::profile().is_none()
        {
            return None;
        }
        let mut p = ptr::null();
        let name = b"world_props";
        // SAFETY: HostV1 supplies a resident table covering the requested size.
        let result = unsafe {
            (host.query)(
                host.context,
                name.as_ptr(),
                name.len(),
                1,
                size_of::<Service>() as u32,
                &mut p,
            )
        };
        if result != OK || p.is_null() {
            return None;
        }
        let table = unsafe { &*p.cast::<Service>() };
        (table.version == 1 && table.size >= size_of::<Service>() as u32).then_some(Self {
            table,
            context: host.context as usize,
        })
    }
    fn read(&self) -> Option<Stats> {
        let mut s = Stats::default();
        // SAFETY: the service writes one fixed-size value synchronously.
        let result = unsafe { (self.table.read)(self.context as *mut c_void, &mut s) };
        (result == OK).then_some(s)
    }
    fn submit(&self, serial: u64, place: &Placement, m: Material<'_>) -> bool {
        let Vec3 { x, y, z } = place.point;
        let data = Submission {
            serial,
            position: [x, y, z],
            heading: place.heading,
            vertices: m.prop.vertices.as_ptr(),
            vertex_count: m.prop.vertices.len(),
            indices: m.prop.indices.as_ptr(),
            index_count: m.prop.indices.len(),
            rgba: m.texture.rgba.as_ptr(),
            width: m.texture.width.into(),
            height: m.texture.height.into(),
        };
        // SAFETY: all spans are borrowed from a validated, resident catalog.
        unsafe { (self.table.submit)(self.context as *mut c_void, &data) == OK }
    }
    fn clear(&self, serial: u64) -> bool {
        let Some(current) = self.read() else {
            return false;
        };
        if current.serial != serial {
            return current.serial == 0 && current.status == 0;
        }
        // SAFETY: a null submission withdraws this provider's single prop.
        let result = unsafe { (self.table.submit)(self.context as *mut c_void, ptr::null()) };
        result == OK && self.read().is_some_and(|s| s.serial == 0 && s.status == 0)
    }
}

struct Placement {
    provider: Provider,
    actor: u8,
    point: Vec3,
    heading: f32,
    since: Instant,
}

pub(super) struct Scene {
    renderer: Option<Renderer>,
    catalog: Option<Catalog>,
    active: Option<Placement>,
    serial: u64,
    stats: Stats,
    inspections: u32,
    failed: bool,
}

impl Scene {
    pub(super) fn connect(host: &'static HostV1) -> Self {
        Self::new(Renderer::query(host))
    }
    fn new(renderer: Option<Renderer>) -> Self {
        Self {
            renderer,
            catalog: None,
            active: None,
            serial: 0,
            stats: Stats::default(),
            inspections: 0,
            failed: false,
        }
    }
    fn submit(&self) -> bool {
        let (Some(r), Some(p), Some(c)) = (&self.renderer, &self.active, &self.catalog) else {
            return false;
        };
        c.model(ASSET).is_ok_and(|m| r.submit(self.serial, p, m))
    }
    pub(super) fn spawn(&mut self, f: Frame) -> &'static str {
        let Some(r) = &self.renderer else {
            return "World prop renderer unavailable";
        };
        if self.active.is_some() || r.read().is_none_or(|s| s.serial != 0 || s.status != 0) {
            return "World prop service busy";
        }
        // The actor transform is near the hips. Approximate foot height on
        // level pavement until the host supplies a ground query.
        let mut point = f.ahead(3.5);
        point.z -= 0.95;
        if !experiments::safe(f)
            || f.actor > 1
            || !f.heading.is_finite()
            || !(point.x.abs() < 50_000. && point.y.abs() < 50_000. && point.z.abs() < 5000.)
            || point == Vec3::ZERO
        {
            return "Stand still outside in free roam";
        }
        let Some(next) = self.serial.checked_add(1) else {
            return "Crate serial exhausted";
        };
        let c = self.catalog.get_or_insert_with(|| Catalog::new([]));
        let Ok(provider) = crate_mesh::mount(c) else {
            return "Crate asset registration failed";
        };
        self.active = Some(Placement {
            provider,
            actor: f.actor,
            point,
            heading: (f.heading + 16.).rem_euclid(360.),
            since: Instant::now(),
        });
        self.serial = next;
        self.stats = Stats::default();
        self.inspections = 0;
        self.failed = false;
        if !self.submit() {
            self.stop(true);
            return "Crate submission failed";
        }
        "Crate submitted"
    }
    fn stage(&self) -> &'static str {
        if self.failed {
            "failed"
        } else if self.serial == 0 {
            "idle"
        } else if self.active.is_none() {
            "removed"
        } else if self.stats.serial == self.serial
            && self.stats.status == 2
            && self.stats.draws > 0
            && matches!(self.stats.depth, 1 | 2)
        {
            "drawn"
        } else {
            "submitted"
        }
    }
    pub(super) fn inspect(&mut self) -> &'static str {
        if self.stage() != "drawn" {
            return "No depth-tested crate draw";
        }
        self.inspections = self.inspections.saturating_add(1);
        "Crate inspected"
    }
    pub(super) fn remove(&mut self) -> &'static str {
        if self.active.is_none() {
            return "No active crate";
        }
        if self.stop(false) {
            "Crate removed"
        } else {
            "Crate cleanup unconfirmed"
        }
    }
    fn stop(&mut self, failed: bool) -> bool {
        self.failed = failed;
        if !self.renderer.as_ref().is_some_and(|r| r.clear(self.serial)) {
            self.failed = true;
            return false;
        }
        if let (Some(p), Some(c)) = (self.active.take(), &mut self.catalog) {
            c.unmount(&p.provider);
        }
        if !failed {
            self.stats = Stats::default();
        }
        true
    }
    pub(super) fn tick(&mut self, frame: Option<Frame>, reset: bool) -> bool {
        let Some(p) = &self.active else { return false };
        if self.failed {
            return false;
        }
        if reset
            || p.since.elapsed() >= TTL
            || frame.is_none_or(|f| {
                f.actor != p.actor
                    || f.mission
                    || f.interior
                    || f.vehicle.is_some()
                    || f.position.distance(p.point) > 30.
            })
        {
            self.stop(false);
            return true;
        }
        let before = self.stage();
        let Some(stats) = self.renderer.as_ref().and_then(Renderer::read) else {
            self.stop(true);
            return true;
        };
        self.stats = stats;
        if stats.serial != self.serial || !matches!(stats.status, 1..=4 | 6) || !self.submit() {
            self.stop(true);
            return true;
        }
        before != self.stage()
    }
    pub(super) fn evidence(&self) -> Value {
        let p = self.active.as_ref();
        json!({
            "enabled": self.renderer.is_some(), "serial": self.serial, "stage": self.stage(),
            "asset": ASSET, "texture": ATLAS, "position": p.map(|v| v.point),
            "heading": p.map_or(0., |v| v.heading), "inspections": self.inspections,
            "draws": self.stats.draws, "depth": matches!(self.stats.depth, 1 | 2),
            "depth_mode": self.stats.depth, "renderer_status": self.stats.status,
            "remaining_ms": p.map(|v| TTL.saturating_sub(v.since.elapsed()).as_millis() as u64),
        })
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        if self.active.is_some() {
            self.stop(false);
        }
    }
}

#[cfg(test)]
mod tests;
