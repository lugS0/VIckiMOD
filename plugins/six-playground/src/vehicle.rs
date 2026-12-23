//! Local F11 only. Only the most recently observed vehicle model can be
//! requested, and only the entity returned for our tag can be removed.
use six_sdk::{abi::SixCoreApiV1, world::Frame};
use std::time::{Duration, Instant};
#[derive(Default)]
pub struct Demo {
    model: Option<(u64, u32)>,
    pending: Option<(u64, u32)>,
    owned: Option<u32>,
    armed: Option<Instant>,
    serial: u32,
}
impl Demo {
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.armed.is_some()
    }
    pub fn reset(&mut self) {
        self.model = None;
        self.owned = None;
        self.pending = None;
        self.armed = None;
    }
    pub fn poll(&mut self, api: &SixCoreApiV1, f: Frame) -> Option<&'static str> {
        if let Some(v) = f.vehicle
            && v.model != 0
            && v.entity != 0
            && self.owned != Some(v.entity)
        {
            self.model = Some((v.model, v.entity));
        }
        let (tag, source) = self.pending?;
        let mut entity = 0;
        let status = unsafe { (api.poll_vehicle_spawn_result)(tag, &mut entity) };
        if status == 0 {
            return None;
        }
        self.pending = None;
        if status == 1 && entity != 0 && entity != source {
            self.owned = Some(entity);
            return Some("Vehicle created. Exit before cleanup");
        }
        Some("No owned vehicle returned")
    }
    pub fn disarm(&mut self) {
        self.armed = None;
    }
    pub fn create(&mut self, api: &SixCoreApiV1, f: Frame) -> &'static str {
        if self.owned.is_some() || self.pending.is_some() {
            return "One demo vehicle at a time";
        }
        if f.interior || f.vehicle.is_some() || f.mission {
            return "Stand outdoors on foot in free roam";
        }
        let Some((model, source)) = self.model else {
            return "First enter and exit a vehicle";
        };
        if !self
            .armed
            .take()
            .is_some_and(|at| at.elapsed() < Duration::from_secs(6))
        {
            self.armed = Some(Instant::now());
            return "Clear 10 m ahead, then Enter again";
        }
        self.serial = self.serial.wrapping_add(1);
        let tag = 0x5349585000000000 | u64::from(self.serial);
        if unsafe { (api.request_vehicle_spawn)(tag, model, f.ahead(8.), f.heading) } {
            self.pending = Some((tag, source));
            "Waiting for vehicle"
        } else {
            "Vehicle request unavailable"
        }
    }
    pub fn remove(&mut self, api: &SixCoreApiV1, f: Frame) -> &'static str {
        if f.vehicle.is_some() {
            return "Exit the vehicle first";
        }
        let Some(id) = self.owned else {
            return "No demo vehicle to remove";
        };
        if unsafe { (api.despawn_vehicle_by_id)(id) } {
            self.owned = None;
            "Removal queued"
        } else {
            "Removal unavailable"
        }
    }
}
