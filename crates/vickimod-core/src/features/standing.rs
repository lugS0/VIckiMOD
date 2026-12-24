//! Story stats on the game thread. The game owns all persistence and bounds.
use super::{EPOCH, Game, Handlers, Sites};
use parking_lot::Mutex;
use std::sync::atomic::Ordering;
use vickimod_sdk::{
    features::{Standing, StoryPolicy},
    hash::joaat_ci,
};
const SCORE: usize = 0x4502060;
const BREAKS: usize = 0x4501fa0;
const SET_SCORE: usize = 0x4508d50;
const SET_BREAKS: usize = 0x4508c60;
const LOVE: usize = 0x45018b0;
const SET_LOVE: usize = 0x4508950;
const LOCKED: usize = 0x45036b0;
const SUPPRESSED: usize = 0x4503840;
const FADE: usize = 0x3cd4910;
const LOADING: usize = 0x3cce040;
pub(super) const HANDLERS: Handlers = &[
    (0xDBC5FD94E329B1B7, SCORE),
    (0x8E7E5529D775CC9F, BREAKS),
    (0x4FA3A918D3A62600, SET_SCORE),
    (0xB99BA0E3611EFFBB, SET_BREAKS),
    (0x90E741FD01D39097, LOVE),
    (0xE511D254B392363D, SET_LOVE),
    (0x7FDE211BF54D8DD8, LOCKED),
    (0xD91F18C8268DCF73, SUPPRESSED),
    (0x20D007B80AB8D37F, FADE),
    (0x6F9A64F38E2B40A7, LOADING),
];
pub(super) const SITES: Sites = &[
    (0x2851bde, &[0x48, 0x8b, 0x0d, 0xc3, 0x9b, 0x0f, 8]),
    (0x2851c04, &[0x44, 0x8b, 0x81, 0x8c, 1, 0, 0]),
    (0x2851c1a, &[0x8b, 0x91, 0x88, 1, 0, 0]),
];
#[derive(Default)]
struct Monitor {
    epoch: u64,
    generation: u64,
    ready: u8,
    failures: [u8; 3],
}
static STATE: Mutex<Monitor> = Mutex::new(Monitor {
    epoch: 0,
    generation: 0,
    ready: 0,
    failures: [0; 3],
});
impl Monitor {
    fn ready(&mut self, epoch: u64, valid: bool) -> bool {
        if !valid || epoch != self.epoch {
            self.epoch = epoch;
            self.generation = self.generation.wrapping_add(1);
            self.ready = 0;
            self.failures = [0; 3];
            return false;
        }
        self.ready = self.ready.saturating_add(1);
        self.ready >= 10
    }
}
fn valid_score(value: f32) -> bool {
    (-100.0..=4.0).contains(&value)
}
pub(super) fn sample(game: &Game, active: bool, policy: StoryPolicy) {
    let epoch = EPOCH.load(Ordering::Acquire);
    let valid = active && game.word(LOADING, &[]) == 0 && game.word(FADE, &[]) == 0;
    let Some(mut monitor) = STATE.try_lock() else {
        return;
    };
    if !monitor.ready(epoch, valid) {
        return;
    }
    let actors = [joaat_ci("jason") as u64, joaat_ci("lucia") as u64];
    let scores = actors.map(|c| f32::from_bits(game.word(SCORE, &[c])));
    let breaks = actors.map(|c| game.word(BREAKS, &[c]));
    if !scores.into_iter().all(valid_score) || breaks.into_iter().any(|n| n > 3) {
        return;
    }
    let cap = crate::memory::peek_val::<usize>(game.0 + 0xa94b7a8)
        .filter(|p| *p > 0x10000)
        .and_then(|p| p.checked_add(0x188))
        .and_then(crate::memory::peek_val::<i32>)
        .filter(|c| (0..=100).contains(c));
    let love = if cap.is_some() {
        f32::from_bits(game.word(LOVE, &[]))
    } else {
        f32::NAN
    };
    let locked = cap.is_none()
        || !(0.0..=100.0).contains(&love)
        || game.word(LOCKED, &[]) != 0
        || game.word(SUPPRESSED, &[]) != 0;
    let current = Standing {
        score: scores,
        breaks,
        relationship: love as i32,
        locked,
        generation: monitor.generation,
    };
    let target = policy(current);
    if EPOCH.load(Ordering::Acquire) != epoch {
        return;
    }
    for (i, c) in actors.into_iter().enumerate() {
        if monitor.failures[i] >= 3 {
            continue;
        }
        let desired = target.score[i];
        if valid_score(desired) && desired > scores[i] {
            game.native(SET_SCORE, &[c, desired.to_bits() as u64]);
            if game.word(SCORE, &[c]) != desired.to_bits() {
                monitor.failures[i] += 1;
                continue;
            }
        }
        if target.breaks[i] < breaks[i] {
            game.native(SET_BREAKS, &[c, target.breaks[i] as u64]);
            if game.word(BREAKS, &[c]) != target.breaks[i] {
                monitor.failures[i] += 1;
            }
        }
    }
    // The getter returns float, but the setter takes integer points and a
    // reason (zero selects the game's default). Never clear either lock.
    if !locked
        && monitor.failures[2] < 3
        && let Some(max) = cap
    {
        let wanted = target.relationship.min(max);
        if wanted > current.relationship {
            game.native(SET_LOVE, &[wanted as u64, 0]);
            if f32::from_bits(game.word(LOVE, &[])) != wanted as f32 {
                monitor.failures[2] += 1;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_on_mission_or_save() {
        let mut s = Monitor::default();
        for _ in 0..10 {
            s.ready(0, true);
        }
        assert!(s.ready(0, true));
        assert!(!s.ready(0, false));
        assert_eq!(s.generation, 1);
        assert!(!s.ready(1, true));
        assert_eq!(s.generation, 2);
        assert!(!valid_score(f32::NAN));
    }
}
