//! Registration example for two independent native props. The pins are
//! build outputs from the local authoring example. No game files ship here.
use serde::{Deserialize, Serialize};
use six_sdk::{
    hash::murmur3_x64_64_ci,
    native_assets::{self, AssetV1, Emit},
};
use std::ffi::c_void;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Fixture {
    #[serde(rename = "six_playground_case")]
    Case,
    #[serde(rename = "six_playground_supply")]
    Supply,
}
impl Fixture {
    const ALL: [Self; 2] = [Self::Case, Self::Supply];
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Case => "six_playground_case",
            Self::Supply => "six_playground_supply",
        }
    }
    pub fn model(self) -> u64 {
        murmur3_x64_64_ci(self.name())
    }
    pub fn find(model: u64) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.model() == model)
    }
    fn descriptor(self) -> Option<AssetV1> {
        let (zdr, ztyp) = match self {
            Self::Case => (
                "393ee1318c81e063deb96e46a5e6a950f9f0aa28a5cd60f0f7dc7286532778cb",
                "5cc1484a14a1782042260dc2d9e72553771b9934e98a892339cfb2f69b1eb95b",
            ),
            Self::Supply => (
                "4a0955ce2eb36d3083cb75b7578fb248333f6176f5a14125f58f578f0b375c09",
                "e7e69adb6efe074fb84f6c13ea5d0004effd7a5b15d3a5e73390f699af160138",
            ),
        };
        AssetV1::new("six_playground", self.name(), zdr, ztyp)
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
/// Called only by VODKA with a synchronous sink and its original context.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vodka_native_assets_v1(ctx: *mut c_void, emit: Emit) -> bool {
    if std::env::var("SIX_PLAYGROUND_AUTOMATION").as_deref() != Ok("1")
        || std::env::var("SIX_CORE_SAVE_PROFILE").as_deref() != Ok("7d")
    {
        return false;
    }
    Fixture::ALL.into_iter().all(|f| {
        // SAFETY: host copies the row before returning and owns ctx.
        f.descriptor().is_some_and(|a| unsafe { emit(ctx, &a) })
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_names_match_generated_assets() {
        for (f, id) in [
            (Fixture::Case, 0x340650a609eb6958),
            (Fixture::Supply, 0x84d7e5e80f73e652),
        ] {
            assert_eq!(f.descriptor().unwrap().model, id);
            assert!(Fixture::find(id) == Some(f));
        }
        assert!(Fixture::find(1).is_none());
    }
}
