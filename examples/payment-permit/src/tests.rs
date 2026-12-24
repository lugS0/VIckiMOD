use super::*;
use std::{cell::Cell, ffi::c_void};
use vickimod_sdk::{accounts::*, buckme::*, save_events};

thread_local! {
    static CASH: Cell<i64> = const { Cell::new(10) };
    static RECEIPT: Cell<Receipt> = Cell::default();
}

extern "system" fn read() -> Snapshot {
    Snapshot {
        actor: 1,
        inventory: 123,
        chequing: Account::new(1, SHARED, Some(CASH.get()), Some(500_000)),
        ..Default::default()
    }
}

extern "system" fn request(r: Request) -> u64 {
    let token = RECEIPT.get().token + 1;
    RECEIPT.set(Receipt {
        token,
        request: r,
        trial: Trial {
            actor: r.actor,
            delta: r.delta,
            sequence: 1,
            slot: 1,
            before: CASH.get(),
            expected: CASH.get() + r.delta,
            status: QUEUED,
            ..Default::default()
        },
        ..Default::default()
    });
    token
}

extern "system" fn poll(_: u64) -> Receipt {
    RECEIPT.get()
}
extern "system" fn latest() -> Receipt {
    RECEIPT.get()
}

fn booth() -> Booth {
    CASH.set(10);
    RECEIPT.set(Receipt::default());
    let checkout = Checkout::from_services(
        &AccountsApiV1 {
            size: size_of::<AccountsApiV1>() as u32,
            version: 1,
            read,
        },
        Some(&RequestsV1 {
            size: size_of::<RequestsV1>() as u32,
            version: 1,
            request,
            poll,
            latest,
        }),
        None,
    )
    .unwrap();
    Booth::new(checkout, VICKIMOD_PLAYGROUND)
}

fn settle() {
    let mut r = RECEIPT.get();
    r.submitted = 1;
    r.trial.status = MATCHED;
    r.trial.transaction = 0x140000;
    r.report = 0x140100;
    CASH.set(r.trial.expected);
    RECEIPT.set(r);
}

unsafe extern "system" fn receive(ctx: *mut c_void, ptr: *const u8, len: usize) -> bool {
    // SAFETY: the test supplies a live vector. Copy the borrowed component immediately.
    unsafe { (*ctx.cast::<Vec<u8>>()).extend_from_slice(std::slice::from_raw_parts(ptr, len)) };
    true
}
fn save(b: &Booth) -> Vec<u8> {
    let mut bytes = Vec::new();
    // SAFETY: the emitter uses this live vector only for this call.
    assert!(unsafe {
        save_events::encode(b.saved.as_ref().unwrap(), receive, (&raw mut bytes).cast())
    });
    bytes
}
fn load(b: &mut Booth, bytes: &[u8]) -> bool {
    // SAFETY: the callback borrows the test slice.
    b.restore(unsafe { save_events::decode(bytes.as_ptr(), bytes.len()) })
}

const POINT: Vec3 = Vec3::new(39., 42., 5.);

#[test]
fn delivery_belongs_to_the_purchaser_and_follows_the_save() {
    let mut b = booth();
    assert!(b.buy(1, POINT).is_none());
    assert!(load(&mut b, &[]));
    let original = save(&b);
    assert!(b.buy(0, POINT).is_none());
    let order = b.buy(1, POINT).unwrap();
    assert_eq!(RECEIPT.get().request.delta, -1);
    b.advance();
    assert_eq!(b.permit(1), Some(Permit::Unresolved));
    assert!(b.buy(1, POINT).is_none());
    settle();
    b.advance();
    b.advance();
    assert_eq!(b.checkout.status(order), Some(Status::Claimed));
    assert_eq!(b.permit(1), Some(Permit::Reserved(POINT)));
    assert_eq!(b.permit(0), Some(Permit::Available));
    let bought = save(&b);
    assert!(load(&mut b, &original));
    assert_eq!(b.permit(1), Some(Permit::Available));
    assert!(load(&mut b, &bought));
    assert_eq!(b.permit(1), Some(Permit::Reserved(POINT)));
    assert!(b.buy(1, POINT).is_none());
    assert_eq!(RECEIPT.get().token, 1);
}

#[test]
fn cancelled_preview_delivers_nothing_and_releases_only_that_order() {
    let mut b = booth();
    assert!(load(&mut b, &[]));
    let id = b.buy(1, POINT).unwrap();
    let mut r = RECEIPT.get();
    r.trial.status = CANCELLED;
    RECEIPT.set(r);
    b.advance();
    assert_eq!(b.permit(1), Some(Permit::Available));
    assert_eq!(CASH.get(), 10);
    assert_ne!(b.buy(1, POINT).unwrap(), id);
}

#[test]
fn in_flight_save_stays_locked_without_replaying_a_late_receipt() {
    let mut b = booth();
    assert!(load(&mut b, &[]));
    let id = b.buy(1, POINT).unwrap();
    let pending = save(&b);
    assert!(load(&mut b, &pending));
    settle();
    b.advance();
    assert_eq!(b.checkout.status(id), Some(Status::Uncertain));
    assert_eq!(b.permit(1), Some(Permit::Unresolved));
    assert_eq!(b.buy(1, POINT), None);
    assert_eq!(RECEIPT.get().token, 1);
}

#[test]
fn invalid_component_or_location_fails_closed() {
    let mut b = booth();
    assert!(load(&mut b, &[]));
    assert!(b.buy(1, Vec3::new(0., f32::NAN, 20.)).is_none());
    assert!(!load(&mut b, br#"{"parking_v2":true}"#));
    assert!(b.buy(1, POINT).is_none());
    assert_eq!(RECEIPT.get().token, 0);
}
