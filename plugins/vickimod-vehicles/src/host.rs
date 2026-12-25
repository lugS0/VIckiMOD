//! Optional VIcki host v1. VIckiMOD Core's independent registration worker still
//! owns display names. Never wait for that worker or start it a second time.
#[cfg(test)]
mod tests;

use std::{
    ffi::c_void,
    sync::{
        OnceLock,
        atomic::{AtomicU32, Ordering},
    },
};
use vicki_mod_api::{
    Host, HostV1, LOG_INFO, LOG_WARN, OK, READY, SHUTDOWN, SettingsV1, UNAVAILABLE,
};

vicki_mod_api::mod_options_json!(
    r#"{
  "schema": 1,
  "title": "VIckiMOD Vehicles",
  "description": "Toggle individual parts of an existing vehicle import without moving files.",
  "options": [
    {
      "key": "textures",
      "type": "toggle",
      "label": "Imported vehicle textures",
      "description": "Replacement texture ranges from vehicle-textures.vickimod.",
      "default": true
    },
    {
      "key": "models",
      "type": "toggle",
      "label": "Imported vehicle models & metadata",
      "description": "Streamed models and their decoded and loose metadata.",
      "default": true
    },
    {
      "key": "game_text",
      "type": "toggle",
      "label": "In-game vehicle label replacements",
      "description": "Label replacements from vehicle-assets/labels.json.",
      "default": true
    }
  ]
}"#
);

#[derive(Clone, Copy)]
struct Options {
    textures: bool,
    models: bool,
    game_text: bool,
}

// Old hosts skip init entirely. Reading the fallback must never seal the cell.
const LEGACY: Options = Options {
    textures: true,
    models: true,
    game_text: true,
};
static OPTIONS: OnceLock<Options> = OnceLock::new();

pub(crate) enum Provider {
    Textures,
    Assets,
    Loose,
    Text,
}

static TEXTURE_OFFERS: AtomicU32 = AtomicU32::new(0);
static ASSET_OFFERS: AtomicU32 = AtomicU32::new(0);
static LOOSE_OFFERS: AtomicU32 = AtomicU32::new(0);
static TEXT_OFFERS: AtomicU32 = AtomicU32::new(0);

impl Provider {
    // Disabled providers must skip all reads and callbacks. Count completed
    // batches only. The host can still reject them during conflict checks.
    pub(crate) fn offer(self, send: impl FnOnce() -> bool) -> bool {
        let options = OPTIONS.get().unwrap_or(&LEGACY);
        let (enabled, count) = match self {
            Self::Textures => (options.textures, &TEXTURE_OFFERS),
            Self::Assets => (options.models, &ASSET_OFFERS),
            Self::Loose => (options.models, &LOOSE_OFFERS),
            Self::Text => (options.game_text, &TEXT_OFFERS),
        };
        if !enabled || !send() {
            return false;
        }
        count.fetch_add(1, Ordering::Relaxed);
        true
    }
}

fn read_switch(host: &Host<'_>, settings: &SettingsV1, key: &str) -> bool {
    let mut bytes = [0; 5];
    let mut len = 0;
    // SAFETY: key, output and required length live across the synchronous read.
    let status = unsafe {
        (settings.get)(
            host.context(),
            key.as_ptr(),
            key.len(),
            bytes.as_mut_ptr(),
            bytes.len(),
            &mut len,
        )
    };
    match (status, bytes.get(..len)) {
        (UNAVAILABLE, _) | (OK, Some(b"true")) => true,
        (OK, Some(b"false")) => false,
        (OK, _) => {
            host.log(
                LOG_WARN,
                &format!("Expected a boolean for vehicle setting {key}, leaving it off"),
            );
            false
        }
        _ => {
            host.log(
                LOG_WARN,
                &format!("Cannot read vehicle setting {key} (status {status}), leaving it off"),
            );
            false
        }
    }
}

unsafe extern "system" fn event(user: *mut c_void, event: u32) {
    // SAFETY: we subscribed with the immutable process-lifetime host table.
    let Ok(host) = (unsafe { Host::from_raw(user.cast()) }) else {
        return;
    };
    let stage = match event {
        READY => "ready",
        SHUTDOWN => "shutdown",
        _ => return,
    };
    host.log(LOG_INFO, &format!(
        "VIckiMOD Vehicles {stage} - completed offers: textures={}, assets={}, loose={}, game_text={}",
        TEXTURE_OFFERS.load(Ordering::Relaxed), ASSET_OFFERS.load(Ordering::Relaxed),
        LOOSE_OFFERS.load(Ordering::Relaxed), TEXT_OFFERS.load(Ordering::Relaxed)
    ));
}

/// # Safety
/// Called once by VIcki after loading and before provider discovery. The
/// host, context and service tables must follow the host v1 lifetime contract.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_plugin_init_v1(raw: *const HostV1) -> bool {
    // SAFETY: VIcki supplies a readable header and immutable compatible tables.
    let Ok(host) = (unsafe { Host::from_raw(raw) }) else {
        return false;
    };
    if OPTIONS.get().is_some() {
        host.log(LOG_WARN, "VIckiMOD Vehicles already initialized");
        return false;
    }
    let options = match host.settings() {
        Ok(settings) => Options {
            textures: read_switch(&host, settings, "textures"),
            models: read_switch(&host, settings, "models"),
            game_text: read_switch(&host, settings, "game_text"),
        },
        Err(UNAVAILABLE) => LEGACY,
        Err(_) => {
            host.log(
                LOG_WARN,
                "Incompatible settings service, skipping vehicle providers",
            );
            return false;
        }
    };
    if OPTIONS.set(options).is_err() {
        return false;
    }
    host.log(
        LOG_INFO,
        &format!(
            "VIckiMOD Vehicles providers: textures={}, models={}, game_text={}",
            options.textures, options.models, options.game_text
        ),
    );
    if !options.textures && !options.models && !options.game_text {
        return false;
    }
    if let Ok(lifecycle) = host.lifecycle() {
        let mut token = 0;
        // SAFETY: callback code and raw are valid on either event thread until exit.
        let status = unsafe {
            (lifecycle.subscribe)(
                host.context(),
                READY | SHUTDOWN,
                Some(event),
                raw.cast_mut().cast(),
                &mut token,
            )
        };
        if status != OK {
            host.log(LOG_WARN, "Vehicle lifecycle diagnostics unavailable");
        }
    }
    true
}
