//! CREATE_OBJECT_NO_OFFSET returns a movable managed task, never an entity.
//! Resolve the type in the calling program and keep only the engine's strong
//! reference across callbacks. No TLS substitution or borrowed script frames.
use crate::memory::{peek_bytes, peek_val};
use crate::natives::call_native;
use crate::script_context::{Context, Owner};
use vickimod_sdk::math::Vec3;

const CREATE: usize = 0x4c129c0;
const PIN: usize = 0x381a110;
const RETIRE: usize = 0x205d410;
const GET_PROGRAM: usize = 0x3dd2e0;
const OBJECT_TASK: u64 = 0x5a67ca801eb43ec7;

// Check the argument loads, call, native hash, program lookup, type table,
// and both strong-reference helpers. Skip the first ten bytes of CREATE
// (Core's own event detour) and the loader's relocated TLS instructions.
const SITES: &[(usize, u128)] = &[
    (CREATE + 10, 0x3d8d4800000080880fce894800107983),
    (0x4c129f0, 0x8b4c50508b4438688b00207883084010),
    (0x4c12a32, 0x084e8b480000f632e8202444950ff685),
    (0x4c12a58, 0xe9088948b5d931480f975ee7b948068b),
    (0x4c22070, 0x98ec8148535557565441554156415741),
    (GET_PROGRAM, 0x408d4800e078834838c0834848418b48),
    (GET_PROGRAM + 8, 0xc308408b48f574c8408d4800e0788348),
    (0x192d402, 0x2050ff018b4800001478888b48008b48),
    (0x192d41a, 0xc8894800000144908b00000148888b48),
    (0x192d47b, 0x6c107c83d9148d4807e1c148d9894830),
    (PIN, 0xd7894838ec8348535756544156415741),
    (0x381a210, 0x08808b490000161c908b450000161088),
    (0x381a282, 0x438b48168980000002ca81c2091ce0c1),
    (0x381a2c4, 0x38b24100001610802b4139048d48d231),
    (RETIRE, 0x00398328ec8348535756544156415741),
    (0x205d4e8, 0xc5c057f8c51675000c7e83fe5e7433e8),
];

pub(super) fn supported(image: &[u8]) -> bool {
    image.len() == 0xb06d000
        && SITES
            .iter()
            .all(|&(at, bytes)| image.get(at..at + 16) == Some(&bytes.to_le_bytes()[..]))
}

fn pointer(addr: usize) -> Option<usize> {
    (0x10000..0x8000_0000_0000).contains(&addr).then_some(addr)
}

fn indirect(addr: usize) -> Option<usize> {
    pointer(peek_val(addr)?)
}

// VIcki's larp-loader resets the title's PE _tls_index to zero. The actual
// slot is encoded in the loader's register-specific thunk. Validate the
// complete RAX load or its replacement, without executing the thunk.
fn tls_offset(load: usize) -> Option<usize> {
    const GS_RAX: [u8; 9] = [0x65, 0x48, 0x8b, 4, 0x25, 0x58, 0, 0, 0];
    let site = peek_val::<[u8; 9]>(load)?;
    if site == GS_RAX {
        return Some(0);
    }
    if site[0] != 0xe8 || site[5..] != [0x0f, 0x1f, 0x40, 0] {
        return None;
    }
    let rel = i32::from_le_bytes(site[1..5].try_into().ok()?);
    let target = (load + 5).checked_add_signed(rel as isize)?;
    let body = peek_val::<[u8; 17]>(pointer(target)?)?;
    if body[..9] != GS_RAX || body[9..12] != [0x48, 0x8d, 0x80] || body[16] != 0xc3 {
        return None;
    }
    let offset = u32::from_le_bytes(body[12..16].try_into().ok()?) as usize;
    ((8..128 * 8).contains(&offset) && offset.is_multiple_of(8)).then_some(offset)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn title_tls(base: usize) -> Option<usize> {
    let offset = tls_offset(base + 0x192d3f9)?;
    if tls_offset(base + 0x381a1ec)? != offset {
        return None;
    }
    let table: usize;
    // SAFETY: read the Windows x64 TEB's static TLS vector on this thread.
    unsafe {
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) table, options(nostack, readonly, preserves_flags));
    }
    indirect(pointer(table)? + offset)
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn title_tls(_: usize) -> Option<usize> {
    None
}

// Mirror the verified getter's frame walk with a lower bound. Calling the
// getter blindly on an empty interpreter stack would read before its start.
fn program(base: usize, vm: usize) -> Option<usize> {
    let vtable = indirect(vm)?;
    if indirect(vtable + 0x20)? != base + GET_PROGRAM {
        return None;
    }
    let [first, top] = peek_val::<[usize; 2]>(vm + 0x40)?;
    let span = pointer(top)?.checked_sub(pointer(first)?)?;
    if !first.is_multiple_of(8) || !span.is_multiple_of(0x38) || span > 0x40000 {
        return None;
    }
    for distance in (0..=span).step_by(0x38) {
        let frame = top - distance;
        if peek_val::<usize>(frame + 0x18)? != 0 {
            return indirect(frame + 8);
        }
    }
    None
}

// The title performs an upper-bound lookup by exclusive end token. A bad
// token can fault before a task even exists, so validate the full ordering.
fn object_token(program: usize) -> Option<u32> {
    let count = peek_val::<u32>(program + 0x144)?;
    let ranges = indirect(program + 0x148)?;
    if !(1..=64).contains(&count) {
        return None;
    }
    let mut prior_end = 0;
    let mut remaining = 200_000u32;
    let mut token = None;
    for i in 0..count as usize {
        let [module, _, bounds] = peek_val::<[u64; 3]>(ranges + i * 24)?;
        let start = bounds as u32;
        let end = (bounds >> 32) as u32;
        if start < prior_end || start > end || end > 0x8000_0000 {
            return None;
        }
        prior_end = end;
        remaining = remaining.checked_sub(end - start)?;
        if token.is_some() || start == end {
            continue;
        }
        let records = indirect(pointer(module as usize)? + 0x30)?;
        const SIZE: usize = 0x88;
        for index in (start..end).step_by(256) {
            let n = (end - index).min(256) as usize;
            let data = peek_bytes(records + (index - start) as usize * SIZE, n * SIZE)?;
            if let Some(offset) = data
                .as_chunks::<SIZE>()
                .0
                .iter()
                .position(|row| row[0x10..0x18] == OBJECT_TASK.to_le_bytes())
            {
                token = Some(index + offset as u32);
                break;
            }
        }
    }
    token.filter(|&t| t != 0)
}

fn arguments(model: u64, at: Vec3, token: u32) -> [u64; 11] {
    let xy = u64::from(at.x.to_bits()) | (u64::from(at.y.to_bits()) << 32);
    // Local, host-owned, padding, initially static, no force, flags or callback.
    // The owner applies the requested pose only after validating the entity.
    [
        model,
        xy,
        u64::from(at.z.to_bits()),
        0,
        1,
        0,
        0,
        0,
        0,
        0,
        token.into(),
    ]
}

#[derive(Debug, PartialEq, Eq)]
struct Scope {
    owner: Owner,
    base: usize,
    heap: usize,
    program: usize,
}

impl Scope {
    fn current(ctx: &Context) -> Option<Self> {
        let tls = title_tls(ctx.base)?;
        let heap = indirect(tls + 0x1470)?;
        let vm = indirect(tls + 0x1478)?;
        Some(Self {
            owner: ctx.owner,
            base: ctx.base,
            heap,
            program: program(ctx.base, vm)?,
        })
    }

    // Creation and pinning each allocate a slot. Their free-list heads use
    // 0xffff for exhaustion, which would trigger a breakpoint in the title.
    fn slots_available(&self) -> bool {
        [0x1588, 0x1608].into_iter().all(|pool| {
            peek_val::<u64>(self.heap + pool).is_some_and(|head| (head >> 32) as u16 != u16::MAX)
        })
    }

    fn resolve(&self, handle: u32) -> Option<usize> {
        let heap = self.heap;
        let tag = peek_val::<u32>(heap + 0x17d0)?;
        if handle & 0xfff0_000f != (0x8000_0002 | (tag << 28)) {
            return None;
        }
        let index = (handle >> 4) & 0xffff;
        let capacity = peek_val::<u32>(heap + 0x1618)?;
        let stride = peek_val::<u32>(heap + 0x161c)?;
        if index >= capacity || !(8..=4096).contains(&stride) {
            return None;
        }
        let slots = indirect(heap + 0x1610)?;
        let entry = slots + index as usize * stride as usize;
        let tagged = peek_val::<usize>(entry)?;
        if tagged >> 56 == 0 {
            return None;
        }
        pointer(tagged & 0x00ff_ffff_ffff_ffff)
    }
}

#[repr(C, align(16))]
#[derive(Debug, Default)]
struct Strong([u32; 4]);

#[derive(Debug)]
pub(super) struct Task {
    scope: Scope,
    pin: Strong,
}

fn result(words: [u64; 8]) -> Result<Option<[u64; 2]>, &'static str> {
    match (words[2] >> 16) as u8 {
        0..=4 => Ok(None),
        5 if words[4] == 0 && !matches!(words[5], 0 | u64::MAX) => Ok(Some([words[5], words[6]])),
        _ => Err("object task failed or returned no entity"),
    }
}

#[derive(Debug)]
pub(super) struct BeginError {
    pub(super) uncertain: bool,
    pub(super) msg: &'static str,
}

fn preflight(ctx: &Context) -> Result<(Scope, u32), &'static str> {
    let scope = Scope::current(ctx).ok_or("object script context unavailable")?;
    if !scope.slots_available() {
        return Err("object task heap full");
    }
    let token = object_token(scope.program).ok_or("no object task token in owner program")?;
    Ok((scope, token))
}

pub(super) fn eligible(ctx: &Context) -> bool {
    preflight(ctx).is_ok()
}

impl Task {
    pub(super) fn begin(ctx: &Context, model: u64, point: Vec3) -> Result<Self, BeginError> {
        let refused = |msg| BeginError {
            uncertain: false,
            msg,
        };
        let uncertain = |msg| BeginError {
            uncertain: true,
            msg,
        };
        if matches!(model, 0 | u64::MAX) || !super::super::valid(point) {
            return Err(refused("invalid object request"));
        }
        // Resolve again after streaming. Never cache a token from eligibility.
        let (scope, token) = preflight(ctx).map_err(refused)?;
        let mut pin = Strong::default();
        // SAFETY: supported() checks this build's native and pin ABI. Context
        // is scoped to the active interpreter callback. Do not invoke another
        // native between creation and rooting the returned managed reference.
        let raw = unsafe { call_native(ctx.base + CREATE, &arguments(model, point, token))[0] };
        let task = pointer(raw as usize)
            .filter(|&addr| peek_val::<[u64; 8]>(addr).is_some())
            .ok_or(uncertain("no readable object task returned"))?;
        let root: unsafe extern "system" fn(&mut Strong, usize) =
            unsafe { std::mem::transmute(ctx.base + PIN) };
        unsafe { root(&mut pin, task) };
        if pin.0[0] == 0 {
            return Err(uncertain("object task was not pinned"));
        }
        Ok(Self { scope, pin })
    }

    pub(super) fn retired(&self) -> bool {
        self.pin.0[0] == 0
    }

    pub(super) fn poll(&mut self, ctx: &Context) -> Result<Option<[u64; 2]>, &'static str> {
        if self.pin.0[0] == 0 {
            return Err("object task already retired");
        }
        if ctx.owner != self.scope.owner || ctx.base != self.scope.base {
            return Err("object task owner mismatch");
        }
        // A transiently missing frame or unreadable managed slot is not a
        // terminal state. Keep the pin and resume on the next exact callback.
        if Scope::current(ctx).as_ref() != Some(&self.scope) {
            return Ok(None);
        }
        let Some(words) = self.scope.resolve(self.pin.0[0]).and_then(peek_val) else {
            return Ok(None);
        };
        let outcome = result(words);
        if outcome != Ok(None) {
            // SAFETY: the terminal task was resolved through its originating
            // heap on its exact owner. Consume the holder once, even on error.
            let release: unsafe extern "system" fn(&mut Strong) =
                unsafe { std::mem::transmute(ctx.base + RETIRE) };
            unsafe { release(&mut self.pin) };
            if self.pin.0 != [0; 4] {
                self.pin = Strong::default();
                return Err("object task retirement unconfirmed");
            }
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_object_has_two_position_cells_and_a_program_token() {
        let args = arguments(0x1234_5678_abcd_ef00, Vec3::new(1., -2., 3.), 77);
        assert_eq!(
            args,
            [
                0x1234_5678_abcd_ef00,
                0xc000_0000_3f80_0000,
                0x40400000,
                0,
                1,
                0,
                0,
                0,
                0,
                0,
                77
            ]
        );
        assert!(!supported(&[]));
        fn require_send<T: Send>() {}
        require_send::<Task>();
    }

    #[test]
    fn redirected_tls_load_uses_the_vicki_slot_and_rejects_malformed_thunks() {
        let mut code = [0u8; 26];
        code[..9].copy_from_slice(&[0xe8, 4, 0, 0, 0, 0x0f, 0x1f, 0x40, 0]);
        code[9..].copy_from_slice(&[
            0x65, 0x48, 0x8b, 4, 0x25, 0x58, 0, 0, 0, 0x48, 0x8d, 0x80, 40, 0, 0, 0, 0xc3,
        ]);
        let addr = code.as_ptr() as usize;
        assert_eq!(tls_offset(addr + 9), Some(0));
        assert_eq!(tls_offset(addr), Some(40));
        code[21] += 1;
        std::hint::black_box(&code);
        assert_eq!(tls_offset(addr), None);
        code[21] -= 1;
        code[25] = 0xcc;
        std::hint::black_box(&code);
        assert_eq!(tls_offset(addr), None);
    }

    #[test]
    fn only_terminal_success_with_a_real_handle_is_returned() {
        let mut w = [0; 8];
        w[5] = 27;
        w[6] = 42;
        for status in 0..5 {
            w[2] = status << 16;
            assert_eq!(result(w), Ok(None));
        }
        w[2] = 5 << 16;
        assert_eq!(result(w), Ok(Some([27, 42])));
        w[4] = 1;
        assert!(result(w).is_err());
        w[4] = 0;
        w[5] = 0;
        assert!(result(w).is_err());
        w[5] = 27;
        w[2] = 6 << 16;
        assert!(result(w).is_err());
    }

    #[test]
    fn token_is_relative_to_this_program_and_must_resolve_back_to_its_range() {
        let mut records = vec![[0u64; 17]; 258];
        records[257][2] = OBJECT_TASK;
        let mut module = [0usize; 7];
        module[6] = records.as_ptr() as usize;
        let mut ranges = [
            [module.as_ptr() as u64, 0, (358u64 << 32) | 100],
            [0, 0, 358u64 << 32 | 358],
        ];
        let mut prog = [0usize; 42];
        prog[40] = 2 << 32;
        prog[41] = ranges.as_ptr() as usize;
        let addr = prog.as_ptr() as usize;
        assert_eq!(object_token(addr), Some(357));
        ranges[1][2] -= 1;
        assert_eq!(object_token(addr), None);
        ranges[1][2] += 1;
        std::hint::black_box(&ranges);
        records[257][2] = 0;
        std::hint::black_box(&records);
        assert_eq!(object_token(addr), None);
    }

    #[test]
    fn frame_walk_stops_at_first_active_frame_and_refuses_unknown_getter() {
        let base = 0x1_4000_0000;
        let mut vtable = [0usize; 5];
        let mut vm = [0usize; 10];
        let mut frames = [[0usize; 7]; 3];
        frames[0][1] = 0x123400;
        frames[0][3] = 1;
        frames[1][1] = 0x567800;
        frames[1][3] = 1;
        vm[0] = vtable.as_ptr() as usize;
        vm[8] = frames.as_ptr() as usize;
        vm[9] = frames[2].as_ptr() as usize;
        let addr = vm.as_ptr() as usize;
        assert_eq!(program(base, addr), None);
        vtable[4] = base + GET_PROGRAM;
        std::hint::black_box(&vtable);
        assert_eq!(program(base, addr), Some(0x567800));
        vm[8] = vm[9];
        std::hint::black_box(&vm);
        assert_eq!(program(base, addr), None);
    }

    #[test]
    fn only_live_strong_references_in_the_originating_heap_resolve() {
        let slots = [0u64, 0x0100_0000_0001_2220];
        let mut heap = [0usize; 0x300];
        heap[0x1610 / 8] = slots.as_ptr() as usize;
        heap[0x1618 / 8] = (8 << 32) | 2;
        heap[0x17d0 / 8] = 3;
        let scope = Scope {
            owner: crate::script_context::test_owner(1),
            base: 0x1_4000_0000,
            heap: heap.as_ptr() as usize,
            program: 0x123400,
        };
        assert!(scope.slots_available());
        assert_eq!(scope.resolve(0xb000_0012), Some(0x12220));
        for invalid in [0xb000_0002, 0xb000_0022, 0xb000_0010, 0x8000_0012] {
            assert_eq!(scope.resolve(invalid), None);
        }
        heap[0x1608 / 8] = 0xffff << 32;
        std::hint::black_box(&heap);
        assert!(!scope.slots_available());
    }
}
