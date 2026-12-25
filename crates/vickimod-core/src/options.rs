//! Launcher-configurable options for `vickimod_core.dll` via VIcki Host v1 `SettingsV1`.

use std::sync::{Condvar, Mutex};
use std::time::Duration;

use vicki_mod_api::Host;
use vickimod_sdk::state::{RelationshipMode, StoryGateOverride};

vicki_mod_api::mod_options_json!(
    r#"{
  "schema": 1,
  "title": "VIckiMOD Core",
  "description": "Shared runtime overrides and developer tools for VIckiMOD plugins.",
  "notice": "These overrides bypass normal campaign progression or enable developer tools. Back up your save before changing them.",
  "noticeLevel": "warn",
  "options": [
    {
      "key": "story_gate_override",
      "type": "select",
      "label": "Story Gate Override",
      "group": "Progression Overrides",
      "warning": "Bypasses campaign property and safehouse gates.",
      "default": "auto",
      "choices": [
        { "value": "auto", "label": "Auto (Campaign)", "description": "Follows normal campaign progression and save state." },
        { "value": "post_story", "label": "Post-Story (Unlock All)", "description": "Unlocks all chapter-locked and endgame properties, safehouses, and BuckMe immediately." },
        { "value": "pre_buckme", "label": "Ch.1 Pre-BuckMe", "description": "Forces early pre-BuckMe property restrictions." }
      ]
    },
    {
      "key": "relationship_mode",
      "type": "select",
      "label": "Relationship Portfolio Mode",
      "group": "Progression Overrides",
      "default": "auto",
      "choices": [
        { "value": "auto", "label": "Auto (Follow Save)", "description": "Uses the save's current portfolio state (defaults to Shared Portfolio)." },
        { "value": "shared_portfolio", "label": "Shared Portfolio", "description": "Lucia and Jason share property and interior access." },
        { "value": "estranged_split", "label": "Estranged Split", "description": "Splits property and interior access with trespass rules." }
      ]
    },
    {
      "key": "dev_inspector",
      "type": "toggle",
      "label": "Enable F11 Developer Inspector",
      "group": "Developer Tools",
      "description": "Re-enables the F11 overlay (interior teleport browser, time presets, wanted level, heal, dev cash grants, test vehicle spawner).",
      "warning": "Developer cheat menu. Use on a disposable save.",
      "default": false
    },
    {
      "key": "no_overlay",
      "type": "toggle",
      "label": "Disable Mod Overlay",
      "group": "Developer Tools",
      "description": "Prevents VIckiMOD Core from creating its Win32 HUD/overlay window.",
      "default": false
    }
  ]
}"#
);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoreOptions {
    pub story_gate: Option<StoryGateOverride>,
    pub relationship: Option<RelationshipMode>,
    pub dev_inspector: bool,
    pub no_overlay: bool,
}

static OPTIONS: (Mutex<(bool, CoreOptions)>, Condvar) =
    (Mutex::new((false, CoreOptions {
        story_gate: None,
        relationship: None,
        dev_inspector: false,
        no_overlay: false,
    })), Condvar::new());

fn read_str(host: &Host<'_>, settings: &vicki_mod_api::SettingsV1, key: &str) -> Option<String> {
    let mut buf = [0u8; 64];
    let len = host.setting_raw(settings, key, &mut buf).ok()?;
    let raw = std::str::from_utf8(buf.get(..len)?).ok()?;
    serde_json::from_str::<String>(raw).ok()
}

pub fn init_from_host(host: &Host<'_>) {
    let mut opts = CoreOptions::default();
    if let Ok(settings) = host.settings() {
        if let Some(val) = read_str(host, settings, "story_gate_override") {
            opts.story_gate = match val.as_str() {
                "post_story" => Some(StoryGateOverride::PostStoryEndgame),
                "pre_buckme" => Some(StoryGateOverride::EarlyPreBuckMe),
                _ => None,
            };
        }
        if let Some(val) = read_str(host, settings, "relationship_mode") {
            opts.relationship = match val.as_str() {
                "shared_portfolio" => Some(RelationshipMode::SharedPortfolio),
                "estranged_split" => Some(RelationshipMode::EstrangedSplit),
                _ => None,
            };
        }
        if let Ok(v) = host.setting_bool(settings, "dev_inspector") {
            opts.dev_inspector = v;
        }
        if let Ok(v) = host.setting_bool(settings, "no_overlay") {
            opts.no_overlay = v;
        }
    }
    let (lock, cvar) = &OPTIONS;
    if let Ok(mut guard) = lock.lock() {
        *guard = (true, opts);
        cvar.notify_all();
    }
}

pub fn wait_ready(timeout: Duration) -> CoreOptions {
    let (lock, cvar) = &OPTIONS;
    let Ok(guard) = lock.lock() else {
        return CoreOptions::default();
    };
    if guard.0 {
        return guard.1;
    }
    match cvar.wait_timeout_while(guard, timeout, |st| !st.0) {
        Ok((guard, _)) => guard.1,
        Err(_) => CoreOptions::default(),
    }
}

pub fn current() -> CoreOptions {
    OPTIONS.0.lock().map(|g| g.1).unwrap_or_default()
}
