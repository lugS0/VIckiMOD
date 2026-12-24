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
impl Request {
    pub fn valid(self) -> bool {
        if self.op == DELETE {
            return self.serial != 0;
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
#[cfg(windows)]
pub fn resolve() -> Option<&'static Service> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let dll: Vec<u16> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: Core remains loaded throughout plugin callbacks. The optional
    // endpoint has a fixed signature, and returns a process-lifetime table.
    unsafe {
        let module = GetModuleHandleW(dll.as_ptr());
        if module.is_null() {
            return None;
        }
        let f = GetProcAddress(module, c"six_core_objects_v1".as_ptr().cast())?;
        let t = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            extern "system" fn() -> *const Service,
        >(f)()
        .as_ref()?;
        (t.size == size_of::<Service>() as u32 && t.version == 1).then_some(t)
    }
}
#[cfg(not(windows))]
pub fn resolve() -> Option<&'static Service> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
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
