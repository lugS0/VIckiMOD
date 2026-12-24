//! Native world chevrons. Reserve slots for races, never edit shared materials.
use crate::memory::peek_val;
use vickimod_sdk::{features::Arrow, math::Vec3};
const SLOTS: usize = 0x914b7e0;
#[repr(C, align(16))]
struct Icon {
    kind: u32,
    pad: [u32; 3],
    forward: [f32; 4],
    up: [f32; 4],
    right: [f32; 4],
    position: [f32; 4],
}
#[repr(C)]
struct States {
    capacity: u32,
    count: u32,
    data: *const u32,
    flag: u8,
    pad: [u8; 7],
}
fn vector(p: Vec3) -> [f32; 4] {
    [p.x, p.y, p.z, 0.]
}
impl Icon {
    fn road(a: Arrow) -> Option<Self> {
        if !super::sane(a.at) || !super::sane(a.direction) {
            return None;
        }
        let horizontal = a.direction.x.hypot(a.direction.y);
        if horizontal < 0.01 {
            return None;
        }
        let x = a.direction.x / horizontal;
        let y = a.direction.y / horizontal;
        let slope = (a.direction.z / horizontal).clamp(-0.46, 0.46);
        let scale = 1. / (1. + slope * slope).sqrt();
        Some(Self {
            kind: 0xc7928b7e,
            pad: [0; 3],
            forward: vector(Vec3::new(x, y, slope).scale(scale)),
            up: vector(Vec3::new(-x * slope, -y * slope, 1.).scale(scale)),
            right: [y, -x, 0., 0.],
            position: [a.at.x, a.at.y, a.at.z + 0.32, a.at.x],
        })
    }
}
struct Live {
    slot: i32,
    at: Vec3,
    dir: Vec3,
    definition: usize,
}
impl Live {
    fn owns(&self, base: usize) -> bool {
        let addr = base + SLOTS + self.slot as usize * 0x150;
        peek_val::<usize>(addr) == Some(self.definition)
            && peek_val::<[f32; 3]>(addr + 0x120)
                .is_some_and(|[x, y, z]| self.at.distance(Vec3::new(x, y, z)) < 0.01)
    }
    fn remove(&self, base: usize) {
        if !self.owns(base) {
            return;
        }
        unsafe {
            let remove: unsafe extern "system" fn(i32, u8, u32, u8) =
                std::mem::transmute(base + 0x39f4620);
            remove(self.slot, 0, 0, 1);
        }
    }
    fn create(base: usize, a: Arrow) -> Option<Self> {
        let desc = Icon::road(a)?;
        if peek_val::<u32>(base + 0x914b3d0)? >= 128 || peek_val::<u32>(base + 0x914b5d8)? >= 96 {
            return None;
        }
        let state = 0xb68b7ff0;
        let states = States {
            capacity: 1,
            count: 1,
            data: &state,
            flag: 0,
            pad: [0; 7],
        };
        unsafe {
            let create: unsafe extern "system" fn(*const Icon) -> i32 =
                std::mem::transmute(base + 0x39f9760);
            let show: unsafe extern "system" fn(i32, *const States) =
                std::mem::transmute(base + 0x39f4780);
            let size: unsafe extern "system" fn(i32, f32, i32) =
                std::mem::transmute(base + 0x39f9e60);
            let slot = create(&desc);
            if !(0..128).contains(&slot) {
                return None;
            }
            show(slot, &states);
            size(slot, 2., 0);
            let definition =
                peek_val::<usize>(base + SLOTS + slot as usize * 0x150).filter(|x| *x != 0)?;
            Some(Self {
                slot,
                at: Vec3::new(a.at.x, a.at.y, desc.position[2]),
                dir: a.direction,
                definition,
            })
        }
    }
}
#[derive(Default)]
pub(super) struct Trail(Vec<Live>);
impl Trail {
    pub fn clear(&mut self, base: usize) {
        for icon in self.0.drain(..) {
            icon.remove(base)
        }
    }
    pub fn render(&mut self, base: usize, want: &[Arrow]) {
        let mut taken = [false; vickimod_sdk::features::ARROWS];
        self.0.retain(|icon| {
            if !icon.owns(base) {
                return false;
            }
            if let Some(i) = want.iter().enumerate().position(|(i, a)| {
                !taken[i] && icon.at.distance(a.at) < 3. && icon.dir.distance(a.direction) < 0.4
            }) {
                taken[i] = true;
                true
            } else {
                icon.remove(base);
                false
            }
        });
        for (_, a) in want.iter().enumerate().filter(|(i, _)| !taken[*i]).take(12) {
            if let Some(icon) = Live::create(base, *a) {
                self.0.push(icon)
            } else {
                break;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn road_basis() {
        assert_eq!(size_of::<Icon>(), 80);
        assert!(Icon::road(Arrow::default()).is_none());
        let i = Icon::road(Arrow {
            at: Vec3::ZERO,
            direction: Vec3::new(1., 0., 0.),
        })
        .unwrap();
        assert_eq!(i.forward, [1., 0., 0., 0.]);
        assert_eq!(i.up, [0., 0., 1., 0.]);
        assert_eq!(i.right, [0., -1., 0., 0.]);
    }
}
