//! A stricter observation than a net change. Require one report, known
//! currency locations, and matching player balances on both sides.
use super::*;
use vickimod_sdk::payments::{CHEQUING, Debit, PaymentsApiV1, WALLET};

const SERVICE: (u32, u32) = (0xC2ED5A52, 0x05A6C39D);
const POCKET: (u32, u32) = (0xED7F9A66, 0xF8248DC6);
const PRIMARY: (u32, u32) = (0x26457C8E, 0x006854CF);
const SECOND: (u32, u32) = (0x00FC0216, 0x9E5F7B71);

pub(super) fn single(
    actor: u32,
    before: [i64; 3],
    after: [i64; 3],
    events: &[Event],
) -> Option<Debit> {
    let mut monetary = events
        .iter()
        .filter(|e| e.rows().iter().any(|l| l.item == CASH && l.delta != 0));
    let e = monetary.next()?;
    if monetary.next().is_some()
        || e.total as usize > e.lines.len()
        || e.balances[..2] != after[..2]
        || before[2] != after[2]
    {
        return None;
    }
    let mut debit = Debit {
        actor,
        transaction: e.id,
        reason: e.tags[2],
        source_kind: e.source_kind,
        ..Default::default()
    };
    match (e.kind, e.code) {
        SERVICE if before[1] == after[1] => {
            let [line] = e.rows() else {
                return None;
            };
            if (line.parent, line.slot) != POCKET || line.quantity != after[0] {
                return None;
            }
            debit.method = WALLET;
            debit.before = before[0];
            debit.after = after[0];
        }
        PURCHASE if before[0] == after[0] => {
            purchase(e)?;
            debit.method = CHEQUING;
            debit.before = before[1];
            debit.after = after[1];
        }
        _ => return None,
    }
    let mut seen = 0;
    for line in e.rows().iter().filter(|l| l.item == CASH) {
        let bit = match (line.parent, line.slot) {
            POCKET if debit.method == WALLET => 1,
            PRIMARY if debit.method == CHEQUING => 2,
            SECOND if debit.method == CHEQUING => 4,
            _ => return None,
        };
        if seen & bit != 0 || line.delta >= 0 {
            return None;
        }
        seen |= bit;
        *debit.parts.get_mut(debit.stacks as usize)? = line.delta.checked_neg()?;
        debit.stacks += 1;
    }
    debit.amount()?;
    Some(debit)
}

extern "system" fn last_debit() -> Debit {
    if !crate::host::economy_current() {
        return Debit::default();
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
        .map(|t| t.debit)
        .unwrap_or_default()
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_payments_v1() -> *const PaymentsApiV1 {
    static API: PaymentsApiV1 = PaymentsApiV1 {
        size: size_of::<PaymentsApiV1>() as u32,
        version: 1,
        last_debit,
    };
    &API
}
