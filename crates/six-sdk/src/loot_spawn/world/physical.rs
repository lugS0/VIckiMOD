//! Temporary validation objects. The manifest belongs to a single spawn.
//! Object presence, a native inventory and credited items are separate facts.
use crate::{
    loot::{FILLABLE_BAG, WEED},
    loot_spawn::{Form, Plan, trial::ITEMS},
    math::Vec3,
};

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Manifest {
    pub model_item: u32,
    /// Unit counts in trial::ITEMS order. Bound to the object serial.
    pub counts: [u32; 6],
}
impl Manifest {
    pub fn from_plan(plan: &Plan) -> Option<Self> {
        let mut m = Self::default();
        for row in plan.items() {
            let i = ITEMS.iter().position(|(id, _)| *id == row.item)?;
            m.counts[i] = m.counts[i].checked_add(u32::try_from(row.count).ok()?)?;
        }
        m.model_item = match plan.form() {
            Form::FilledBag => FILLABLE_BAG,
            Form::Prop => plan.items().first()?.item,
            _ => return None,
        };
        m.valid().then_some(m)
    }
    pub fn valid(self) -> bool {
        let total = self.counts.iter().copied().map(u64::from).sum::<u64>();
        match self.model_item {
            FILLABLE_BAG => (1..=12).contains(&total),
            WEED => total == 1 && self.counts[0] == 1,
            0x0e75d177 => total == 1 && self.counts[1] == 1,
            _ => false,
        }
    }
}
#[repr(C)]
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    pub serial: u64,
    pub manifest: Manifest,
    pub status: u32,
    /// True only on a recent owner-thread observation.
    pub present: bool,
    /// Diagnostic result for the pickup object's native inventory.
    pub binding: u32,
    /// The owner removed the observed object for this explicit collection.
    pub consumed: bool,
    /// Last verified native contents for this serial. Check present before use.
    pub bound: bool,
}
#[repr(C)]
pub struct ApiV1 {
    pub size: u32,
    pub version: u32,
    pub spawn: extern "system" fn(Manifest, Vec3) -> u64,
    pub read: extern "system" fn() -> Snapshot,
    pub remove: extern "system" fn(u64, bool) -> bool,
}
#[cfg(windows)]
pub fn resolve() -> Option<&'static ApiV1> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: only the named, versioned export of the resident Core.
    let api = unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return None;
        }
        let p = GetProcAddress(m, c"six_core_physical_loot_v1".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const ApiV1,
        >(p);
        get().as_ref()?
    };
    (api.version == 1 && api.size as usize >= size_of::<ApiV1>()).then_some(api)
}
#[cfg(not(windows))]
pub fn resolve() -> Option<&'static ApiV1> {
    None
}

/// Optional whole-object transfer in the managed validation profile.
/// The ownership transition is separate from loose-item collection.
pub const OFFERED: u32 = 1;
/// The game may pick up the object through ordinary player interaction.
pub const RELEASED: u32 = 2;
/// Only reported after matching the carried inventory and equipment stacks.
pub const EQUIPPED: u32 = 3;
pub const DECLINED: u32 = 4;
/// Ownership is uncertain. Never retry, delete or grant contents.
pub const AMBIGUOUS: u32 = 5;
/// A native carry task is in flight. This is not proof of collection.
pub const TASK_SENT: u32 = 6;

/// Request one whole-bag handoff. A successful return only queues it.
pub fn handoff(serial: u64) -> bool {
    serial != 0 && transfer(serial, true) == OFFERED
}

/// Zero means unavailable or an unknown serial. Querying never queues work.
pub fn handoff_status(serial: u64) -> u32 {
    if serial == 0 {
        0
    } else {
        transfer(serial, false)
    }
}

/// Return the verified container ID only while this exact Playground
/// bag remains equipped by the same actor, alone, with all contents intact.
#[cfg(windows)]
pub fn equipped_demo(serial: u64, actor: u32) -> Option<u32> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: Optional named read-only extension of the resident Core.
    let id = unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return None;
        }
        let p = GetProcAddress(m, c"six_core_physical_equipped_v1".as_ptr().cast())?;
        let check = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(u64, u32) -> u32,
        >(p);
        check(serial, actor)
    };
    (!matches!(id, 0 | u32::MAX)).then_some(id)
}
#[cfg(not(windows))]
pub fn equipped_demo(_: u64, _: u32) -> Option<u32> {
    None
}

#[cfg(windows)]
fn transfer(serial: u64, request: bool) -> u32 {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: optional versioned function in resident Core. Preserve ApiV1 layout.
    unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return 0;
        }
        let Some(p) = GetProcAddress(m, c"six_core_physical_handoff_v1".as_ptr().cast()) else {
            return 0;
        };
        let invoke = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(u64, bool) -> u32,
        >(p);
        invoke(serial, request)
    }
}
#[cfg(not(windows))]
fn transfer(_: u64, _: bool) -> u32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loot::Stack;
    #[test]
    fn physical_plans_limit_total_and_preserve_stack_identity() {
        let p = Vec3::new(1., 2., 3.);
        let plan = Plan::filled(
            p,
            &[
                Stack {
                    item: WEED,
                    count: 3,
                },
                Stack {
                    item: ITEMS[1].0,
                    count: 2,
                },
            ],
        )
        .unwrap();
        let m = Manifest::from_plan(&plan).unwrap();
        assert_eq!(m.counts, [3, 2, 0, 0, 0, 0]);
        assert!(
            !Manifest {
                counts: [u32::MAX; 6],
                ..m
            }
            .valid()
        );
        assert!(
            !Manifest {
                counts: [0; 6],
                ..m
            }
            .valid()
        );
        assert!(
            !Manifest {
                model_item: WEED,
                ..m
            }
            .valid()
        );
        assert!(
            !Manifest {
                model_item: 0x7C407083,
                counts: [1, 0, 0, 0, 0, 0]
            }
            .valid()
        );
        assert!(
            Manifest::from_plan(&Plan::prop(p, WEED).unwrap())
                .unwrap()
                .valid()
        );
    }
}
