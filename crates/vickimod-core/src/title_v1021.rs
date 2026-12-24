//! Verified `GTA6.Xbox.v1.0.2.1` (`game_scarlett_master.exe`) RVAs and layouts.

use vickimod_sdk::abi::GameClockSnapshot;
use vickimod_sdk::math::Vec3;

use crate::memory::peek_val;

pub const RVA_CLOCK: usize = 0xAB5_CDC0;
pub const RVA_CLOCK_PAUSED: usize = 0x7F0_28B3;
pub const RVA_FRAME_DT: usize = 0xABB_EF4C;
pub const RVA_ON_MISSION: usize = 0x9E4_0E38;
pub const RVA_SCRIPT_MUTEX: usize = 0xAAD_44E0;
pub const RVA_LOCK_MUTEX: usize = 0x000_4B40;
pub const RVA_UNLOCK_MUTEX: usize = 0x4D9_DAB0;
pub const RVA_EPOCH_SECONDS: usize = 0x535_1DC0;
pub const RVA_CONDITION_IS_ACTIVE: usize = 0x00F_CE80;
pub const RVA_GAMEPLAY_DIRECTOR: usize = 0x099F_ECE8;
pub const RVA_DIRECTOR: usize = 0x098C_14E8;
pub const RVA_GAMEPLAY_VTABLE: usize = 0x065B_6020;
pub const RVA_ACTIVE_CAMERA: usize = 0x098C_1580;
pub const RVA_VM_DISPATCH: usize = 0x3DE_5E47;
pub const RVA_PLAYER_VEHICLE: usize = 0x4DD_7540;

pub const RVA_TICK_OVERTIME: usize = 0x237_1B40;
pub const ENTRY_TICK_OVERTIME: &[u8] = &[0x41, 0x56, 0x56, 0x57, 0x53];

pub const RVA_SAVE_CLOCK: usize = 0x288_0CB0;
pub const ENTRY_SAVE_CLOCK: &[u8] = &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28];

pub const RVA_LOAD_CLOCK: usize = 0x288_0D50;
pub const ENTRY_LOAD_CLOCK: &[u8] = &[0x56, 0x48, 0x83, 0xEC, 0x20];

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct RawDateTime {
    pub weekday: i32,
    pub day: i32,
    pub month: i32,
    pub year: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
    pub ms: i32,
}

const _: () = assert!(size_of::<RawDateTime>() == 32);

impl RawDateTime {
    pub fn is_valid(&self) -> bool {
        (1970..2600).contains(&self.year)
            && (0..12).contains(&self.month)
            && (1..=31).contains(&self.day)
            && (0..24).contains(&self.hour)
            && (0..60).contains(&self.minute)
            && (0..60).contains(&self.second)
    }

    pub fn approx_epoch_seconds(&self) -> i64 {
        let years = i64::from(self.year - 1970);
        let approx_days = years * 365 + i64::from(self.month) * 30 + i64::from(self.day - 1);
        approx_days * 86_400
            + i64::from(self.hour) * 3_600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
    }
}

pub fn read_clock_snapshot(title_base: usize) -> Option<GameClockSnapshot> {
    if title_base == 0 {
        return None;
    }
    let dt = peek_val::<RawDateTime>(title_base + RVA_CLOCK)?;
    if !dt.is_valid() {
        return None;
    }
    let on_mission = peek_val::<u8>(title_base + RVA_ON_MISSION).unwrap_or(0) != 0;
    let clock_paused = peek_val::<u8>(title_base + RVA_CLOCK_PAUSED).unwrap_or(0) != 0;
    let frame_dt = peek_val::<f32>(title_base + RVA_FRAME_DT).unwrap_or(0.016);

    Some(GameClockSnapshot {
        valid: true,
        on_mission,
        clock_paused,
        hour: dt.hour,
        minute: dt.minute,
        second: dt.second,
        epoch_seconds: dt.approx_epoch_seconds(),
        frame_dt,
    })
}

pub fn read_clock_snapshot_fast(title_base: usize, image_size: usize) -> Option<GameClockSnapshot> {
    if image_size < 64 * 1024 * 1024 {
        return read_clock_snapshot(title_base);
    }
    let dt =
        unsafe { crate::memory::read_in_image::<RawDateTime>(title_base, image_size, RVA_CLOCK) }?;
    if !dt.is_valid() {
        return None;
    }
    let on_mission =
        unsafe { crate::memory::read_in_image::<u8>(title_base, image_size, RVA_ON_MISSION) }
            .unwrap_or(0)
            != 0;
    let clock_paused =
        unsafe { crate::memory::read_in_image::<u8>(title_base, image_size, RVA_CLOCK_PAUSED) }
            .unwrap_or(0)
            != 0;
    let frame_dt =
        unsafe { crate::memory::read_in_image::<f32>(title_base, image_size, RVA_FRAME_DT) }
            .unwrap_or(0.016);

    Some(GameClockSnapshot {
        valid: true,
        on_mission,
        clock_paused,
        hour: dt.hour,
        minute: dt.minute,
        second: dt.second,
        epoch_seconds: dt.approx_epoch_seconds(),
        frame_dt,
    })
}

/// Reads the gameplay director translation in its local coordinate space from `v1.0.2.1` memory,
/// validating the gameplay director vtable and Leonida world coordinate bounds.
pub fn read_gameplay_camera_pos(title_base: usize) -> Option<Vec3> {
    if title_base == 0 {
        return None;
    }
    let director = peek_val::<usize>(title_base + RVA_GAMEPLAY_DIRECTOR)?;
    if director == 0 || peek_val::<usize>(director)? != title_base + RVA_GAMEPLAY_VTABLE {
        return None;
    }
    let xyz = peek_val::<[f32; 3]>(director + 0x180 + 0x30)?;
    if !xyz.iter().all(|v| v.is_finite()) {
        return None;
    }
    if !(-25_000.0..=25_000.0).contains(&xyz[0])
        || !(-25_000.0..=25_000.0).contains(&xyz[1])
        || !(-2_000.0..=5_000.0).contains(&xyz[2])
    {
        return None;
    }
    Some(Vec3::new(xyz[0], xyz[1], xyz[2]))
}
