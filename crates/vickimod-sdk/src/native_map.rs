//! Persistent native area highlights. Requests are copied into VIckiMOD Core.
//! No pointers into plugin storage survive the call.
use crate::{catalog::InteriorProfile, hash::joaat_ci, math::Vec3};
use serde::Deserialize;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

pub const MAX_VERTICES: usize = 32;

/// Native map presets with game-defined colors.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum AreaStyle {
    Compound = 0x50A1_2A3A,
    Jewelry = 0xDE6E_2C29,
    /// Child of BLIP_STYLE_AREA with its own COLOR_BLUE fill.
    BuildingBlue = 0x15EA_34C9,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[repr(u32)]
pub enum AreaStatus {
    Unavailable = 0,
    Queued = 1,
    Created = 2,
    Failed = 3,
    Conflict = 4,
    Full = 5,
    Invalid = 6,
    Hidden = 7,
}

/// Extra coverage in metres for map surfaces outside the occupied rooms.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AreaPadding {
    pub walls: f32,
    pub below: f32,
    pub above: f32,
}

/// Fixed-size value for the optional vickimod_core_map_area_v1 export.
/// Only integers and floats cross the ABI, including for the style.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapArea {
    id: u32,
    style: u32,
    bottom: f32,
    height: f32,
    count: u32,
    points: [[f32; 2]; MAX_VERTICES],
}

fn cross(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f64 {
    let [ax, ay] = a.map(f64::from);
    let [bx, by] = b.map(f64::from);
    let [cx, cy] = c.map(f64::from);
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

impl MapArea {
    /// Build a counterclockwise convex footprint from world XY points.
    /// The same channel and key identify one area per launch.
    pub fn footprint(
        channel: u32,
        key: u32,
        style: AreaStyle,
        xy: &[[f32; 2]],
        bottom: f32,
        height: f32,
    ) -> Option<Self> {
        if channel == 0 || xy.iter().flatten().any(|c| !c.is_finite()) {
            return None;
        }
        let mut sorted = xy.to_vec();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        sorted.dedup();
        // Monotone chain. Discard collinear intermediate corners.
        let mut hull = Vec::new();
        for _ in 0..2 {
            let start = hull.len();
            for &point in &sorted {
                while hull.len() >= start + 2
                    && cross(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0.0
                {
                    hull.pop();
                }
                hull.push(point);
            }
            hull.pop();
            sorted.reverse();
        }
        if !(3..=MAX_VERTICES).contains(&hull.len()) {
            return None;
        }
        let mut area = Self {
            id: joaat_ci(&format!("vickimod_area_{channel}_{key}")),
            style: style as u32,
            bottom,
            height,
            count: hull.len() as u32,
            points: [[0.0; 2]; MAX_VERTICES],
        };
        area.points[..hull.len()].copy_from_slice(&hull);
        area.valid().then_some(area)
    }

    /// Include every non-limbo room, spanning all floors. Visual only.
    pub fn for_interior(channel: u32, profile: &InteriorProfile, style: AreaStyle) -> Option<Self> {
        Self::for_interior_padded(channel, profile, style, AreaPadding::default())
    }

    /// Expand along the building axes before taking the hull, keeping the
    /// catalog and the gameplay room tests independent of the visual volume.
    pub fn for_interior_padded(
        channel: u32,
        profile: &InteriorProfile,
        style: AreaStyle,
        padding: AreaPadding,
    ) -> Option<Self> {
        let AreaPadding {
            walls,
            below,
            above,
        } = padding;
        if [walls, below, above]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.0)
        {
            return None;
        }
        let tr = profile.transform;
        if !(tr.scale_xy > 0.0 && tr.scale_z > 0.0) {
            return None;
        }
        let (mut bottom, mut top) = (f32::INFINITY, f32::NEG_INFINITY);
        let mut xy = Vec::new();
        for room in profile
            .rooms
            .iter()
            .filter(|r| !matches!(r.name_hash, 0 | 0xE69E_4C84))
        {
            let b = room.local_aabb;
            if !(b.min.x < b.max.x && b.min.y < b.max.y && b.min.z < b.max.z) {
                continue;
            }
            for x in [b.min.x * tr.scale_xy - walls, b.max.x * tr.scale_xy + walls] {
                for y in [b.min.y * tr.scale_xy - walls, b.max.y * tr.scale_xy + walls] {
                    for z in [b.min.z * tr.scale_z - below, b.max.z * tr.scale_z + above] {
                        let local = Vec3::new(x, y, z);
                        let p = tr.pos + tr.rot.conjugate().rotate_vec3(local);
                        if !p.z.is_finite() {
                            return None;
                        }
                        xy.push([p.x, p.y]);
                        bottom = bottom.min(p.z);
                        top = top.max(p.z);
                    }
                }
            }
        }
        Self::footprint(
            channel,
            profile.placement_id,
            style,
            &xy,
            bottom,
            top - bottom,
        )
    }

    pub fn id(&self) -> u32 {
        self.id
    }
    pub fn style_hash(&self) -> u32 {
        self.style
    }
    pub fn bottom(&self) -> f32 {
        self.bottom
    }
    pub fn height(&self) -> f32 {
        self.height
    }
    pub fn points(&self) -> &[[f32; 2]] {
        &self.points[..(self.count as usize).min(MAX_VERTICES)]
    }

    /// Recheck untrusted ABI inputs, including winding and self-intersections.
    pub fn valid(&self) -> bool {
        let points = self.points();
        let styles = [
            AreaStyle::Compound as u32,
            AreaStyle::Jewelry as u32,
            AreaStyle::BuildingBlue as u32,
        ];
        !matches!(self.id, 0 | u32::MAX)
            && styles.contains(&self.style)
            && (3..=MAX_VERTICES).contains(&(self.count as usize))
            && self.height > 0.0
            && self.bottom.abs() < 50_000.0
            && (self.bottom + self.height).abs() < 50_000.0
            && points.iter().flatten().all(|c| c.abs() < 50_000.0)
            && points.iter().enumerate().all(|(i, &a)| {
                let j = (i + 1) % points.len();
                points
                    .iter()
                    .enumerate()
                    .all(|(k, &c)| k == i || k == j || cross(a, points[j], c) > 0.0)
            })
    }

    /// Show the area, or return the current status for an identical request.
    #[must_use]
    pub fn show(&self) -> AreaStatus {
        self.submit()
    }

    /// Withdraw the marker. The game retains its reusable polygon.
    #[must_use]
    pub fn hide(&self) -> AreaStatus {
        self.control(None)
    }

    /// Compare and replace the current descriptor. On acceptance, retain
    /// the new value for subsequent updates. Repeating the update is safe.
    #[must_use]
    pub fn replace(&self, next: &Self) -> AreaStatus {
        if next.id != self.id {
            return AreaStatus::Conflict;
        }
        self.control(Some(next))
    }

    pub fn with_style(mut self, style: AreaStyle) -> Self {
        self.style = style as u32;
        self
    }

    fn control(&self, next: Option<&Self>) -> AreaStatus {
        type Control = unsafe extern "system" fn(*const MapArea, *const MapArea) -> u32;
        let name: Vec<u16> = "vickimod_core.dll\0".encode_utf16().collect();
        let core = unsafe { GetModuleHandleW(name.as_ptr()) };
        if core.is_null() {
            return AreaStatus::Unavailable;
        }
        let Some(sym) =
            (unsafe { GetProcAddress(core, c"vickimod_core_update_map_area_v1".as_ptr().cast()) })
        else {
            return AreaStatus::Unavailable;
        };
        // SAFETY: this export copies both descriptors synchronously.
        let control =
            unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, Control>(sym) };
        AreaStatus::from_raw(unsafe {
            control(self, next.map_or(std::ptr::null(), std::ptr::from_ref))
        })
    }

    /// Idempotent creation through the original versioned export.
    #[must_use]
    pub fn submit(&self) -> AreaStatus {
        type Submit = unsafe extern "system" fn(*const MapArea) -> u32;
        let name: Vec<u16> = "vickimod_core.dll\0".encode_utf16().collect();
        let core = unsafe { GetModuleHandleW(name.as_ptr()) };
        if core.is_null() {
            return AreaStatus::Unavailable;
        }
        let Some(sym) =
            (unsafe { GetProcAddress(core, c"vickimod_core_map_area_v1".as_ptr().cast()) })
        else {
            return AreaStatus::Unavailable;
        };
        // SAFETY: the versioned export copies the fixed C layout synchronously.
        let submit =
            unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, Submit>(sym) };
        AreaStatus::from_raw(unsafe { submit(self) })
    }
}

impl AreaStatus {
    fn from_raw(value: u32) -> Self {
        match value {
            1 => AreaStatus::Queued,
            2 => AreaStatus::Created,
            3 => AreaStatus::Failed,
            4 => AreaStatus::Conflict,
            5 => AreaStatus::Full,
            6 => AreaStatus::Invalid,
            7 => AreaStatus::Hidden,
            _ => AreaStatus::Unavailable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn descriptor_size_and_invalid_inputs() {
        assert_eq!(size_of::<MapArea>(), 20 + MAX_VERTICES * 8);
        let triangle = [[0., 0.], [2., 0.], [1., 1.]];
        let make = |xy: &[[f32; 2]], h| MapArea::footprint(1, 4, AreaStyle::Jewelry, xy, 2., h);
        assert!(make(&triangle, f32::NAN).is_none());
        assert!(make(&triangle, 0.).is_none());
        let circle: Vec<_> = (0..=MAX_VERTICES)
            .map(|i| {
                let angle = i as f32 * std::f32::consts::TAU / (MAX_VERTICES + 1) as f32;
                [angle.cos(), angle.sin()]
            })
            .collect();
        assert!(make(&circle, 1.).is_none());
        let mut area = make(&triangle, 1.).unwrap();
        area.style = 0;
        assert!(!area.valid());
    }

    #[test]
    fn hull_is_stable_and_namespaced() {
        let make = |channel, xy: &[[f32; 2]]| {
            MapArea::footprint(channel, 5, AreaStyle::Compound, xy, 2., 4.)
        };
        let square = [[0., 0.], [2., 0.], [2., 2.], [0., 2.]];
        let mut area = make(1, &square).unwrap();
        assert_eq!(area.points(), square);
        assert_eq!(
            make(
                1,
                &[
                    square[2],
                    square[1],
                    square[0],
                    square[3],
                    [1., 1.],
                    [1., 0.],
                    square[1]
                ]
            ),
            Some(area)
        );
        assert_ne!(make(2, &square).unwrap().id(), area.id());
        assert!(make(1, &[[0., 0.], [1., 1.], [2., 2.]]).is_none());
        assert!(make(1, &[[f32::NAN, 0.], [1., 1.], [1., 2.]]).is_none());
        area.points.swap(1, 2);
        assert!(!area.valid());
        area.count = u32::MAX;
        assert!(!area.valid());
    }
}
