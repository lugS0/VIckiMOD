//! Registration example for two independent native props. The pins are
//! build outputs from the local authoring example. No game files ship here.
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use vickimod_sdk::{
    hash::murmur3_x64_64_ci,
    native_assets::{self, AssetV1, Emit},
};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Fixture {
    #[serde(rename = "vickimod_playground_case")]
    Case,
    #[serde(rename = "vickimod_playground_kit")]
    Supply,
}
impl Fixture {
    const ALL: [Self; 2] = [Self::Case, Self::Supply];
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Case => "vickimod_playground_case",
            Self::Supply => "vickimod_playground_kit",
        }
    }
    pub fn model(self) -> u64 {
        murmur3_x64_64_ci(self.name())
    }
    pub fn find(model: u64) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.model() == model)
    }
    fn descriptor(self) -> Option<AssetV1> {
        // Pin local exports at build time. Never trust a checksum supplied alongside a model.
        let (zdr, ztyp) = match self {
            Self::Case => (
                option_env!("VICKIMOD_CASE_ZDR_SHA256")?,
                option_env!("VICKIMOD_CASE_ZTYP_SHA256")?,
            ),
            Self::Supply => (
                option_env!("VICKIMOD_KIT_ZDR_SHA256")?,
                option_env!("VICKIMOD_KIT_ZTYP_SHA256")?,
            ),
        };
        self.pinned(zdr, ztyp)
    }
    fn pinned(self, zdr: &str, ztyp: &str) -> Option<AssetV1> {
        AssetV1::new("vickimod_playground", self.name(), zdr, ztyp)
    }
    pub fn ready() -> bool {
        Self::ALL
            .into_iter()
            .all(|f| native_assets::status(f.model()) == native_assets::LOADED)
    }
    pub fn evidence() -> serde_json::Value {
        let mut entries = serde_json::Map::new();
        for f in Self::ALL {
            let model = f.model();
            entries.insert(f.name().to_owned(),serde_json::json!({"model":format!("{model:016x}"),"status":native_assets::status(model)}));
        }
        entries.into()
    }
}

/// # Safety
/// Called only by VIcki with a synchronous sink and its original context.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_native_assets_v1(ctx: *mut c_void, emit: Emit) -> bool {
    if std::env::var("VICKIMOD_PLAYGROUND_AUTOMATION").as_deref() != Ok("1")
        || std::env::var("VICKIMOD_CORE_SAVE_PROFILE").as_deref() != Ok("7d")
    {
        return false;
    }
    let [Some(case), Some(kit)] = Fixture::ALL.map(Fixture::descriptor) else {
        return false;
    };
    [case, kit].into_iter().all(|a| {
        // SAFETY: host copies the row before returning and owns ctx.
        unsafe { emit(ctx, &a) }
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_names_match_generated_assets() {
        for (f, id) in [
            (Fixture::Case, 0xa73f5e1978af7aeb),
            (Fixture::Supply, 0x6c97c05652d8fb44),
        ] {
            let pin = "12".repeat(32);
            assert!(f.pinned("", &pin).is_none());
            assert!(f.pinned(&pin, "").is_none());
            assert_eq!(f.pinned(&pin, &"34".repeat(32)).unwrap().model, id);
            assert!(Fixture::find(id) == Some(f));
        }
        assert!(Fixture::find(1).is_none());
    }
}
