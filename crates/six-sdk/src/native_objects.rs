//! Experimental managed object service. Only Core owns the native script
//! handle. A serial is scoped to this process and must never be persisted.
use crate::math::Vec3;
pub const STOCK: u64 = 0xE6C230A9527076A7;
pub fn custom() -> u64 {
    crate::hash::murmur3_x64_64_ci("six_7u_crate")
}

pub const OFF: u32 = 0;
pub const READY: u32 = 1;
pub const REQUEST: u32 = 2;
pub const STREAMING: u32 = 3;
pub const CREATING: u32 = 4;
pub const PRESENT: u32 = 5;
pub const UPDATING: u32 = 6;
pub const REMOVING: u32 = 7;
pub const REMOVED: u32 = 8;
pub const REFUSED: u32 = 9;
pub const UNCERTAIN: u32 = 10;
pub fn phase(stage: u32) -> &'static str {
    match stage {
        READY => "ready",
        REQUEST => "requested",
        STREAMING => "streaming",
        CREATING => "creating",
        PRESENT => "present",
        UPDATING => "updating",
        REMOVING => "removing",
        REMOVED => "removed",
        REFUSED => "refused",
        UNCERTAIN => "uncertain",
        _ => "disabled",
    }
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Snapshot {
    pub serial: u64,
    pub model: u64,
    pub position: Vec3,
    pub heading: f32,
    pub stage: u32,
    pub frozen: u32,
    pub verified: u32,
    pub changes: u32,
    pub reason: u32,
    pub stream: u32,
    pub samples: u32,
}
impl Snapshot {
    pub fn live(self) -> bool {
        self.stage == PRESENT && self.verified == 1 && self.serial != 0
    }
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Request {
    pub op: u32,
    pub serial: u64,
    pub model: u64,
    pub point: Vec3,
    pub heading: f32,
    pub freeze: u32,
}
pub const CREATE: u32 = 1;
pub const TRANSFORM: u32 = 2;
pub const DELETE: u32 = 3;
/// Extend one verified keyed lease by supplying its serial and model.
/// The pose is ignored. Older hosts and the legacy service reject this op.
pub const RENEW: u32 = 4;
impl Request {
    pub fn valid(self) -> bool {
        if self.op == DELETE {
            return self.serial != 0;
        }
        if self.op == RENEW {
            return self.serial != 0 && !matches!(self.model, 0 | 1 | u64::MAX);
        }
        (matches!(self.op, CREATE | TRANSFORM) && (self.op == CREATE) == (self.serial == 0))
            // Structural validity only. Core checks the host catalog at
            // submission so a saved plan can decode before streaming starts.
            && !matches!(self.model, 0 | 1 | u64::MAX)
            && self.freeze <= 1
            && (0.0..360.0).contains(&self.heading)
            && self.point != Vec3::ZERO
            && self.point.x.abs() < 15000.
            && self.point.y.abs() < 15000.
            && (-200.0..2000.).contains(&self.point.z)
    }
}
#[repr(C)]
pub struct Service {
    pub size: u32,
    pub version: u32,
    pub read: extern "system" fn() -> Snapshot,
    pub submit: extern "system" fn(Request) -> u64,
}
impl Service {
    pub fn spawn(&self, model: u64, point: Vec3, heading: f32, frozen: bool) -> u64 {
        (self.submit)(Request {
            op: CREATE,
            serial: 0,
            model,
            point,
            heading,
            freeze: frozen.into(),
        })
    }
    pub fn transform(&self, object: Snapshot, point: Vec3, heading: f32, frozen: bool) -> bool {
        object.live()
            && (self.submit)(Request {
                op: TRANSFORM,
                serial: object.serial,
                model: object.model,
                point,
                heading,
                freeze: frozen.into(),
            }) == object.serial
    }
    pub fn remove(&self, object: Snapshot) -> bool {
        object.live()
            && (self.submit)(Request {
                op: DELETE,
                serial: object.serial,
                ..Default::default()
            }) == object.serial
    }
}
/// Maximum simultaneous keyed entities across all users of [`Entities`].
/// The original [`Service`] has a separate slot.
pub const ENTITY_CAPACITY: usize = 8;

/// Experimental managed Playground table for trusted local mods.
///
/// Use a nonzero stable mod namespace as `owner` and a nonzero local ID as
/// `key`. They scope a placement, not a permission check against other DLLs.
/// Read an unused pair to check for [`READY`]. For native changes a nonzero
/// result acknowledges queuing only. Wait for the **same** serial and [`Snapshot::live`]
/// before interacting. Supply that serial on transform and delete. A recreated
/// placement always receives a new serial.
///
/// Submit a nearby (2–8 m) registered prop or the stock test crate. Core retires
/// temporary entities after 55 seconds or if the player leaves the area.
/// A successful [`RENEW`] returns the same serial synchronously and restarts
/// the 55-second lease without changing the entity or refreshing its evidence.
/// Losing contact with the game script still invalidates interactions. Save
/// authored placements separately and restore only after confirmed removal.
/// Completed receipts may be displaced when the pool fills. Never retry an
/// uncertain outcome automatically. A confirmed world restore retires all
/// bindings, including uncertain ones, without touching stale game handles.
/// A save, slot deletion or player change alone does not reset the pool.
#[repr(C)]
pub struct Entities {
    pub size: u32,
    pub version: u32,
    pub read: extern "system" fn(owner: u64, key: u64) -> Snapshot,
    pub submit: extern "system" fn(owner: u64, key: u64, request: Request) -> u64,
}

#[cfg(windows)]
unsafe fn endpoint<T>(name: &std::ffi::CStr) -> Option<&'static T> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let dll: Vec<u16> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: callers pair each fixed export with the corresponding table.
    // Core remains loaded throughout callbacks. Check the common header
    // before forming a reference to the entire process-lifetime table.
    unsafe {
        let module = GetModuleHandleW(dll.as_ptr());
        if module.is_null() {
            return None;
        }
        let f = GetProcAddress(module, name.as_ptr().cast())?;
        let t = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            extern "system" fn() -> *const T,
        >(f)();
        let header = t.cast::<[u32; 2]>().as_ref()?;
        if *header != [size_of::<T>() as u32, 1] {
            return None;
        }
        t.as_ref()
    }
}
#[cfg(windows)]
pub fn resolve() -> Option<&'static Service> {
    // SAFETY: fixed legacy v1 ABI.
    unsafe { endpoint(c"six_core_objects_v1") }
}
#[cfg(not(windows))]
pub fn resolve() -> Option<&'static Service> {
    None
}

/// Resolve the optional managed service. Never fall back to the global slot.
#[cfg(windows)]
pub fn entities() -> Option<&'static Entities> {
    // SAFETY: fixed keyed v1 ABI.
    unsafe { endpoint(c"six_core_entities_v1") }
}
#[cfg(not(windows))]
pub fn entities() -> Option<&'static Entities> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn heartbeat_needs_only_a_model_and_nonzero_serial() {
        let q = Request {
            op: RENEW,
            serial: 33,
            model: STOCK,
            ..Default::default()
        };
        assert!(q.valid());
        assert!(!Request { serial: 0, ..q }.valid());
        for model in [0, 1, u64::MAX] {
            assert!(!Request { model, ..q }.valid());
        }
    }
    #[test]
    fn constrain_object_identity_and_pose() {
        assert_eq!(custom(), 0xa10b030584397445);
        assert_eq!(
            crate::hash::murmur3_x64_64_ci("prop_am_crate_wood_01a"),
            STOCK
        );
        let q = Request {
            op: CREATE,
            model: STOCK,
            point: Vec3::new(1., 2., 3.),
            ..Default::default()
        };
        assert!(q.valid());
        for bad in [
            Request { model: 1, ..q },
            Request { serial: 2, ..q },
            Request {
                heading: f32::NAN,
                ..q
            },
            Request { op: TRANSFORM, ..q },
            Request { op: DELETE, ..q },
            Request {
                point: Vec3::ZERO,
                ..q
            },
        ] {
            assert!(!bad.valid());
        }
    }
}
