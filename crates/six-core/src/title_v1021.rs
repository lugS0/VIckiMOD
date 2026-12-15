//! Verified `GTA6.Xbox.v1.0.2.1` (`game_scarlett_master.exe`) RVAs and layouts.

use six_sdk::abi::GameClockSnapshot;

use crate::memory::peek_val;

pub const RVA_CLOCK: usize = 0xAB5_CDC0;
pub const RVA_CLOCK_PAUSED: usize = 0x7F0_28B3;
pub const RVA_FRAME_DT: usize = 0xABB_EF4C;
pub const RVA_ON_MISSION: usize = 0x9E4_0E38;
pub const RVA_SCRIPT_MUTEX: usize = 0xAAD_44E0;
pub const RVA_EPOCH_SECONDS: usize = 0x535_1DC0;
pub const RVA_CONDITION_IS_ACTIVE: usize = 0x00F_CE80;
pub const RVA_GAMEPLAY_DIRECTOR: usize = 0x099F_ECE8;
pub const RVA_ACTIVE_CAMERA: usize = 0x098C_1580;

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
