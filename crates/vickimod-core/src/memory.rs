//! Safe `VirtualQuery`/`ReadProcessMemory` image discovery and atomic
//! executable trampoline detours with RIP-relative relocation and rollback.

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::System::Diagnostics::Debug::{FlushInstructionCache, ReadProcessMemory};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_FREE, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ,
    PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree, VirtualProtect, VirtualQuery,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

const MIN_TITLE_IMAGE_SIZE: usize = 64 * 1024 * 1024;
const REACH: usize = 0x6000_0000;
const PAGE_SIZE: usize = 0x1000;
const JUMP_ABS: [u8; 6] = [0xFF, 0x25, 0, 0, 0, 0];
const JUMP_ABS_LEN: usize = 14;
const MAX_DISPLACED: usize = 19;

pub fn peek_bytes(addr: usize, len: usize) -> Option<Vec<u8>> {
    if addr == 0 || len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len];
    let mut got = 0usize;
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            addr as *const c_void,
            buf.as_mut_ptr().cast(),
            len,
            &mut got,
        )
    };
    (ok != 0 && got == len).then_some(buf)
}

pub fn peek_val<T: Copy>(addr: usize) -> Option<T> {
    if addr == 0 {
        return None;
    }
    let len = size_of::<T>();
    if len == 0 {
        return None;
    }
    let mut uninit = std::mem::MaybeUninit::<T>::uninit();
    let mut got = 0usize;
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            addr as *const c_void,
            uninit.as_mut_ptr().cast(),
            len,
            &mut got,
        )
    };
    (ok != 0 && got == len).then(|| unsafe { uninit.assume_init() })
}

/// Reads `T` directly from a validated mapped title image without kernel syscalls.
///
/// # Safety
/// `base..base + image_size` must be readable mapped memory for the active process.
pub unsafe fn read_in_image<T: Copy>(base: usize, image_size: usize, rva: usize) -> Option<T> {
    let sz = size_of::<T>();
    if base == 0 || sz == 0 || !rva.checked_add(sz).is_some_and(|end| end <= image_size) {
        return None;
    }
    Some(unsafe { std::ptr::read_unaligned((base + rva) as *const T) })
}

fn image_pe_size(base: usize) -> Option<usize> {
    let mz = peek_bytes(base, 0x40)?;
    if &mz[0..2] != b"MZ" {
        return None;
    }
    let e_lfanew = u32::from_le_bytes(mz[0x3C..0x40].try_into().ok()?) as usize;
    if e_lfanew >= 0x2000 {
        return None;
    }
    let pe = peek_bytes(base + e_lfanew, 0x58)?;
    if &pe[0..4] != b"PE\0\0" {
        return None;
    }
    let size_of_image = u32::from_le_bytes(pe[0x50..0x54].try_into().ok()?) as usize;
    if size_of_image < MIN_TITLE_IMAGE_SIZE {
        return None;
    }
    Some(size_of_image)
}

fn validate_title_pe(base: usize) -> Option<usize> {
    let size_of_image = image_pe_size(base)?;
    if size_of_image > crate::title_v1021::RVA_SAVE_CLOCK + 16 {
        let sig = peek_bytes(
            base + crate::title_v1021::RVA_SAVE_CLOCK,
            crate::title_v1021::ENTRY_SAVE_CLOCK.len(),
        )?;
        if sig.as_slice() != crate::title_v1021::ENTRY_SAVE_CLOCK {
            return None;
        }
    }
    Some(size_of_image)
}

fn prepared_title_base() -> usize {
    const TITLE_IMG_W: &[u16] = &[
        b'l' as u16,
        b'a' as u16,
        b'r' as u16,
        b'p' as u16,
        b'-' as u16,
        b'i' as u16,
        b'm' as u16,
        b'a' as u16,
        b'g' as u16,
        b'e' as u16,
        b'-' as u16,
        b'b' as u16,
        b'9' as u16,
        b'9' as u16,
        b'f' as u16,
        b'8' as u16,
        b'7' as u16,
        b'6' as u16,
        b'b' as u16,
        b'7' as u16,
        b'4' as u16,
        b'd' as u16,
        b'4' as u16,
        b'a' as u16,
        b'7' as u16,
        b'7' as u16,
        b'f' as u16,
        b'.' as u16,
        b'd' as u16,
        b'l' as u16,
        b'l' as u16,
        0,
    ];
    unsafe { GetModuleHandleW(TITLE_IMG_W.as_ptr()) as usize }
}

/// The clock-save entry is already detoured after VIcki's weather install.
/// Only accept the exact prepared module for this build, never a scan hit.
pub(crate) fn vicki_title_image() -> Option<(usize, usize)> {
    let base = prepared_title_base();
    let size = image_pe_size(base)?;
    (size == 0x0B06_D000).then_some((base, size))
}

/// Scans virtual memory for the mapped `game_scarlett_master.exe` (`>= 64 MiB`),
/// skipping `vicki.exe` and unrelated runtime DLLs. Returns `(base, size_of_image)`.
pub fn find_mapped_title_image() -> Option<(usize, usize)> {
    let fast = prepared_title_base();
    if fast != 0
        && let Some(size_of_image) = validate_title_pe(fast)
    {
        return Some((fast, size_of_image));
    }

    let own = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    let mut addr = 0x1_0000usize;
    let mut mbi = unsafe { std::mem::zeroed::<MEMORY_BASIC_INFORMATION>() };

    while addr < 0x7FFF_FFFF_0000 {
        let queried = unsafe {
            VirtualQuery(
                addr as *const c_void,
                &mut mbi,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if queried == 0 {
            break;
        }
        let base = mbi.BaseAddress as usize;
        let next = base.saturating_add(mbi.RegionSize.max(PAGE_SIZE));
        if mbi.State == MEM_COMMIT
            && base == mbi.AllocationBase as usize
            && base != own
            && mbi.RegionSize >= PAGE_SIZE
            && let Some(size_of_image) = validate_title_pe(base)
        {
            return Some((base, size_of_image));
        }
        if next <= addr {
            break;
        }
        addr = next;
    }
    None
}

#[derive(Debug, Clone)]
pub struct DetourSpec<'a> {
    pub name: &'static str,
    pub target: usize,
    pub entry: &'a [u8],
    pub rip_relative: &'a [usize],
    pub hook: usize,
    pub original: &'a AtomicUsize,
}

struct PlacedDetour {
    target: usize,
    orig_bytes: Vec<u8>,
    original: *const AtomicUsize,
}

pub struct DetourManager {
    slabs: Vec<(usize, usize)>,
    placed: Vec<PlacedDetour>,
}

unsafe impl Send for DetourManager {}

impl Default for DetourManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DetourManager {
    pub fn new() -> Self {
        Self {
            slabs: Vec::new(),
            placed: Vec::new(),
        }
    }

    pub fn install_all_atomic(&mut self, specs: &[DetourSpec<'_>]) -> Result<usize, String> {
        let mut batch: Vec<PlacedDetour> = Vec::with_capacity(specs.len());

        for spec in specs {
            if let Err(err) = self.install_one(spec, &mut batch) {
                for p in batch.into_iter().rev() {
                    let _ = unsafe { write_code_bytes(p.target, &p.orig_bytes) };
                    unsafe { &*p.original }.store(0, Ordering::Release);
                }
                return Err(err);
            }
        }

        let count = batch.len();
        self.placed.extend(batch);
        Ok(count)
    }

    fn install_one(
        &mut self,
        spec: &DetourSpec<'_>,
        batch: &mut Vec<PlacedDetour>,
    ) -> Result<(), String> {
        let len = spec.entry.len();
        if !(5..=MAX_DISPLACED).contains(&len) {
            return Err(format!("{}: invalid entry length {len}", spec.name));
        }
        if spec.rip_relative.iter().any(|&at| at + 4 > len) {
            return Err(format!("{}: rip_relative out of bounds", spec.name));
        }
        let current = peek_bytes(spec.target, len)
            .ok_or_else(|| format!("{}: unreadable target {:#x}", spec.name, spec.target))?;
        if current != spec.entry {
            return Err(format!(
                "{}: signature mismatch at {:#x}",
                spec.name, spec.target
            ));
        }

        let slot_size = (JUMP_ABS_LEN + MAX_DISPLACED + JUMP_ABS_LEN).next_multiple_of(16);
        let relay = self.alloc_slot(spec.target, slot_size)?;
        let copy = relay + JUMP_ABS_LEN;

        let mut code = Vec::with_capacity(slot_size);
        code.extend_from_slice(&JUMP_ABS);
        code.extend_from_slice(&(spec.hook as u64).to_le_bytes());
        code.extend_from_slice(spec.entry);

        for &at in spec.rip_relative {
            let field = JUMP_ABS_LEN + at;
            let disp = i32::from_le_bytes(code[field..field + 4].try_into().unwrap());
            let orig_next = (spec.target + at + 4) as i64;
            let orig_target = orig_next + i64::from(disp);
            let new_next = (relay + field + 4) as i64;
            let new_disp = i32::try_from(orig_target - new_next)
                .map_err(|_| format!("{}: relocated disp32 out of range", spec.name))?;
            code[field..field + 4].copy_from_slice(&new_disp.to_le_bytes());
        }

        code.extend_from_slice(&JUMP_ABS);
        code.extend_from_slice(&((spec.target + len) as u64).to_le_bytes());

        unsafe { write_code_bytes(relay, &code)? };
        spec.original.store(copy, Ordering::Release);

        let rel32 = i32::try_from(relay as i64 - (spec.target + 5) as i64).map_err(|_| {
            spec.original.store(0, Ordering::Release);
            format!("{}: relay out of rel32 reach", spec.name)
        })?;
        let mut jmp = vec![0x90u8; len];
        jmp[0] = 0xE9;
        jmp[1..5].copy_from_slice(&rel32.to_le_bytes());

        if let Err(e) = unsafe { write_code_bytes(spec.target, &jmp) } {
            spec.original.store(0, Ordering::Release);
            return Err(e);
        }

        batch.push(PlacedDetour {
            target: spec.target,
            orig_bytes: current,
            original: spec.original as *const AtomicUsize,
        });
        Ok(())
    }

    fn alloc_slot(&mut self, near: usize, slot_size: usize) -> Result<usize, String> {
        for (slab, used) in &mut self.slabs {
            if slab.abs_diff(near) <= REACH && *used + slot_size <= PAGE_SIZE {
                let addr = *slab + *used;
                *used += slot_size;
                return Ok(addr);
            }
        }
        let slab = alloc_near_executable(near)?;
        self.slabs.push((slab, slot_size));
        Ok(slab)
    }

    pub fn rollback_all(&mut self) {
        for p in self.placed.drain(..).rev() {
            let _ = unsafe { write_code_bytes(p.target, &p.orig_bytes) };
            unsafe { &*p.original }.store(0, Ordering::Release);
        }
        for (slab, _) in self.slabs.drain(..) {
            unsafe { VirtualFree(slab as *mut c_void, 0, MEM_RELEASE) };
        }
    }
}

impl Drop for DetourManager {
    fn drop(&mut self) {
        self.rollback_all();
    }
}

fn alloc_near_executable(near: usize) -> Result<usize, String> {
    let low = near.saturating_sub(REACH).max(0x10000);
    let high = near.saturating_add(REACH).min(0x7FFF_FFFF_0000);
    let mut addr = low;
    let mut mbi = unsafe { std::mem::zeroed::<MEMORY_BASIC_INFORMATION>() };

    while addr < high {
        let q = unsafe {
            VirtualQuery(
                addr as *const c_void,
                &mut mbi,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if q == 0 {
            break;
        }
        if mbi.State == MEM_FREE && mbi.RegionSize >= PAGE_SIZE {
            let aligned = (mbi.BaseAddress as usize).next_multiple_of(0x10000);
            if aligned + PAGE_SIZE <= (mbi.BaseAddress as usize) + mbi.RegionSize {
                let p = unsafe {
                    VirtualAlloc(
                        aligned as *mut c_void,
                        PAGE_SIZE,
                        MEM_RESERVE | MEM_COMMIT,
                        PAGE_EXECUTE_READWRITE,
                    )
                };
                if !p.is_null() {
                    return Ok(p as usize);
                }
            }
        }
        let next = (mbi.BaseAddress as usize).saturating_add(mbi.RegionSize.max(PAGE_SIZE));
        if next <= addr {
            break;
        }
        addr = next;
    }
    Err(format!("no free executable page near {near:#x}"))
}

unsafe fn write_code_bytes(target: usize, bytes: &[u8]) -> Result<(), String> {
    let mut old = 0u32;
    let ok = unsafe {
        VirtualProtect(
            target as *mut c_void,
            bytes.len(),
            PAGE_EXECUTE_READWRITE,
            &mut old,
        )
    };
    if ok == 0 {
        return Err(format!("VirtualProtect RWX failed at {target:#x}"));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), target as *mut u8, bytes.len());
        let _ = VirtualProtect(target as *mut c_void, bytes.len(), old, &mut old);
        let _ = FlushInstructionCache(GetCurrentProcess(), target as *const c_void, bytes.len());
    }
    let _ = PAGE_EXECUTE_READ;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "system" fn dummy_hook() -> i32 {
        99
    }

    #[test]
    fn atomic_detour_installs_and_rolls_back_on_second_mismatch() {
        let page = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                PAGE_SIZE,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_EXECUTE_READWRITE,
            )
        } as usize;
        assert_ne!(page, 0);

        let fn1_bytes = [0x48u8, 0x83, 0xEC, 0x28, 0x33, 0xC0, 0xC3];
        let fn2_bytes = [0x55u8, 0x48, 0x89, 0xE5, 0x33, 0xC0, 0x5D, 0xC3];
        unsafe {
            std::ptr::copy_nonoverlapping(fn1_bytes.as_ptr(), page as *mut u8, fn1_bytes.len());
            std::ptr::copy_nonoverlapping(
                fn2_bytes.as_ptr(),
                (page + 0x40) as *mut u8,
                fn2_bytes.len(),
            );
        }

        let orig1 = AtomicUsize::new(0);
        let orig2 = AtomicUsize::new(0);
        let mut mgr = DetourManager::new();

        let bad_specs = [
            DetourSpec {
                name: "fn1",
                target: page,
                entry: &fn1_bytes,
                rip_relative: &[],
                hook: dummy_hook as *const () as usize,
                original: &orig1,
            },
            DetourSpec {
                name: "fn2_bad",
                target: page + 0x40,
                entry: &[0x90, 0x90, 0x90, 0x90, 0x90],
                rip_relative: &[],
                hook: dummy_hook as *const () as usize,
                original: &orig2,
            },
        ];
        assert!(mgr.install_all_atomic(&bad_specs).is_err());
        assert_eq!(orig1.load(Ordering::Acquire), 0);
        assert_eq!(peek_bytes(page, fn1_bytes.len()).unwrap(), fn1_bytes);

        let good_specs = [
            DetourSpec {
                name: "fn1",
                target: page,
                entry: &fn1_bytes,
                rip_relative: &[],
                hook: dummy_hook as *const () as usize,
                original: &orig1,
            },
            DetourSpec {
                name: "fn2",
                target: page + 0x40,
                entry: &fn2_bytes,
                rip_relative: &[],
                hook: dummy_hook as *const () as usize,
                original: &orig2,
            },
        ];
        assert_eq!(mgr.install_all_atomic(&good_specs).unwrap(), 2);
        assert_ne!(orig1.load(Ordering::Acquire), 0);
        let f: extern "system" fn() -> i32 = unsafe { std::mem::transmute(page) };
        assert_eq!(f(), 99);

        mgr.rollback_all();
        assert_eq!(peek_bytes(page, fn1_bytes.len()).unwrap(), fn1_bytes);
        unsafe { VirtualFree(page as *mut c_void, 0, MEM_RELEASE) };
    }
}
