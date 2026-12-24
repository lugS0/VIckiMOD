use super::*;

#[cfg(windows)]
fn probe(
    request: bool,
    id: u64,
    points: &mut [Vec3; 2],
    normals: &mut [Vec3; 2],
    count: usize,
) -> u32 {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "vickimod_core.dll\0".encode_utf16().collect();
    // SAFETY: Core stays resident throughout the callback. The v1 extension
    // copies at most two complete points and normals during this call.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return 0;
        }
        let Some(sym) = GetProcAddress(
            module,
            c"vickimod_core_playground_ground_v1".as_ptr().cast(),
        ) else {
            return 0;
        };
        std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(bool, u64, *mut Vec3, *mut Vec3, u32) -> u32,
        >(sym)(
            request,
            id,
            points.as_mut_ptr(),
            normals.as_mut_ptr(),
            count as u32,
        )
    }
}

#[cfg(not(windows))]
fn probe(_: bool, _: u64, _: &mut [Vec3; 2], _: &mut [Vec3; 2], _: usize) -> u32 {
    0
}

pub(super) struct Layout {
    points: [Vec3; 2],
    normals: [Vec3; 2],
    heading: f32,
    count: usize,
    pub(super) objects: Vec<Instance>,
    pub(super) status: &'static str,
}
impl Layout {
    pub(super) fn request(center: Vec3, heading: f32, count: usize, id: u64) -> Self {
        let (s, c) = heading.to_radians().sin_cos();
        let offset = Vec3::new(c, s, 0.).scale(if count == 2 { 1.04 } else { 0. });
        let mut points = [center - offset, center + offset];
        let mut normals = [Vec3::new(0., 0., 1.); 2];
        let status = if probe(true, id, &mut points, &mut normals, count) == 1 {
            "probing"
        } else {
            "estimated"
        };
        Self {
            points,
            normals,
            heading,
            count,
            objects: Vec::new(),
            status,
        }
    }
    pub(super) fn resolve(&mut self, id: u64) -> bool {
        if self.status == "probing" {
            match probe(false, id, &mut self.points, &mut self.normals, self.count) {
                1 => return false,
                2 => self.status = "native",
                // The scene remains visual only. Never infer physics from a miss.
                _ => self.status = "estimated",
            }
        }
        self.objects = (0..self.count)
            .map(|i| {
                let yaw = self.heading + if i == 0 { 16. } else { -14. };
                Instance::on_surface(self.points[i], yaw, self.normals[i])
            })
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default();
        true
    }
    pub(super) fn nearest(&self, point: Vec3) -> Option<(usize, f32)> {
        // The on-foot frame is the pelvis, about 1.03 m above the surface.
        // Test the lower body so a player's origin above the lid still overlaps.
        let point = point - Vec3::new(0., 0., 0.5);
        self.objects
            .iter()
            .enumerate()
            .filter_map(|(i, item)| Some((i, item.distance_to_box(point, 0.68, 0.488, 0.93)?)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }
    pub(super) fn evidence(&self) -> Vec<Value> {
        self.objects
            .iter()
            .enumerate()
            .map(|(i, m)| {
                json!({
                  "index":i, "position":m.origin(), "normal":m.normal(),
                  "heading":(self.heading+if i==0 {16.}else{-14.}).rem_euclid(360.),
                  "binding":"oriented_box", "physics":false
                })
            })
            .collect()
    }
}
