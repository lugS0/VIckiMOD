//! Locally generated, namespaced assets. See NATIVE.md for the build recipe.
use six_sdk::native_assets::{AssetV1, Emit};
use std::ffi::c_void;

fn descriptor() -> Option<AssetV1> {
    AssetV1::new(
        "six_workshop",
        "six_workshop_counter",
        "08df395e20e3e042034b3d21fdc36c9ef372c31aaeeeafe22e1a7abac4b0a760",
        "40a0d430d32008eb25c44f6bcbdd854bbb87090ec44ea3aa6c37a8ea75e8aae1",
    )
}

pub(super) fn model() -> Option<u64> {
    Some(descriptor()?.model)
}

/// # Safety
/// Called synchronously by the native asset host with its own sink and context.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vodka_native_assets_v1(ctx: *mut c_void, emit: Emit) -> bool {
    if std::env::var("SIX_WORKSHOP").as_deref() != Ok("1")
        || std::env::var("SIX_WORKSHOP_STOCK").as_deref() == Ok("1")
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
        assert_eq!(super::model(), Some(0xcbacda0ccb5f179b));
    }
}
