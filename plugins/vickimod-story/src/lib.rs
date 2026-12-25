//! Single-player standing policy. No game offsets, save editing or global story overrides.
use parking_lot::Mutex;
use serde::Deserialize;
use std::{path::Path, sync::OnceLock, time::Duration};
use vickimod_sdk::features::{Services, Standing, config};

vickimod_sdk::vicki_mod_api::mod_options_json!(
    r#"{
  "schema": 1,
  "title": "VIckiMOD Story",
  "description": "Single-player honor and relationship standing protection.",
  "notice": "Use a disposable save. Native stat changes can persist in a save even after disabling this mod.",
  "noticeLevel": "warn",
  "options": [
    {
      "key": "jason",
      "type": "select",
      "label": "Jason Honor Policy",
      "default": "off",
      "choices": [
        { "value": "off", "label": "Off" },
        { "value": "protect", "label": "Protect", "description": "Prevents drops and follows improvements." },
        { "value": "maximum", "label": "Maximum", "description": "Locks honor at +4 with zero breaks." }
      ]
    },
    {
      "key": "lucia",
      "type": "select",
      "label": "Lucia Honor Policy",
      "default": "off",
      "choices": [
        { "value": "off", "label": "Off" },
        { "value": "protect", "label": "Protect", "description": "Prevents drops and follows improvements." },
        { "value": "maximum", "label": "Maximum", "description": "Locks honor at +4 with zero breaks." }
      ]
    },
    {
      "key": "love",
      "type": "select",
      "label": "Relationship Standing Policy",
      "default": "off",
      "choices": [
        { "value": "off", "label": "Off" },
        { "value": "protect", "label": "Protect", "description": "Prevents drops while unlocked." },
        { "value": "maximum", "label": "Maximum", "description": "Sets relationship to the current cap." }
      ]
    }
  ]
}"#
);

fn parse_mode(raw: &str) -> Option<Mode> {
    match raw {
        "off" => Some(Mode::Off),
        "protect" => Some(Mode::Protect),
        "maximum" => Some(Mode::Maximum),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    Off,
    Protect,
    Maximum,
}

#[derive(Default, Deserialize, Clone, Copy)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    jason: Mode,
    lucia: Mode,
    love: Mode,
}

#[derive(Default)]
struct Policy {
    settings: Settings,
    last: Option<Standing>,
}
impl Policy {
    fn target(&mut self, mut now: Standing) -> Standing {
        let prev = self
            .last
            .filter(|p| p.generation == now.generation)
            .unwrap_or(now);
        for (i, mode) in [self.settings.jason, self.settings.lucia]
            .into_iter()
            .enumerate()
        {
            match mode {
                Mode::Off => (),
                Mode::Protect => {
                    now.score[i] = now.score[i].max(prev.score[i]);
                    now.breaks[i] = now.breaks[i].min(prev.breaks[i]);
                }
                Mode::Maximum => {
                    now.score[i] = 4.;
                    now.breaks[i] = 0;
                }
            }
        }
        if !now.locked {
            match self.settings.love {
                Mode::Off => (),
                Mode::Protect if !prev.locked => {
                    now.relationship = now.relationship.max(prev.relationship)
                }
                Mode::Protect => (),
                Mode::Maximum => now.relationship = 100,
            }
        }
        self.last = Some(now);
        now
    }
}
static POLICY: OnceLock<Mutex<Policy>> = OnceLock::new();
extern "system" fn decide(now: Standing) -> Standing {
    POLICY.get().map_or(now, |p| p.lock().target(now))
}
pub fn init(api: &Services, dir: &Path) -> Result<bool, String> {
    let mut settings: Settings = config(dir, "story")?;
    if let Some(hs) = vickimod_sdk::host_settings::wait_for_settings(Duration::from_millis(150)) {
        if let Some(m) = hs.get_str("jason").and_then(|s| parse_mode(&s)) {
            settings.jason = m;
        }
        if let Some(m) = hs.get_str("lucia").and_then(|s| parse_mode(&s)) {
            settings.lucia = m;
        }
        if let Some(m) = hs.get_str("love").and_then(|s| parse_mode(&s)) {
            settings.love = m;
        }
    }
    if [settings.jason, settings.lucia, settings.love]
        .iter()
        .all(|m| *m == Mode::Off)
    {
        return Ok(false);
    }
    POLICY
        .set(Mutex::new(Policy {
            settings,
            last: None,
        }))
        .map_err(|_| "already initialized")?;
    Ok((api.story)(decide))
}
vickimod_sdk::feature_plugin_host!(c"vickimod_story", init);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protect_follows_improvements_and_resets_on_load() {
        let mut p = Policy {
            settings: Settings {
                jason: Mode::Protect,
                lucia: Mode::Off,
                love: Mode::Protect,
            },
            last: None,
        };
        let before = Standing {
            score: [-5., 1.],
            relationship: 35,
            ..Default::default()
        };
        p.target(before);
        let worse = Standing {
            score: [-12., -20.],
            breaks: [1, 1],
            relationship: 10,
            ..before
        };
        let result = p.target(worse);
        assert_eq!(result.score, [-5., -20.]);
        assert_eq!(result.breaks, [0, 1]);
        assert_eq!(result.relationship, 35);
        p.target(Standing {
            relationship: 60,
            ..before
        });
        assert_eq!(p.target(worse).relationship, 60);
        let loaded = p.target(Standing {
            generation: 1,
            ..worse
        });
        assert_eq!(loaded.relationship, 10);
        assert_eq!(loaded.score, worse.score);
    }
    #[test]
    fn maximum_respects_locks_and_disabled_character() {
        let mut p = Policy {
            settings: Settings {
                jason: Mode::Maximum,
                love: Mode::Maximum,
                ..Default::default()
            },
            ..Default::default()
        };
        let a = Standing {
            locked: true,
            breaks: [3, 3],
            ..Default::default()
        };
        let b = p.target(a);
        assert_eq!(b.breaks, [0, 3]);
        assert_eq!(b.score, [4., 0.]);
        assert_eq!(b.relationship, 0);
        assert_eq!(p.target(Standing { locked: false, ..a }).relationship, 100);
    }
}
