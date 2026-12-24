//! Last host save events, for diagnostics only. A committed destination
//! and an inferred load have different meanings. Never choose a file here.
use super::*;
use vicki_mod_api::{SAVE_COMMITTED, SAVE_DELETED, SLOT_COMMITTED, SLOT_DELETED, SLOT_INFERRED};

pub const MASK: u32 = LOAD_OBSERVED | SAVE_COMMITTED | SAVE_DELETED;
static EVENTS: Mutex<Events> = Mutex::new(Events {
    load: None,
    commit: None,
    delete: None,
    revision: 0,
});

#[derive(Default, Serialize)]
struct Events {
    revision: u64,
    load: Option<Notice>,
    commit: Option<Notice>,
    delete: Option<Notice>,
}

#[derive(Serialize)]
struct Notice {
    sequence: u64,
    generation: u64,
    slot: Option<String>,
}

impl Events {
    fn event(&mut self, e: &GameEventV1) {
        let (target, expected) = match e.kind {
            LOAD_OBSERVED => (&mut self.load, SLOT_INFERRED),
            SAVE_COMMITTED => (&mut self.commit, SLOT_COMMITTED),
            SAVE_DELETED => (&mut self.delete, SLOT_DELETED),
            _ => return,
        };
        self.revision += 1;
        *target = Some(Notice {
            sequence: e.sequence,
            generation: e.generation,
            slot: (e.slot_state == expected
                && e.slot.starts_with(b"SARC")
                && e.slot[4..].iter().all(u8::is_ascii_digit))
            .then(|| String::from_utf8_lossy(&e.slot).into_owned()),
        });
    }
}

pub fn record(event: &GameEventV1) {
    EVENTS.lock().event(event);
}

pub fn snapshot() -> Value {
    json!(&*EVENTS.lock())
}

pub fn interactions() -> Value {
    let Some(view) = vickimod_sdk::interactions::read() else {
        return Value::Null;
    };
    let channels =
        view.channels()
            .iter()
            .map(|c| {
                let actions: Vec<_> = c.actions().iter().map(|a| json!({
            "action": a.action_hash, "held": a.pressed, "suppressed": a.suppress_vanilla
        })).collect();
                let markers: Vec<_> = c
                    .markers()
                    .iter()
                    .map(|m| {
                        json!({
                            "position": m.pos, "style": m.state, "alpha": m.alpha
                        })
                    })
                    .collect();
                json!({"channel": c.id, "prompt": c.prompt(), "actions": actions,
               "markers": markers, "partial": c.truncated})
            })
            .collect::<Vec<_>>();
    json!({"partial":view.partial,"channels":channels})
}

#[cfg(windows)]
pub(super) fn rendering() -> serde_json::Value {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "vickimod_core.dll\0".encode_utf16().collect();
    // SAFETY: Core remains loaded throughout the Playground callback. The
    // versioned status function takes no arguments and returns a packed u32.
    let raw = unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return serde_json::Value::Null;
        }
        let Some(sym) = GetProcAddress(module, c"vickimod_core_station_status_v1".as_ptr().cast())
        else {
            return serde_json::Value::Null;
        };
        std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> u32,
        >(sym)()
    };
    let prompt = [
        "off",
        "idle",
        "waiting",
        "granted",
        "completed",
        "removing",
        "refused",
        "owner_missing",
    ]
    .get((raw & 255) as usize)
    .copied()
    .unwrap_or("unknown");
    let count = (raw >> 8) & 255;
    serde_json::json!({"native_prompt":prompt,"dx12_service":raw&65536!=0,"submitted":(count<=3).then_some(count),"rejected":count==255})
}

#[cfg(not(windows))]
pub(super) fn rendering() -> serde_json::Value {
    serde_json::Value::Null
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_load_and_commit_distinct_and_reports_unknown_deletions() {
        let mut e = GameEventV1 {
            size: size_of::<GameEventV1>() as _,
            kind: LOAD_OBSERVED,
            sequence: 1,
            generation: 1,
            scope: 1,
            slot_state: SLOT_INFERRED,
            reserved: 0,
            slot: *b"SARC0001",
        };
        let mut events = Events::default();
        events.event(&e);
        e.kind = SAVE_COMMITTED;
        e.slot_state = SLOT_COMMITTED;
        e.slot = *b"SARC0003";
        events.event(&e);
        e.kind = SAVE_DELETED;
        events.event(&e);
        assert_eq!(events.revision, 3);
        assert_eq!(events.load.unwrap().slot.as_deref(), Some("SARC0001"));
        assert_eq!(events.commit.unwrap().slot.as_deref(), Some("SARC0003"));
        assert!(events.delete.unwrap().slot.is_none());
    }
}
