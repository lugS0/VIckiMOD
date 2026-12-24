//! Optional services from VIcki. Keep the pinned dependency usable with older hosts.
use serde::Serialize;
use std::{ffi::c_void, sync::OnceLock};
use vicki_mod_api::{HostV1, OK};

#[derive(Default, Clone, Copy, Serialize)]
#[repr(C)]
pub struct Clock {
    pub size: u32,
    pub flags: u32,
    pub sequence: u64,
    pub age_ms: u64,
    pub interval_us: u64,
}
#[repr(C)]
struct Service {
    size: u32,
    version: u32,
    read: unsafe extern "system" fn(*mut c_void, *mut Clock, u32) -> i32,
}
pub struct Observer {
    service: &'static Service,
    context: usize,
}
impl Observer {
    pub fn connect(host: &'static HostV1) -> Option<Self> {
        let mut p = std::ptr::null();
        let name = b"game_state";
        // SAFETY: the versioned process-lifetime table is checked before use.
        let status = unsafe {
            (host.query)(
                host.context,
                name.as_ptr(),
                name.len(),
                1,
                size_of::<Service>() as u32,
                &mut p,
            )
        };
        if status != OK || p.is_null() {
            return None;
        }
        let service = unsafe { &*p.cast::<Service>() };
        (service.size >= size_of::<Service>() as u32 && service.version == 1).then_some(Self {
            context: host.context as usize,
            service,
        })
    }
    pub fn read(&self) -> Option<Clock> {
        let mut c = Clock::default();
        let ok = unsafe {
            (self.service.read)(
                self.context as *mut c_void,
                &mut c,
                size_of::<Clock>() as u32,
            )
        };
        (ok == OK && c.size == size_of::<Clock>() as u32 && c.flags & 1 != 0 && c.sequence != 0)
            .then_some(c)
    }
}

type Emit = unsafe extern "system" fn(*mut c_void, *const u8, usize, *const u8, usize) -> bool;
type Read = unsafe extern "system" fn(u32, *mut u8, usize) -> usize;
static READ: OnceLock<Read> = OnceLock::new();
const KEY: &[u8] = b"MOD_VICKIMOD_PLAYGROUND";
const TEXT: &str = "VIckiMOD Playground online";
pub fn label() -> Option<&'static str> {
    let mut buf = [0; 64];
    let n = unsafe { READ.get()?(0x20B8C4EE, buf.as_mut_ptr(), buf.len()) };
    (buf.get(..n) == Some(TEXT.as_bytes())).then_some(TEXT)
}
pub fn case_label() -> bool {
    let mut buf = [0; 64];
    let n = unsafe {
        READ.get().map_or(0, |f| {
            f(
                vickimod_sdk::hash::joaat_ci("MOD_VICKIMOD_SAMPLE_CASE"),
                buf.as_mut_ptr(),
                buf.len(),
            )
        })
    };
    buf.get(..n) == Some(b"Sample case")
}
/// # Safety
/// VIcki supplies the collector and a process-lifetime read callback.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_labels_v1(ctx: *mut c_void, emit: Emit, read: Read) -> bool {
    if crate::bridge::profile().is_none() {
        return true;
    }
    if !unsafe { emit(ctx, KEY.as_ptr(), KEY.len(), TEXT.as_ptr(), TEXT.len()) } {
        return false;
    }
    if crate::sites::enabled() {
        let name = b"MOD_VICKIMOD_SAMPLE_CASE";
        let text = b"Sample case";
        if !unsafe { emit(ctx, name.as_ptr(), name.len(), text.as_ptr(), text.len()) } {
            return false;
        }
    }
    let _ = READ.set(read);
    true
}
