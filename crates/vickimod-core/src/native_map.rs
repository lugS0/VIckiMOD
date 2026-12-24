//! v1.0.2.1 script-owned map areas. The deferred player sample schedules
//! work and the script interpreter supplies the live resource container.
use crate::blip_trace::{self, Marker};
use crate::memory::{peek_bytes, peek_val};
use crate::natives::call_native;
use crate::script_context::{self, Context, Owner};
use parking_lot::Mutex;
use vickimod_sdk::native_map::{AreaStatus, AreaStyle, MAX_VERTICES, MapArea};

const CREATE: usize = 0x03C1_8BB0;
const ADD: usize = 0x044B_C150;
const REMOVE: usize = 0x044C_2080;
const SET_STYLE: usize = 0x044B_C630;
const SET_SHAPE: usize = 0x03C1_A860;
const EXISTS: usize = 0x044B_DB20;
const HANDLERS: [(u64, usize); 6] = [
    (0xB855_5AB5_0D3C_3625, REMOVE),
    (0x67B5_3D6E_1226_9B48, SET_STYLE),
    (0x14CD_904C_595A_E9FD, SET_SHAPE),
    (0xBF7F_4C4E_327D_05E8, EXISTS),
    (0x3B64_8C6F_CA9B_B8DD, CREATE),
    (0xBC36_B108_12F5_D5B8, ADD),
];
const SCRIPT_AREAS: usize = 0x0AB5_D1C0;
const MAP_AREAS: usize = 0x0AB5_D228;
const POLY_VTABLE: usize = 0x0632_4A90;

// Guard the descriptor layout and both registry lookups.
const CHECKS: &[(usize, &[u8])] = &[
    // Map-area constructor arguments and their byte offsets on polygons.
    (0x05BB_8BD7, &[0x44, 0x8a, 0x8c, 0x24, 0x50, 1, 0, 0]),
    (0x05BB_8B81, &[0x8a, 0x9c, 0x24, 0x58, 1, 0, 0]),
    (0x05BB_8F22, &[0x88, 0x5e, 0x28]),
    (0x01DB_E79B, &[0x44, 0x88, 0x49, 0x18]),
    (
        0x03C1_C65E,
        &[0x3d, 0x88, 0x69, 0x9e, 0x14, 0x0f, 0x84, 0x4b, 1, 0, 0],
    ),
    (
        0x03C1_C86B,
        &[
            0x8b, 0x48, 0x10, 0x0f, 0xaf, 0xcd, 0xc5, 0xfb, 0x10, 0x74, 8, 0x28,
        ],
    ),
    (0x017A_AAB7, &[0x44, 0x8b, 0x0d, 0x02, 0x27, 0x3b, 0x09]),
    (0x04F1_F818, &[0x44, 0x8b, 0x05, 0x09, 0xda, 0xc3, 0x05]),
    (
        0x05BB_8B34,
        &[0xe8, 0xd7, 0x6c, 0x36, 0xff, 0x48, 0x85, 0xc0],
    ),
];

// _CREATE_SCRIPT_AREA reads this prefix synchronously and copies each XY
// into its own vector. No Rust allocation is handed to the game for release.
#[repr(C)]
struct PointArray {
    reserved: u64,
    len: u32,
    capacity: u32,
    stride: u32,
    padding: [u32; 5],
    points: [[f32; 2]; MAX_VERTICES],
}
#[repr(C)]
struct Polygon<'a> {
    kind: &'a [u32; 7],
    array: &'a PointArray,
    bottom: f32,
    height: f32,
}
const KIND: [u32; 7] = [0, 0, 0, 0, 0, 0, 0x149E_6988];
// Both native registries are open-addressed, 16 bytes per bucket. An
// unreadable table must never be treated as a free ID. Registration can
// replace an existing area, so check both indexes before the first write.
fn lookup(table: usize, id: u32) -> Result<Option<usize>, &'static str> {
    let [header, data] = peek_val::<[usize; 2]>(table).ok_or("area header unavailable")?;
    let count = header as u32 as usize;
    if count == 0 {
        return Ok(None);
    }
    if !count.is_power_of_two() || count > 262144 || data < 0x10000 {
        return Err("unexpected area table layout");
    }
    let bytes = peek_bytes(data, count * 16).ok_or("area buckets unavailable")?;
    if peek_val::<[usize; 2]>(table) != Some([header, data]) {
        return Err("area table changed");
    }
    Ok(bytes
        .as_chunks::<16>()
        .0
        .iter()
        .find(|row| row[..4] == id.to_le_bytes())
        .map(|row| usize::from_le_bytes(row[8..16].try_into().unwrap())))
}

type NativeResult<T> = Result<T, &'static str>;

#[derive(Clone, Copy)]
struct Geometry {
    address: usize,
    shape: usize,
    description: MapArea,
}

impl Geometry {
    fn matches(&self, area: &MapArea) -> bool {
        self.description.points() == area.points()
            && self.description.bottom() == area.bottom()
            && self.description.height() == area.height()
    }

    fn still_ours(&self, base: usize) -> NativeResult<bool> {
        let id = self.description.id();
        let Some(address) = lookup(base + MAP_AREAS, id)? else {
            if lookup(base + SCRIPT_AREAS, id)?.is_none() {
                return Ok(false);
            }
            return Err("incomplete area registration");
        };
        if address != self.address
            || address.checked_add(0x18).and_then(peek_val::<usize>) != Some(self.shape)
            || peek_val::<usize>(self.shape) != Some(base + POLY_VTABLE)
        {
            return Err("area identity changed");
        }
        Ok(true)
    }
}

fn write_shape(
    base: usize,
    request: &MapArea,
    previous: Option<Geometry>,
    invoke: &mut impl FnMut(usize, &[u64]) -> u32,
) -> NativeResult<Geometry> {
    let id = request.id();
    if let Some(old) = previous {
        if old.description.id() != id || !old.still_ours(base)? {
            return Err("area no longer owned");
        }
    } else if lookup(base + SCRIPT_AREAS, id)?.is_some() || lookup(base + MAP_AREAS, id)?.is_some()
    {
        return Err("area ID already occupied");
    }
    let len = request.points().len();
    let mut array = PointArray {
        reserved: 0,
        len: len as u32,
        capacity: len as u32,
        stride: size_of::<[f32; 2]>() as u32,
        padding: [0; 5],
        points: [[0.0; 2]; MAX_VERTICES],
    };
    array.points[..len].copy_from_slice(request.points());
    let polygon = Polygon {
        kind: &KIND,
        array: &array,
        bottom: request.bottom(),
        height: request.height(),
    };
    let descriptor = (&raw const polygon) as u64;
    if previous.is_some() {
        if invoke(SET_SHAPE, &[id as u64, descriptor]) == 0 {
            return Err("shape update rejected");
        }
    } else if invoke(CREATE, &[id as u64, descriptor, 0]) != id {
        return Err("script area creation failed");
    }
    let area = lookup(base + MAP_AREAS, id)?.ok_or("area missing from map registry")?;
    let shape = area
        .checked_add(0x18)
        .and_then(peek_val::<usize>)
        .ok_or("missing shape")?;
    if peek_val::<usize>(shape) != Some(base + POLY_VTABLE)
        || shape.checked_add(0x10).and_then(peek_val::<u16>) != Some(len as u16)
        || shape.checked_add(0x28).and_then(peek_val::<[f32; 2]>)
            != Some([polygon.bottom, polygon.height])
    {
        return Err("polygon readback failed");
    }
    Ok(Geometry {
        address: area,
        shape,
        description: *request,
    })
}

#[derive(Clone, Copy)]
struct Blip {
    handle: u32,
    owner: Owner,
    style: u32,
    flags: [bool; 2],
    removing: bool,
}

#[derive(Clone, Copy, Default)]
struct Live {
    geometry: Option<Geometry>,
    blip: Option<Blip>,
    bank: Option<blip_trace::BankPolygon>,
}

impl Live {
    fn apply(
        &mut self,
        base: usize,
        owner: Owner,
        area: MapArea,
        visible: bool,
        mut invoke: impl FnMut(usize, &[u64]) -> u32,
        probe: impl Fn(u32) -> Option<Marker>,
    ) -> NativeResult<AreaStatus> {
        let id = area.id();
        let flags = if area.style_hash() == AreaStyle::BuildingBlue as u32 {
            self.bank.map_or([false; 2], |b| b.flags)
        } else {
            [false; 2]
        };
        if let Some(blip) = &mut self.blip {
            if blip.owner != owner {
                return Err("script owner changed");
            }
            if blip.removing {
                return Ok(AreaStatus::Queued);
            }
            let handle = blip.handle;
            if probe(handle) != Some(Marker::Present(id))
                || invoke(EXISTS, &[u64::from(handle)]) == 0
            {
                return Err("marker ownership could not be verified");
            }
            // Retire the old blip before replacing its backing shape. The
            // pool must confirm removal before another ADD can be scheduled.
            // Polygon options are fixed at ADD, even when the shape is unchanged.
            if !visible || blip.flags != flags || !self.geometry.is_some_and(|g| g.matches(&area)) {
                let mut value = handle;
                invoke(REMOVE, &[(&raw mut value) as u64]);
                if value != 0 {
                    return Err("marker removal rejected");
                }
                blip.removing = true;
                return Ok(AreaStatus::Queued);
            }
            if blip.style != area.style_hash() {
                if invoke(
                    SET_STYLE,
                    &[u64::from(handle), u64::from(area.style_hash())],
                ) == 0
                {
                    return Err("style change rejected");
                }
                blip.style = area.style_hash();
            }
            return Ok(AreaStatus::Created);
        }
        if !visible {
            return Ok(AreaStatus::Hidden);
        }
        if let Some(old) = self.geometry
            && !old.still_ours(base)?
        {
            self.geometry = None;
        }
        if !self.geometry.is_some_and(|g| g.matches(&area)) {
            self.geometry = Some(write_shape(base, &area, self.geometry, &mut invoke)?);
        }
        let style = area.style_hash();
        let handle = invoke(
            ADD,
            &[
                style as u64,
                id as u64,
                u64::from(flags[0]),
                u64::from(flags[1]),
            ],
        );
        if matches!(handle, 0 | u32::MAX) {
            return Err("map blip creation failed");
        }
        self.blip = Some(Blip {
            handle,
            style,
            owner,
            flags,
            removing: false,
        });
        Ok(AreaStatus::Created)
    }
}

// Bound retained native polygons, including hidden ones. Never reuse a
// registry slot for a different ID while its geometry may still exist.
const MAX_AREAS: usize = 32;
struct Entry {
    area: MapArea,
    visible: bool,
    live: Live,
    status: AreaStatus,
    missing: bool,
    busy: bool,
    log: Option<String>,
}

impl Entry {
    fn observe(&mut self, marker: Option<Marker>) {
        let Some(blip) = self.live.blip else { return };
        match marker {
            Some(Marker::Missing) if self.missing || blip.removing => {
                self.live.blip = None;
                self.missing = false;
                self.status = if self.visible {
                    AreaStatus::Queued
                } else {
                    AreaStatus::Hidden
                };
                self.log = Some(format!(
                    "area={:08X} handle={:08X} gone, {:?}",
                    self.area.id(),
                    blip.handle,
                    self.status
                ));
            }
            Some(Marker::Missing) => self.missing = true,
            Some(Marker::Present(id)) if id != self.area.id() => {
                self.missing = false;
                self.status = AreaStatus::Failed;
                self.log = Some(format!(
                    "area={:08X} handle reused, retaining no ownership",
                    self.area.id()
                ));
                self.live.blip = None;
            }
            _ => self.missing = false,
        }
    }

    fn pending(&self) -> bool {
        self.status == AreaStatus::Queued
            && !self.busy
            && !self.missing
            && !self.live.blip.is_some_and(|b| b.removing)
    }
}

#[derive(Default)]
struct Registry {
    unavailable: bool,
    entries: Vec<Entry>,
}

impl Registry {
    fn submit(&mut self, area: MapArea) -> AreaStatus {
        self.update(area, Some(area))
    }

    fn update(&mut self, expected: MapArea, next: Option<MapArea>) -> AreaStatus {
        if self.unavailable {
            return AreaStatus::Unavailable;
        }
        let target = next.unwrap_or(expected);
        if !expected.valid() || !target.valid() {
            return AreaStatus::Invalid;
        }
        if expected.id() != target.id() {
            return AreaStatus::Conflict;
        }
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.area.id() == expected.id())
        {
            if entry.area != expected && entry.area != target {
                return AreaStatus::Conflict;
            }
            if entry.area != target || entry.visible != next.is_some() {
                entry.area = target;
                entry.visible = next.is_some();
                entry.status = AreaStatus::Queued;
            }
            return entry.status;
        }
        if next.is_none() {
            return AreaStatus::Hidden;
        }
        if self.entries.len() >= MAX_AREAS {
            return AreaStatus::Full;
        }
        self.entries.push(Entry {
            area: target,
            visible: true,
            live: Live::default(),
            status: AreaStatus::Queued,
            missing: false,
            busy: false,
            log: None,
        });
        AreaStatus::Queued
    }
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry {
    unavailable: false,
    entries: Vec::new(),
});

/// # Safety
/// A non-null input must point to an aligned, readable MapArea for this call.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vickimod_core_map_area_v1(input: *const MapArea) -> u32 {
    let Some(area) = (unsafe { input.as_ref() }) else {
        return AreaStatus::Invalid as u32;
    };
    REGISTRY.lock().submit(*area) as u32
}

/// # Safety
/// Both non-null pointers must be readable, aligned MapArea values. A null
/// replacement withdraws the visible marker and preserves its geometry.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vickimod_core_update_map_area_v1(
    expected: *const MapArea,
    next: *const MapArea,
) -> u32 {
    let Some(area) = (unsafe { expected.as_ref() }) else {
        return AreaStatus::Invalid as u32;
    };
    REGISTRY
        .lock()
        .update(*area, unsafe { next.as_ref() }.copied()) as u32
}

pub(crate) fn disable() {
    REGISTRY.lock().unavailable = true;
}

fn publish(ctx: &Context, index: usize) {
    let (area, visible, mut live) = {
        let mut registry = REGISTRY.lock();
        let entry = &mut registry.entries[index];
        if !entry.pending() || entry.live.blip.is_some_and(|b| b.owner != ctx.owner) {
            return;
        }
        entry.busy = true;
        (entry.area, entry.visible, entry.live)
    };
    // No registry lock across a native call. A newer request may arrive
    // while the game is processing the old one.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // Sample only when entering the building style or creating a new
        // handle. Keep existing options stable during geometry checks.
        if area.style_hash() != AreaStyle::BuildingBlue as u32 {
            live.bank = None;
        } else if visible && live.blip.is_none_or(|b| b.style != area.style_hash()) {
            live.bank = blip_trace::published_bank(ctx.base);
        }
        live.apply(
            ctx.base,
            ctx.owner,
            area,
            visible,
            |rva, args| unsafe { call_native(ctx.base + rva, args)[0] as u32 },
            |handle| blip_trace::marker(ctx.base, handle),
        )
    }))
    .unwrap_or(Err("map operation panicked"));
    let mut registry = REGISTRY.lock();
    let entry = &mut registry.entries[index];
    entry.live = live;
    entry.busy = false;
    entry.status = if (area, visible) != (entry.area, entry.visible) {
        AreaStatus::Queued
    } else {
        result.unwrap_or(AreaStatus::Failed)
    };
    entry.log = Some(format!(
        "area={:08X} script={:08X} thread={} handle={:08X} style={:08X} bank={:08X} flags={:?} z={:.1}..{:.1} {result:?}",
        area.id(),
        ctx.owner.script,
        ctx.owner.id,
        live.blip.map_or(0, |b| b.handle),
        area.style_hash(),
        live.bank.map_or(0, |b| b.id),
        live.blip.map(|b| b.flags),
        area.bottom(),
        area.bottom() + area.height()
    ));
}

pub(crate) struct AreaPublisher {
    base: usize,
    ready_since: Option<u64>,
    next_check: u64,
    next_audit: u64,
    cursor: usize,
}

impl AreaPublisher {
    pub(crate) fn new(base: usize, size: usize) -> Result<Self, String> {
        if size != 0x0B06_D000
            || base.checked_add(size).is_none()
            || !blip_trace::supported(base)
            || HANDLERS
                .iter()
                .any(|&(hash, rva)| crate::game_thread::native_rva(hash) != Some(rva as u32))
            || CHECKS
                .iter()
                .any(|&(rva, bytes)| peek_bytes(base + rva, bytes.len()).as_deref() != Some(bytes))
        {
            return Err("unsupported map layout or handlers".into());
        }
        Ok(Self {
            base,
            ready_since: None,
            next_check: 0,
            next_audit: 0,
            cursor: 0,
        })
    }

    pub(crate) fn pause(&mut self) {
        self.ready_since = None;
        self.next_check = 0;
        self.next_audit = 0;
    }

    pub(crate) fn sample(&mut self, tick: u64) -> Option<String> {
        if tick < self.next_check {
            return None;
        }
        self.next_check = tick + 12;
        let mut registry = REGISTRY.lock();
        let entries = &mut registry.entries;
        if entries.is_empty() {
            return None;
        }
        let message = entries.iter_mut().find_map(|e| e.log.take());
        if tick.saturating_sub(*self.ready_since.get_or_insert(tick)) < 120 {
            return message;
        }
        if !entries
            .iter()
            .any(|e| e.status == AreaStatus::Queued || e.live.blip.is_some())
        {
            return message;
        }
        let audit = tick >= self.next_audit;
        if !audit && !entries.iter().any(|e| e.status == AreaStatus::Queued) {
            return message;
        }
        if !blip_trace::map_ready(self.base) {
            return message;
        }
        if audit {
            self.next_audit = tick + 120;
        }
        for entry in entries.iter_mut() {
            if !entry.busy
                && (audit || entry.status == AreaStatus::Queued)
                && let Some(blip) = entry.live.blip
            {
                entry.observe(blip_trace::marker(self.base, blip.handle));
            }
        }
        for offset in 0..entries.len() {
            let index = (self.cursor + offset) % entries.len();
            let entry = &entries[index];
            if entry.pending() {
                if script_context::offer(entry.live.blip.map(|b| b.owner), index, publish) {
                    self.cursor = (index + 1) % entries.len();
                }
                break;
            }
        }
        message
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;
    #[test]
    fn polygon_layout() {
        assert_eq!(offset_of!(Polygon, array), 8);
        assert_eq!(offset_of!(Polygon, bottom), 0x10);
        assert_eq!(offset_of!(Polygon, height), 0x14);
        assert_eq!(offset_of!(PointArray, len), 8);
        assert_eq!(offset_of!(PointArray, stride), 0x10);
        assert_eq!(offset_of!(PointArray, points), 0x28);
        assert_eq!(KIND[6], 0x149E_6988);
    }

    fn square(channel: u32, key: u32, style: AreaStyle) -> MapArea {
        MapArea::footprint(
            channel,
            key,
            style,
            &[[1., 1.], [2., 1.], [2., 2.], [1., 2.]],
            2.,
            5.,
        )
        .unwrap()
    }

    #[test]
    fn independent_modules_share_a_bounded_idempotent_queue() {
        use AreaStatus::*;
        let mut queue = Registry::default();
        let a = square(1, 7, AreaStyle::Compound);
        let b = square(2, 7, AreaStyle::Jewelry);
        assert_eq!(queue.submit(a), Queued);
        assert_eq!(queue.submit(a), Queued);
        assert_eq!(queue.submit(b), Queued);
        assert_eq!(queue.entries.len(), 2);
        assert_eq!(queue.submit(square(1, 7, AreaStyle::Jewelry)), Conflict);
        queue.entries[0].status = Failed;
        queue.entries[1].status = Created;
        assert_eq!(queue.submit(a), Failed);
        assert_eq!(queue.submit(b), Created);
        for key in 10..(10 + MAX_AREAS as u32 - 2) {
            assert_eq!(queue.submit(square(1, key, AreaStyle::Compound)), Queued);
        }
        assert_eq!(queue.submit(square(3, 7, AreaStyle::Compound)), Full);
        assert_eq!(queue.submit(b), Created);
    }

    #[test]
    fn requests_coalesce_without_stale_updates_or_duplicate_recovery() {
        use AreaStatus::*;
        let mut registry = Registry::default();
        let first = square(1, 9, AreaStyle::Compound);
        let second = first.with_style(AreaStyle::Jewelry);
        assert_eq!(registry.submit(first), Queued);
        assert_eq!(registry.update(first, Some(second)), Queued);
        assert_eq!(registry.update(first, None), Conflict);
        assert_eq!(registry.update(second, None), Queued);
        assert_eq!(registry.submit(second), Queued);
        assert_eq!(registry.entries.len(), 1);
        let entry = &mut registry.entries[0];
        entry.status = Created;
        entry.live.blip = Some(Blip {
            handle: 123,
            owner: script_context::test_owner(42),
            style: second.style_hash(),
            flags: [false; 2],
            removing: false,
        });
        entry.observe(Some(Marker::Missing));
        entry.observe(None);
        entry.observe(Some(Marker::Missing));
        assert_eq!(entry.status, Created);
        entry.observe(Some(Marker::Present(first.id())));
        assert!(entry.live.blip.is_some());
        entry.observe(Some(Marker::Missing));
        entry.observe(Some(Marker::Missing));
        assert!(entry.live.blip.is_none());
        assert!(entry.pending());
    }

    #[test]
    fn create_then_publish_only_verified_polygon() {
        let request = square(1, 7, AreaStyle::BuildingBlue);
        let id = request.id();
        // Simulate the two registry headers and game-owned area/shape.
        let mut registry = [0usize; 20];
        let base = registry.as_ptr() as usize - SCRIPT_AREAS;
        let map = (MAP_AREAS - SCRIPT_AREAS) / 8;
        let mut row = [0usize; 2];
        registry[map] = 1;
        registry[map + 1] = row.as_ptr() as usize;
        let mut shape = [0u64; 6];
        let area = [0usize, 0, 0, shape.as_ptr() as usize];
        let mut calls = vec![];
        let owner = script_context::test_owner(42);
        let mut live = Live::default();
        let result = live.apply(
            base,
            owner,
            request,
            true,
            |rva, args| {
                calls.push(rva);
                match rva {
                    CREATE => {
                        assert_eq!(args[0], id as u64);
                        let p = unsafe { &*(args[1] as *const Polygon) };
                        assert_eq!(&p.array.points[..p.array.len as usize], request.points());
                        row[0] = id as usize;
                        row[1] = area.as_ptr() as usize;
                        shape[0] = (base + POLY_VTABLE) as u64;
                        shape[2] = request.points().len() as u64;
                        shape[5] = p.bottom.to_bits() as u64 | ((p.height.to_bits() as u64) << 32);
                        id
                    }
                    ADD => {
                        assert_eq!(args, &[0x15EA_34C9, id as u64, 0, 0]);
                        123
                    }
                    _ => unreachable!(),
                }
            },
            |_| unreachable!(),
        );
        assert_eq!(result, Ok(AreaStatus::Created));
        assert_eq!(calls, [CREATE, ADD]);
        assert_eq!(
            write_shape(base, &request, None, &mut |_, _| panic!("duplicate")).err(),
            Some("area ID already occupied")
        );
        let green = request.with_style(AreaStyle::Jewelry);
        let probe = |_| Some(Marker::Present(id));
        // Never dispatch for another owner or a recycled handle.
        assert!(
            live.apply(
                base,
                script_context::test_owner(43),
                green,
                true,
                |_, _| panic!("foreign script"),
                probe
            )
            .is_err()
        );
        assert!(
            live.apply(
                base,
                owner,
                green,
                true,
                |_, _| panic!("foreign handle"),
                |_| Some(Marker::Present(99))
            )
            .is_err()
        );

        let mut change = |rva, args: &[u64]| match rva {
            EXISTS => {
                assert_eq!(args, [123]);
                1
            }
            SET_STYLE => {
                assert_eq!(args, [123, green.style_hash() as u64]);
                1
            }
            REMOVE => {
                let handle = unsafe { &mut *(args[0] as *mut u32) };
                assert_eq!(*handle, 123);
                *handle = 0;
                0
            }
            _ => panic!("unexpected call {rva:x}"),
        };
        assert_eq!(
            live.apply(base, owner, green, true, &mut change, probe),
            Ok(AreaStatus::Created)
        );
        assert_eq!(live.blip.unwrap().style, green.style_hash());
        assert_eq!(
            live.apply(base, owner, green, false, &mut change, probe),
            Ok(AreaStatus::Queued)
        );
        assert!(live.blip.unwrap().removing);
        let mut queue = Registry::default();
        queue.submit(green);
        queue.update(green, None);
        let entry = &mut queue.entries[0];
        entry.live = live;
        entry.observe(probe(123));
        assert!(!entry.pending());
        entry.observe(Some(Marker::Missing));
        assert_eq!(entry.status, AreaStatus::Hidden);
        assert!(entry.live.blip.is_none());
        assert_eq!(
            entry.live.apply(
                base,
                owner,
                green,
                true,
                |rva, _| {
                    assert_eq!(rva, ADD);
                    123
                },
                probe
            ),
            Ok(AreaStatus::Created)
        );

        // Swapping a stock style for a building with different ADD flags
        // must retire the previous marker before reusing the polygon.
        entry.live.bank = Some(blip_trace::BankPolygon {
            id: 1,
            flags: [true, false],
        });
        entry.visible = true;
        assert_eq!(
            entry
                .live
                .apply(base, owner, request, true, &mut change, probe),
            Ok(AreaStatus::Queued)
        );
        entry.observe(Some(Marker::Missing));
        assert_eq!(
            entry.live.apply(
                base,
                owner,
                request,
                true,
                |rva, args| {
                    assert_eq!(rva, ADD);
                    assert_eq!(args, [0x15EA_34C9, id as u64, 1, 0]);
                    123
                },
                probe
            ),
            Ok(AreaStatus::Created)
        );

        let resized = MapArea::footprint(
            1,
            7,
            AreaStyle::Compound,
            &[[0., 0.], [2., 0.], [1., 2.]],
            2.,
            5.,
        )
        .unwrap();
        entry.visible = true;
        assert_eq!(
            entry.live.apply(base, owner, resized, true, change, probe),
            Ok(AreaStatus::Queued)
        );
        entry.observe(Some(Marker::Missing));
        assert_eq!(
            entry.live.apply(
                base,
                owner,
                resized,
                true,
                |rva, args| match rva {
                    SET_SHAPE => {
                        assert_eq!(args[0], id as u64);
                        shape[2] = 3;
                        1
                    }
                    ADD => 456,
                    _ => panic!("unexpected re-registration"),
                },
                probe
            ),
            Ok(AreaStatus::Created)
        );
        assert_eq!(entry.live.blip.unwrap().handle, 456);

        row[0] = 0;
        shape[2] = 3;
        assert_eq!(
            write_shape(base, &request, None, &mut |rva, _| {
                assert_eq!(rva, CREATE);
                row[0] = id as usize;
                id
            })
            .err(),
            Some("polygon readback failed")
        );
        std::hint::black_box((registry, row, shape, area));
    }

    #[test]
    #[ignore = "requires local v1.0.2.1 executable"]
    fn verify_local_map_area_sites() {
        let exe = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let (code, _) = crate::natives::pe_sections(&exe, true).unwrap();
        for &(rva, bytes) in CHECKS {
            assert!(
                code.iter().any(|&(start, data)| rva >= start
                    && data.get(rva - start..rva - start + bytes.len()) == Some(bytes)),
                "site {rva:x}"
            );
        }
        let natives = crate::natives::Natives::scan_pe_file(&exe);
        for (hash, rva) in HANDLERS {
            assert_eq!(natives.find(hash), Some(rva as u32), "handler {hash:x}");
        }
    }
}
