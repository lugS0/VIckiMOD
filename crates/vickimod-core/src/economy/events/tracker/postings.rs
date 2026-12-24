//! Parse exact checking deltas without treating report count as a statement count.
use super::*;
use vickimod_sdk::{
    buckme::*,
    payments::{CHEQUING, Debit},
};
const CHECKING: [(u32, u32); 2] = [(0x26457C8E, 0x006854CF), (0x00FC0216, 0x9E5F7B71)];
fn checking(l: &Line) -> bool {
    l.item == CASH && l.quantity >= 0 && CHECKING.contains(&(l.parent, l.slot))
}
pub(super) fn classify(
    actor: u32,
    before: [i64; 3],
    after: [i64; 3],
    events: &[Event],
    debit: Debit,
    shop: u32,
) -> Option<Posting> {
    if before[0] != after[0] || before[2] != after[2] || before[1] == after[1] {
        return None;
    }
    let mut monetary = events
        .iter()
        .filter(|e| e.rows().iter().any(|l| l.item == CASH && l.delta != 0));
    let e = monetary.next()?;
    let second = monetary.next();
    if monetary.next().is_some()
        || [Some(e), second].into_iter().flatten().any(|r| {
            r.balances[..2] != after[..2]
                || r.total as usize > r.lines.len()
                || r.metadata.is_some()
        })
    {
        return None;
    }
    let mut p = Posting {
        transaction: e.id,
        actor,
        before: before[1],
        after: after[1],
        reason: e.tags[2],
        source_kind: e.source_kind,
        shop,
        ..Default::default()
    };
    match (e.kind, e.code, second) {
        (_, _, None)
            if debit.method == CHEQUING
                && debit.amount().is_some()
                && debit.transaction == e.id =>
        {
            p.kind = vickimod_sdk::buckme::PURCHASE;
            p.parts = debit.parts.map(|n| -n);
        }
        (0xB5AE6C17, 0xDFADCFB3, None) => {
            let [out, incoming] = e.rows() else {
                return None;
            };
            if out.item != CASH
                || (out.parent, out.slot) != (0x72151AC3, 0xCE548CF5)
                || out.quantity < 0
                || !checking(incoming)
                || incoming.delta <= 0
                || incoming.quantity < incoming.delta
                || out.delta != -incoming.delta
            {
                return None;
            }
            p.kind = TRANSFER;
            p.parts = [incoming.delta, 0];
        }
        (0x76529583, 0x644AFCBE, Some(fee))
            if e.source_kind == 0x22
                && e.tags[2] == 0x0881C14E
                && fee.source_kind == 0x22
                && fee.origin == e.origin
                && matches!((actor, e.origin), (0, 0xD058819F) | (1, 0x072B3FF4))
                && (fee.kind, fee.code, fee.tags[2]) == (0xC2ED5A52, 0x73988B76, 0x598EF90A) =>
        {
            let [credit, removed @ ..] = e.rows() else {
                return None;
            };
            let [charge] = fee.rows() else { return None };
            if !checking(credit)
                || !checking(charge)
                || credit.quantity < credit.delta
                || removed.is_empty()
                || removed.iter().any(|r| {
                    r.item == 0
                        || r.item == CASH
                        || r.parent != e.tags[2]
                        || r.delta != -1
                        || r.quantity != 0
                })
            {
                return None;
            }
            p.kind = VEHICLE_SALE;
            p.companion = fee.id;
            p.parts = [credit.delta, charge.delta];
        }
        _ => return None,
    }
    p.delta()?;
    Some(p)
}
extern "system" fn last() -> Posting {
    if !crate::host::economy_current() {
        return Default::default();
    }
    STATE
        .lock()
        .as_ref()
        .filter(|t| {
            t.current(
                Instant::now(),
                accounts::epoch(),
                crate::host::economy_revision(),
            )
        })
        .map(|t| t.posting)
        .unwrap_or_default()
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_buckme_v1() -> *const BuckMeApiV1 {
    static API: BuckMeApiV1 = BuckMeApiV1 {
        size: size_of::<BuckMeApiV1>() as u32,
        version: 1,
        last,
        trial: crate::economy::inspector::bank::read,
    };
    &API
}
#[cfg(test)]
mod tests {
    use super::*;
    fn vehicle() -> [Event; 2] {
        let mut a = Event::new(12255488);
        a.origin = 0xD058819F;
        a.kind = 0x76529583;
        a.code = 0x644AFCBE;
        a.source_kind = 34;
        a.tags[2] = 0x0881C14E;
        a.balances = [11411, 459509, 0];
        a.total = 2;
        a.lines[0] = Line {
            item: CASH,
            parent: CHECKING[0].0,
            slot: CHECKING[0].1,
            quantity: 5250,
            delta: 5250,
        };
        a.lines[1] = Line {
            item: 5,
            parent: a.tags[2],
            delta: -1,
            ..Default::default()
        };
        let mut b = Event::new(12255744);
        b.origin = a.origin;
        b.kind = 0xC2ED5A52;
        b.code = 0x73988B76;
        b.source_kind = 34;
        b.tags[2] = 0x598EF90A;
        b.balances = a.balances;
        b.total = 1;
        b.lines[0] = Line {
            item: CASH,
            parent: CHECKING[1].0,
            slot: CHECKING[1].1,
            quantity: 5910,
            delta: -25,
        };
        [a, b]
    }
    #[test]
    fn vehicle_requires_both_reports_and_net_change() {
        let read = |es: &[Event]| {
            classify(
                0,
                [11411, 454284, 0],
                [11411, 459509, 0],
                es,
                Debit::default(),
                0x79D515FE,
            )
        };
        let mut events = vehicle();
        let p = read(&events).unwrap();
        assert_eq!(p.delta(), Some(5225));
        assert_eq!(p.parts, [5250, -25]);
        assert_eq!(p.companion, 12255744);
        assert!(read(&events[..1]).is_none());
        events[1].lines[0].delta = -24;
        assert!(read(&events).is_none());
        events[1].lines[0].delta = -25;
        events[0].lines[1].parent = 0;
        assert!(read(&events).is_none());
    }
    #[test]
    fn observes_partial_settlement_without_claiming_a_sale() {
        let mut e = Event::new(16580864);
        e.kind = 0xB5AE6C17;
        e.code = 0xDFADCFB3;
        e.total = 2;
        e.balances = [10611, 464909, 0];
        e.lines[0] = Line {
            item: CASH,
            parent: 0x72151AC3,
            slot: 0xCE548CF5,
            quantity: 3990,
            delta: -5400,
        };
        e.lines[1] = Line {
            item: CASH,
            parent: CHECKING[0].0,
            slot: CHECKING[0].1,
            quantity: 10650,
            delta: 5400,
        };
        let p = classify(0, [10611, 459509, 0], e.balances, &[e], Debit::default(), 0).unwrap();
        assert_eq!(p.delta(), Some(5400));
        assert_eq!(p.kind, TRANSFER);
    }
}
