//! F11 and managed validation. Only the most recently observed vehicle model can be
//! requested, and only the entity returned for our tag can be removed.
use std::time::{Duration, Instant};
use vickimod_sdk::{abi::VickiModCoreApiV1, world::Frame};
#[derive(Default)]
pub struct Demo {
    model: Option<(u64, u32)>,
    pending: Option<(u64, u32)>,
    owned: Option<u32>,
    armed: Option<Instant>,
    serial: u32,
    state: u32,
    position: Option<vickimod_sdk::math::Vec3>,
    removing: bool,
    driven: bool,
}
impl Demo {
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.armed.is_some()
    }
    pub fn reset(&mut self) {
        self.state = 0;
        self.driven = false;
        self.removing = false;
        self.position = None;
        self.model = None;
        self.owned = None;
        self.pending = None;
        self.armed = None;
    }
    pub fn poll(&mut self, api: &VickiModCoreApiV1, f: Frame) -> Option<&'static str> {
        if let Some(v) = f.vehicle
            && v.model != 0
            && v.entity != 0
            && self.owned != Some(v.entity)
        {
            self.model = Some((v.model, v.entity));
        }
        if let Some(id) = self.owned {
            self.driven |= f.vehicle.is_some_and(|v| v.entity == id);
            let (state, pos) = self.query(id, false);
            self.state = state;
            self.position = (state == 1).then_some(pos);
            if state == 3 {
                self.owned = None;
                self.removing = false;
                return Some("Test vehicle ID released. Check the scene");
            }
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
    pub fn create(&mut self, api: &VickiModCoreApiV1, f: Frame) -> &'static str {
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
        self.submit(api, f, model, source)
    }
    fn submit(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Frame,
        model: u64,
        source: u32,
    ) -> &'static str {
        self.state = 0;
        self.driven = false;
        self.position = None;
        self.serial = self.serial.wrapping_add(1);
        let tag = 0x56494d5000000000 | u64::from(self.serial);
        if unsafe { (api.request_vehicle_spawn)(tag, model, f.ahead(8.), f.heading) } {
            self.pending = Some((tag, source));
            "Waiting for vehicle"
        } else {
            "Vehicle request unavailable"
        }
    }
    pub fn remove(&mut self, api: &VickiModCoreApiV1, f: Frame) -> &'static str {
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
impl Demo {
    fn query(&self, id: u32, remove: bool) -> (u32, vickimod_sdk::math::Vec3) {
        let mut point = vickimod_sdk::math::Vec3::ZERO;
        let status = super::controls::vehicle(
            0x56494d5000000000 | u64::from(self.serial),
            id,
            remove,
            &mut point,
        );
        (status, point)
    }
    pub fn target(&self) -> Option<vickimod_sdk::math::Vec3> {
        self.position
    }
    pub fn evidence(&self) -> serde_json::Value {
        serde_json::json!({"source":self.model.map(|m|m.1),"model":self.model.map(|m|m.0),
            "owned":self.owned,"position":self.position,"serial":self.serial,
            "driven":self.driven,"state":match (self.pending.is_some(),self.state){
                (true,_)=>"loading",(_,1)=>"present",(_,2)=>"removing",(_,3)=>"released",
                _ if self.owned.is_some()=>"unverified",_=>"idle"}})
    }
    pub fn managed(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Frame,
        act: super::Action,
    ) -> &'static str {
        use super::Action::*;
        match act {
            Spawnvehicle if self.owned.is_none() && self.pending.is_none() && self.serial < 8 => {
                let Some((model, source)) = self.model else {
                    return "Observe a vehicle first";
                };
                self.submit(api, f, model, source)
            }
            Removevehicle if !self.removing && self.state == 1 => {
                if let Some(id) = self.owned
                    && self.query(id, true).0 == 2
                {
                    self.removing = true;
                    return "Demo removal queued";
                }
                "No verified vehicle"
            }
            Entervehicle
                if self.state == 1
                    && self
                        .position
                        .is_some_and(|p| (1.3..=4.5).contains(&p.distance(f.position))) =>
            {
                super::controls::tap(1)
            }
            Exitvehicle if f.vehicle.is_some() => super::controls::tap(1),
            _ => "Check vehicle ownership and distance",
        }
    }
}
