//! Read-only validation evidence. Script requests are candidates, not
//! guaranteed live objects. No entity identifiers are exposed.
use crate::math::Vec3;

pub const MAX_ROWS: usize = 8;
pub const CARRIED_OBJECT: u32 = 1;
pub const CARRIED_OTHER: u32 = 2;
pub const PICKUP_REQUEST: u32 = 3;
pub const OBJECT_REQUEST: u32 = 4;
pub const PREVIEW: u32 = 5;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Entry {
    pub kind: u32,
    pub age_ms: u32,
    pub model: u64,
    pub position: Vec3,
    pub definition: u32,
    pub has_inventory: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Snapshot {
    pub valid: u32,
    pub count: u32,
    pub rows: [Entry; MAX_ROWS],
}

#[derive(Debug, serde::Serialize)]
pub struct Row {
    pub source: &'static str,
    pub age_ms: u32,
    pub model: Option<String>,
    pub position: Option<Vec3>,
    pub distance_m: Option<f32>,
    pub definition: Option<u32>,
    pub carried_by: Option<u32>,
    pub has_inventory: bool,
    pub present: Option<bool>,
}

pub fn valid(p: Vec3) -> bool {
    p != Vec3::ZERO && p.x.abs() < 50000. && p.y.abs() < 50000. && p.z.abs() < 5000.
}

impl Snapshot {
    fn decode(&self, player: Vec3, actor: u32) -> Option<Vec<Row>> {
        if self.valid != 1 || actor > 1 || !valid(player) {
            return None;
        }
        let entries = self.rows.get(..self.count as usize)?;
        entries
            .iter()
            .map(|r| {
                let source = match r.kind {
                    CARRIED_OBJECT => "carried_object",
                    CARRIED_OTHER => "carried_other",
                    PICKUP_REQUEST => "pickup_request",
                    OBJECT_REQUEST => "object_request",
                    PREVIEW => "preview",
                    _ => return None,
                };
                let carried = matches!(r.kind, CARRIED_OBJECT | CARRIED_OTHER);
                let position = valid(r.position).then_some(r.position);
                if !carried && position.is_none() {
                    return None;
                }
                Some(Row {
                    source,
                    age_ms: r.age_ms,
                    position,
                    model: (!matches!(r.model, 0 | u64::MAX)).then(|| format!("{:016X}", r.model)),
                    distance_m: position.map(|p| p.distance(player)),
                    definition: (r.definition != 0).then_some(r.definition),
                    carried_by: carried.then_some(actor),
                    has_inventory: r.has_inventory == 1,
                    present: (carried || r.kind == PREVIEW).then_some(true),
                })
            })
            .collect()
    }
}

/// The latest sample for the same actor. An empty list means no recent
/// evidence in range. None means the sample is unavailable or stale.
#[cfg(windows)]
pub fn observe(player: Vec3, actor: u32) -> Option<Vec<Row>> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "vickimod_core.dll\0".encode_utf16().collect();
    // SAFETY: Versioned export on resident Core returns a bounded value copy.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        let sym = GetProcAddress(module, c"vickimod_core_nearby_v1".as_ptr().cast())?;
        let read = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(Vec3, u32) -> Snapshot,
        >(sym);
        read(player, actor).decode(player, actor)
    }
}
#[cfg(not(windows))]
pub fn observe(_: Vec3, _: u32) -> Option<Vec<Row>> {
    None
}

/// Current gameplay director position in the managed validation profile.
#[cfg(windows)]
pub fn camera() -> Option<Vec3> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "vickimod_core.dll\0".encode_utf16().collect();
    // SAFETY: Resident Core export returning only three copied floats.
    unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return None;
        }
        let sym = GetProcAddress(m, c"vickimod_core_playground_camera_v1".as_ptr().cast())?;
        let read = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> Vec3,
        >(sym);
        let p = read();
        valid(p).then_some(p)
    }
}
#[cfg(not(windows))]
pub fn camera() -> Option<Vec3> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn candidates_are_distinct_from_confirmed_objects() {
        let p = Vec3::new(1., 2., 3.);
        let mut s = Snapshot {
            valid: 1,
            count: 3,
            ..Default::default()
        };
        s.rows[0] = Entry {
            kind: CARRIED_OBJECT,
            model: 0xcc8b2ec5037e818d,
            has_inventory: 1,
            ..Entry::default()
        };
        s.rows[1] = Entry {
            kind: PICKUP_REQUEST,
            position: p + Vec3::new(3., 4., 0.),
            definition: 123,
            ..Entry::default()
        };
        s.rows[2] = Entry {
            kind: PREVIEW,
            position: p,
            ..Entry::default()
        };
        let rows = s.decode(p, 1).unwrap();
        assert_eq!(rows[0].model.as_deref(), Some("CC8B2EC5037E818D"));
        assert_eq!(rows[0].distance_m, None);
        assert_eq!(rows[0].carried_by, Some(1));
        assert_eq!(rows[1].distance_m, Some(5.));
        assert_eq!(rows[1].present, None);
        assert_eq!(rows[2].present, Some(true));
        assert!(s.decode(p, 2).is_none());
        s.rows[1].position.z = f32::NAN;
        assert!(s.decode(p, 1).is_none());
        s.count = 99;
        assert!(s.decode(p, 1).is_none());
    }
}
