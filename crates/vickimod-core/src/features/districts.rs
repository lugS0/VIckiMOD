//! v1.0.2.1 district entry. Branch after the game's eligibility check.
//! Leave the discovery flag, rewards, timers and all other entry paths alone.
use super::{Sites, matches};
use crate::memory::{DetourManager, DetourSpec};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

const ELIGIBLE: usize = 0x03cb9f62;
const PRESENT: usize = 0x03cb9f9a;
pub(super) const SITES: Sites = &[
    (ELIGIBLE, &[0x48, 0x8b, 0x4c, 0x24, 0x28, 0x4d, 0x85, 0xff]),
    (0x03cb9f4c, &[0x41, 0x8a, 0x6f, 0x10, 0x40, 0x80, 0xe5, 1]),
    (
        0x03cb9f59,
        &[0x40, 0x84, 0xff, 0x0f, 0x84, 0x48, 0x01, 0, 0],
    ),
    (0x03cb9f88, &[0xe8, 0x53, 0x6c, 0x75, 0xfc]),
    (PRESENT, &[0xc7, 0x81, 0xf8, 0x13, 0, 0, 0, 0, 0, 0]),
    (0x03cba17e, &[0x8b, 0x1e, 0xe9, 0xf1, 0xfd, 0xff, 0xff]),
];
static IDS: [AtomicU32; 48] = [const { AtomicU32::new(0) }; 48];
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static DISPLAY: AtomicUsize = AtomicUsize::new(0);

// Mid-function branch. EBX is the region, R15 its record, BPL the game's
// discovery bit. The original trampoline restores RCX and the test flags.
// The replay path rejoins after the setter with its expected RCX.
#[unsafe(naked)]
unsafe extern "system" fn entry() {
    std::arch::naked_asm!(
        "test r15, r15", "jz 3f",
        "test bpl, bpl", "jz 3f",
        "test ebx, ebx", "jz 3f",
        "lea r10, [rip+{ids}]",
        "mov r11d, 48",
        "2:",
        "dec r11d",
        "cmp ebx, [r10+r11*4]",
        "je 4f",
        "test r11d, r11d",
        "jnz 2b",
        "3:",
        "jmp qword ptr [rip+{original}]",
        "4:",
        "mov rcx, [rsp+0x28]",
        "jmp qword ptr [rip+{display}]",
        ids=sym IDS, original=sym ORIGINAL, display=sym DISPLAY
    );
}
pub(super) fn install(
    base: usize,
    detours: &mut DetourManager,
    ids: &[u32; 48],
) -> Result<(), String> {
    if !matches(base, SITES, &[]) {
        return Err("district code changed or already patched".into());
    }
    for (dest, id) in IDS.iter().zip(ids) {
        dest.store(*id, Ordering::Release)
    }
    DISPLAY.store(base + PRESENT, Ordering::Release);
    detours.install_all_atomic(&[DetourSpec {
        name: "district_entry",
        target: base + ELIGIBLE,
        entry: SITES[0].1,
        rip_relative: &[],
        hook: entry as *const () as usize,
        original: &ORIGINAL,
    }])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Run the production branch with fake game registers and two return paths.
    #[unsafe(naked)]
    unsafe extern "system" fn probe(region: u32, seen: u32, record: usize) -> usize {
        std::arch::naked_asm!(
            "push rbx", "push rbp", "push r15", "sub rsp, 0x30",
            "mov ebx, ecx", "mov ebp, edx", "mov r15, r8",
            "mov qword ptr [rsp+0x28], 42",
            "lea rax, [rip+2f]", "mov [rip+{original}], rax",
            "lea rax, [rip+3f]", "mov [rip+{display}], rax",
            "jmp {entry}",
            "2:", "xor eax, eax", "jmp 4f",
            "3:", "mov rax, rcx",
            "4:", "add rsp, 0x30", "pop r15", "pop rbp", "pop rbx", "ret",
            entry=sym entry, original=sym ORIGINAL,display=sym DISPLAY
        )
    }

    #[test]
    fn only_replay_a_known_previously_discovered_district() {
        IDS[0].store(123, Ordering::Release);
        IDS[47].store(567, Ordering::Release);
        // SAFETY: probe supplies both continuations and a local stack fixture.
        unsafe {
            assert_eq!(probe(123, 1, 1), 42);
            assert_eq!(probe(567, 1, 1), 42);
            assert_eq!(probe(123, 0, 1), 0);
            assert_eq!(probe(123, 1, 0), 0);
            assert_eq!(probe(0, 1, 1), 0);
            assert_eq!(probe(99, 1, 1), 0);
        }
    }
}
