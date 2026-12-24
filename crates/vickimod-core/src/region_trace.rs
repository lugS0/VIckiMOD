//! Optional, read-only diagnostics for the v1.0.2.1 native region colour table.
//! Run from the existing game thread sample. Never register or remove a blip.

use crate::{game_thread::InteriorSample, host::CoreHost, memory::peek_bytes, memory::peek_val};
use std::time::{Duration, Instant};
use vickimod_sdk::math::Vec3;

const MANAGER_SLOT: usize = 0x07BC_7EA0;
const GROUP_BYTES: usize = 0x90;
const MAX_GROUPS: usize = 512;

fn supported(base: usize, size: usize) -> bool {
    // Check both the global pointer accessor and the paired key/colour stores.
    size >= MANAGER_SLOT + 8
        && base.checked_add(size).is_some()
        && peek_val::<[u8; 8]>(base + 0x008B_80D0)
            == Some([0x48, 0x8b, 0x05, 0xc9, 0xfd, 0x30, 0x07, 0xc3])
        && peek_val::<[u8; 9]>(base + 0x02A7_F618)
            == Some([0x89, 0x7c, 0xc1, 0x10, 0x44, 0x89, 0x5c, 0xc1, 0x14])
}

fn decode(bytes: &[u8], count: usize) -> Option<Vec<(u32, u32)>> {
    if !bytes.len().is_multiple_of(GROUP_BYTES) || count > bytes.len() / GROUP_BYTES * 16 {
        return None;
    }
    let mut entries = Vec::with_capacity(count);
    for group in bytes.as_chunks::<GROUP_BYTES>().0 {
        for (&tag, pair) in group[..16].iter().zip(group[16..].as_chunks::<8>().0) {
            if tag < 0x80 {
                let id = u32::from_le_bytes(pair[..4].try_into().ok()?);
                let colour = u32::from_le_bytes(pair[4..].try_into().ok()?);
                entries.push((id, colour));
            }
        }
    }
    entries.sort_unstable();
    (entries.len() == count && entries.windows(2).all(|w| w[0].0 != w[1].0)).then_some(entries)
}

fn snapshot(slot: usize) -> Option<Vec<(u32, u32)>> {
    let manager = peek_val::<usize>(slot)?;
    if manager < 0x10000 {
        return None;
    }
    let header = manager.checked_add(0xa8)?;
    let fields @ [groups, count, lo, hi] = peek_val::<[u32; 4]>(header)?;
    let groups = groups as usize;
    if groups == 0 {
        return (count == 0).then(Vec::new);
    }
    if !groups.is_power_of_two() || groups > MAX_GROUPS {
        return None;
    }
    let table = lo as usize | ((hi as usize) << 32);
    let bytes = peek_bytes(table, groups * GROUP_BYTES)?;
    if peek_val::<[u32; 4]>(header)? != fields || peek_val::<usize>(slot)? != manager {
        return None;
    }
    decode(&bytes, count as usize)
}

#[derive(Default)]
pub(crate) struct Trace {
    slot: usize,
    blips: Option<crate::blip_trace::BlipTrace>,
    last: Option<Instant>,
    previous: Option<Vec<(u32, u32)>>,
    available: bool,
    previous_interior: Option<InteriorSample>,
}

impl Trace {
    pub(crate) fn start(host: &CoreHost, base: usize, size: usize) -> Option<Self> {
        if !supported(base, size) {
            host.log(1, "region_trace unsupported title layout");
            return None;
        }
        let blips = crate::blip_trace::BlipTrace::start(base);
        if blips.is_none() {
            host.log(
                1,
                "region_trace unsupported blip layout, sampling regions only",
            );
        }
        host.log(2, "region_trace enabled, waiting for player coordinates");
        Some(Self {
            slot: base + MANAGER_SLOT,
            blips,
            ..Self::default()
        })
    }

    pub(crate) fn sample(
        &mut self,
        tick: u64,
        pos: Vec3,
        wanted: u8,
        interior: Option<InteriorSample>,
    ) -> Option<String> {
        // Do not lose a quick door crossing between the larger map snapshots.
        let changed = self.previous_interior != interior;
        self.previous_interior = interior;
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
        {
            return changed.then(|| {
                format!(
                    "native_interior tick={tick} xyz={:.2},{:.2},{:.2} {}",
                    pos.x,
                    pos.y,
                    pos.z,
                    describe_interior(interior)
                )
            });
        }
        self.last = Some(Instant::now());
        let mut line = format!(
            "region_trace tick={tick} xyz={:.2},{:.2},{:.2} wanted={wanted}",
            pos.x, pos.y, pos.z
        );
        self.append_regions(&mut line);
        if let Some(blips) = &mut self.blips {
            blips.append(&mut line, pos);
        }
        line.push(' ');
        line.push_str(&describe_interior(interior));
        Some(line)
    }

    fn append_regions(&mut self, line: &mut String) {
        let Some(entries) = snapshot(self.slot) else {
            self.available = false;
            line.push_str(" table unavailable or changing");
            return;
        };
        use std::fmt::Write;
        let _ = write!(line, " count={}", entries.len());
        if !self.available || self.previous.as_ref() != Some(&entries) {
            for (id, colour) in &entries {
                let _ = write!(line, " {id:08X}={colour:08X}");
            }
            self.previous = Some(entries);
        } else {
            line.push_str(" unchanged");
        }
        self.available = true;
    }
}

fn describe_interior(interior: Option<InteriorSample>) -> String {
    match interior {
        Some(s) => format!(
            "collision_id={:08X} entity_interior={:08X} room_key={:08X} confirmed={}",
            s.collision,
            s.entity,
            s.room,
            s.confirmed()
        ),
        None => "interior=unavailable".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_include_position_and_wanted_even_when_the_table_is_unavailable() {
        let mut trace = Trace::default();
        let line = trace.sample(123, Vec3::ZERO, 2, None).unwrap();
        assert!(line.contains("tick=123 xyz=0.00,0.00,0.00 wanted=2 table unavailable"));
        assert!(trace.sample(124, Vec3::ZERO, 2, None).is_none());
        let inside = Some(InteriorSample {
            collision: 42,
            entity: 42,
            room: 17,
        });
        let line = trace.sample(125, Vec3::ZERO, 2, inside).unwrap();
        assert!(line.contains("room_key=00000011 confirmed=true"));
        assert!(trace.sample(126, Vec3::ZERO, 2, inside).is_none());
    }

    #[test]
    fn reads_sparse_groups_and_skips_vacant_slots() {
        let mut data = [0x80; 2 * GROUP_BYTES];
        for (group, index, id) in [(0, 15, 42u32), (GROUP_BYTES, 2, 3)] {
            data[group + index] = 0x7f;
            let offset = group + 16 + index * 8;
            data[offset..offset + 4].copy_from_slice(&id.to_le_bytes());
            data[offset + 4..offset + 8].copy_from_slice(&0xff00aa22u32.to_le_bytes());
        }
        assert_eq!(
            decode(&data, 2),
            Some(vec![(3, 0xff00aa22), (42, 0xff00aa22)])
        );
        assert_eq!(decode(&data, 1), None);
        assert_eq!(decode(&data[1..], 2), None);
    }

    #[test]
    fn reads_a_synthetic_manager_and_rejects_bad_sizes() {
        let table = [0x80u8; GROUP_BYTES];
        let mut manager = [0usize; 23];
        manager[21] = 1;
        manager[22] = table.as_ptr() as usize;
        let ptr = manager.as_ptr() as usize;
        let slot = &ptr as *const usize as usize;
        assert_eq!(snapshot(slot), Some(vec![]));
        manager[21] = MAX_GROUPS * 2;
        std::hint::black_box(&manager);
        assert_eq!(snapshot(slot), None);
    }
}
