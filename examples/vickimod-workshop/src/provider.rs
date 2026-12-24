//! Locally generated, namespaced assets. See NATIVE.md for the build recipe.
use std::ffi::c_void;
use vickimod_sdk::native_assets::{AssetV1, Emit};

const NAME: &str = "vickimod_workshop_counter";

fn descriptor() -> Option<AssetV1> {
    AssetV1::new(
        "vickimod_workshop",
        NAME,
        option_env!("VICKIMOD_WORKSHOP_ZDR_SHA256")?,
        option_env!("VICKIMOD_WORKSHOP_ZTYP_SHA256")?,
    )
}

pub(super) fn model() -> Option<u64> {
    Some(descriptor()?.model)
}

#[cfg(test)]
pub(super) fn fixture() -> u64 {
    let pin = "ab".repeat(32);
    AssetV1::new("vickimod_workshop", NAME, &pin, &"cd".repeat(32))
        .unwrap()
        .model
}

/// # Safety
/// Called synchronously by the native asset host with its own sink and context.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_native_assets_v1(ctx: *mut c_void, emit: Emit) -> bool {
    if std::env::var("VICKIMOD_WORKSHOP").as_deref() != Ok("1")
        || std::env::var("VICKIMOD_WORKSHOP_STOCK").as_deref() == Ok("1")
    {
        return false;
    }
    // SAFETY: the host copies the descriptor before the callback returns.
    descriptor().is_some_and(|asset| unsafe { emit(ctx, &asset) })
}

#[cfg(test)]
mod tests {
    #[test]
    fn exported_model_matches_local_counter() {
        assert_eq!(super::fixture(), 0x1a10369a31f8b1a6);
    }
}
