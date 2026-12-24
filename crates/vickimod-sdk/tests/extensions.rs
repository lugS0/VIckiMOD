//! Layout of optional service tables and records exchanged by value on Windows x64.
#![cfg(all(windows, target_pointer_width = "64"))]

use std::mem::{align_of, offset_of, size_of};
use vickimod_sdk::{
    accounts, buckme,
    capabilities::Capabilities,
    cash, interactions, loot,
    loot::{discovery, nearby},
    loot_spawn,
    loot_spawn::{content, trial, world, world::physical},
    native_assets, native_map, native_objects, payments,
};

#[test]
fn probing_without_core_does_not_load_it_or_claim_any_service() {
    let module = || unsafe {
        windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(windows_sys::w!(
            "vickimod_core.dll"
        ))
    };
    assert!(module().is_null());
    assert_eq!(Capabilities::detect(), Capabilities::default());
    assert!(accounts::resolve().is_none());
    assert!(native_objects::entities().is_none());
    assert!(module().is_null());
}

#[test]
fn extension_tables_keep_their_header_and_ordered_callback_slots() {
    // The checked loader walks these slots before forming a reference.
    macro_rules! table {
        ($ty:ty, $($field:ident),+ $(,)?) => {{
            assert_eq!(offset_of!($ty, size), 0);
            assert_eq!(offset_of!($ty, version), 4);
            let slots = [$(offset_of!($ty, $field)),+];
            assert_eq!(align_of::<$ty>(), 8);
            assert_eq!(size_of::<$ty>(), 8 + slots.len() * 8, stringify!($ty));
            for (i, offset) in slots.into_iter().enumerate() {
                assert_eq!(offset, 8 + i * 8, stringify!($ty));
            }
        }};
    }
    table!(accounts::AccountsApiV1, read);
    table!(cash::CashApiV1, quote, request, poll);
    table!(buckme::BuckMeApiV1, last, trial);
    table!(buckme::RequestsV1, request, poll, latest);
    table!(buckme::PlaygroundV1, request, review);
    table!(buckme::TransactionTypesV1, register, lookup);
    table!(payments::PaymentsApiV1, last_debit);
    table!(loot::LootApiV1, lookup, at, carried, last_settlement);
    table!(discovery::DiscoveryV1, read);
    table!(loot_spawn::ObservationApiV1, latest);
    table!(content::ApiV1, register, at, find);
    table!(trial::ApiV1, read, arm, confirm, cancel);
    table!(trial::DirectV2, arm, confirm);
    table!(trial::BagsV3, inspect, arm);
    table!(world::ApiV1, request, cancel, state);
    table!(physical::ApiV1, spawn, read, remove);
    table!(native_objects::Service, read, submit);
    table!(native_objects::Entities, read, submit);
}

#[test]
fn extension_records_keep_their_x64_layout() {
    macro_rules! layout {
        ($ty:ty, $size:literal, $alignment:literal) => {
            assert_eq!(
                (size_of::<$ty>(), align_of::<$ty>()),
                ($size, $alignment),
                stringify!($ty)
            );
        };
    }
    layout!(accounts::Account, 32, 8);
    layout!(accounts::Snapshot, 104, 8);
    layout!(cash::Quote, 40, 8);
    layout!(cash::Receipt, 24, 8);
    layout!(buckme::Trial, 56, 8);
    layout!(buckme::Posting, 64, 8);
    layout!(buckme::Request, 96, 8);
    layout!(buckme::Receipt, 168, 8);
    layout!(buckme::TransactionType, 80, 4);
    layout!(payments::Debit, 56, 8);
    layout!(loot::Item, 144, 8);
    layout!(loot::Stack, 16, 8);
    layout!(loot::Bag, 336, 8);
    layout!(loot::Settlement, 32, 8);
    layout!(discovery::Row, 40, 8);
    layout!(discovery::Snapshot, 3856, 8);
    layout!(nearby::Entry, 40, 8);
    layout!(nearby::Snapshot, 328, 8);
    layout!(loot_spawn::Observation, 112, 8);
    layout!(trial::Trial, 48, 8);
    layout!(trial::BagView, 208, 8);
    layout!(world::Resolution, 40, 8);
    layout!(physical::Manifest, 28, 4);
    layout!(physical::Snapshot, 56, 8);
    layout!(content::Record, 768, 1);
    layout!(content::Key, 48, 1);
    layout!(interactions::Channel, 264, 4);
    layout!(interactions::Snapshot, 2120, 4);
    layout!(native_map::MapArea, 276, 4);
    layout!(native_assets::AssetV1, 152, 8);
    layout!(native_objects::Snapshot, 64, 8);
    layout!(native_objects::Request, 48, 8);

    assert_eq!(offset_of!(cash::Receipt, native_id), 20);
    assert_eq!(offset_of!(buckme::Request, delta), 16);
    assert_eq!(offset_of!(buckme::Receipt, trial), 104);
    assert_eq!(offset_of!(physical::Snapshot, consumed), 48);
    assert_eq!(offset_of!(native_objects::Snapshot, verified), 40);
    assert_eq!(offset_of!(native_objects::Request, point), 24);
}
