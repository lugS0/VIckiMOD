//! Fixed managed gestures and screen-space focus for tracked validation targets.
use super::*;
#[cfg(windows)]
fn service(name: &std::ffi::CStr, core: bool) -> Option<unsafe extern "system" fn() -> isize> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let dll: Vec<_> = "vickimod_core.dll\0".encode_utf16().collect();
    // SAFETY: Both modules stay loaded during the plugin callback.
    unsafe {
        let module = GetModuleHandleW(if core { dll.as_ptr() } else { std::ptr::null() });
        if module.is_null() {
            return None;
        }
        GetProcAddress(module, name.as_ptr().cast())
    }
}

#[cfg(windows)]
pub(super) fn vehicle(tag: u64, id: u32, remove: bool, point: &mut Vec3) -> u32 {
    let Some(f) = service(c"vickimod_core_playground_vehicle_v1", true) else {
        return 0;
    };
    // SAFETY: Core copies the vector during this call, using the named v1 ABI.
    unsafe {
        std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(u64, u32, bool, *mut Vec3) -> u32,
        >(f)(tag, id, remove, point)
    }
}
#[cfg(not(windows))]
pub(super) fn vehicle(_: u64, _: u32, _: bool, _: &mut Vec3) -> u32 {
    0
}
#[cfg(windows)]
pub(super) fn gesture(op: u32) -> Option<u32> {
    let f = service(c"vicki_playground_gesture_v1", false)?;
    // SAFETY: Matching versioned validation host export.
    let v = unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(u32) -> u32>(
            f,
        )(op)
    };
    (v != u32::MAX).then_some(v)
}
#[cfg(not(windows))]
pub(super) fn gesture(_: u32) -> Option<u32> {
    None
}
pub(super) fn tap(op: u32) -> &'static str {
    if gesture(op).is_some_and(|n| n > 0) {
        "Gesture queued"
    } else {
        "Gesture unavailable"
    }
}
#[cfg(windows)]
fn project(target: Vec3) -> Option<Vec3> {
    let f = service(c"vickimod_core_playground_project_v1", true)?;
    // SAFETY: v1 passes and returns repr(C) points by value.
    Some(unsafe {
        std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(Vec3) -> Vec3,
        >(f)(target)
    })
}
#[cfg(not(windows))]
fn project(_: Vec3) -> Option<Vec3> {
    None
}

#[derive(Default)]
pub(super) struct Focus {
    serial: u32,
    target: Option<Vec3>,
    start: Option<Instant>,
    next: Option<Instant>,
    pulses: u8,
    screen: Option<Vec3>,
    result: &'static str,
}
fn direction(p: Vec3) -> u32 {
    if p.z < 0. || p.x > 0.73 {
        2
    } else if p.x < 0.27 {
        1
    } else if p.y > 0.78 {
        4
    } else if p.y < 0.22 {
        3
    } else {
        0
    }
}
impl Focus {
    pub fn evidence(&self) -> Value {
        json!({"serial":self.serial,"target":self.target,"screen":self.screen,"pulses":self.pulses,"result":self.result})
    }
    pub fn active(&self) -> bool {
        self.start.is_some()
    }
    fn begin(&mut self, target: Vec3) -> &'static str {
        if self.active() || project(target).is_none() {
            return "No validation projection";
        }
        *self = Self {
            serial: self.serial + 1,
            target: Some(target),
            start: Some(Instant::now()),
            result: "seeking",
            ..Self::default()
        };
        "Focus queued"
    }
    pub fn tick(&mut self, eligible: bool, now: Instant) -> bool {
        let (Some(start), Some(target)) = (self.start, self.target) else {
            return false;
        };
        if !eligible || start.elapsed() > Duration::from_secs(13) {
            self.result = "interrupted";
        } else if self.next.is_some_and(|at| at > now) {
            return false;
        } else if let Some(screen) = project(target) {
            if screen.z == 0. {
                return false;
            }
            self.screen = Some(screen);
            let step = direction(screen);
            if step == 0 {
                self.result = "framed"
            } else if self.pulses < 19 && look::pulse(step).is_some_and(|v| v > 0) {
                self.pulses += 1;
                self.next = Some(now + Duration::from_millis(620));
                return true;
            } else {
                self.result = "unresolved"
            }
        } else {
            self.result = "unavailable"
        }
        self.start = None;
        true
    }
}
impl Play {
    pub(super) fn focus_object(&mut self, f: Frame) -> &'static str {
        let pos = |v: Value| serde_json::from_value::<Vec3>(v["position"].clone()).ok();
        let physical = self.sites.physical_evidence(self.automation);
        let target = if physical["stage"] == "present" {
            pos(physical)
        } else {
            self.objects
                .target()
                .or_else(|| self.placements.target(f.position))
                .or_else(|| pos(self.props.evidence()))
                .or_else(|| self.station.as_ref().map(|m| m.position))
                .or_else(|| self.demo.target())
                .or_else(|| self.sites.destination(travel::Destination::LootPlan, f))
        };
        match target.filter(|t| t.distance(f.position) <= 30.) {
            Some(p) => self.focus.begin(p),
            None => "No nearby target",
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_requires_projection_in_frame() {
        assert_eq!(direction(Vec3::new(-1., -1., -1.)), 2);
        assert_eq!(direction(Vec3::new(0.4, 0.9, 1.)), 4);
        assert_eq!(direction(Vec3::new(0.4, 0.5, 1.)), 0);
        assert_eq!(direction(Vec3::new(0.1, 0.5, 1.)), 1);
    }
}
