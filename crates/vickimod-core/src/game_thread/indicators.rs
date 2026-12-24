//! Projection is synchronous on the game's update thread. Only normalized
//! screen coordinates and an optional literal label cross the DX12 boundary.
use super::*;
use std::sync::OnceLock;
use vicki_mod_api::{ABI_VERSION, HostV1, OK};

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Anchor {
    x: f32,
    y: f32,
    style: u32,
    alpha: u32,
}
#[repr(C)]
struct Table {
    size: u32,
    version: u32,
    submit: unsafe extern "system" fn(*mut c_void, *const Anchor, usize, *const u8, usize) -> i32,
}

struct Service {
    context: *mut c_void,
    table: &'static Table,
}

// SAFETY: the original opaque context and immutable table live for the process.
// Only the VIcki callback reads that context. Submission copies all data.
unsafe impl Send for Service {}
unsafe impl Sync for Service {}
static SERVICE: OnceLock<Service> = OnceLock::new();
static RESULT: AtomicU32 = AtomicU32::new(0);

pub(crate) fn connect(host: &'static HostV1) {
    const NAME: &[u8] = b"world_indicators";
    const SIZE: u32 = size_of::<Table>() as u32;
    if std::env::var("VICKI_WORLD_INDICATORS").as_deref() != Ok("1")
        || std::env::var("VICKIMOD_CORE_SAVE_PROFILE").as_deref() != Ok("7d")
    {
        return;
    }
    let mut raw = std::ptr::null();
    // SAFETY: the validated host supplies the immutable ABI header on success.
    unsafe {
        if (host.query)(
            host.context,
            NAME.as_ptr(),
            NAME.len(),
            ABI_VERSION,
            SIZE,
            &mut raw,
        ) != OK
            || raw.is_null()
            || !raw.cast::<Table>().is_aligned()
            || raw.cast::<u32>().read() < SIZE
            || raw.cast::<u32>().add(1).read() != ABI_VERSION
        {
            return;
        }
        let _ = SERVICE.set(Service {
            context: host.context,
            table: &*raw.cast::<Table>(),
        });
    }
}

fn project(ind: DoorIndicatorV1, mut invoke: impl FnMut(&[u64]) -> u64) -> Option<Anchor> {
    let p = ind.pos;
    if ind.alpha == 0
        || ind.state > 5
        || ![p.x, p.y, p.z]
            .iter()
            .all(|v| v.is_finite() && v.abs() < 50_000.)
    {
        return None;
    }
    let (mut x, mut y) = (-1f32, -1f32);
    let xy = u64::from(p.x.to_bits()) | (u64::from(p.y.to_bits()) << 32);
    let ok = invoke(&[
        xy,
        u64::from(p.z.to_bits()),
        (&raw mut x) as u64,
        (&raw mut y) as u64,
    ]);
    (ok == 1 && (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some(Anchor {
        x,
        y,
        style: ind.state.into(),
        alpha: ind.alpha.into(),
    })
}

pub(super) fn frame(ui: &UiBridgeState) -> Vec<(DoorIndicatorV1, String)> {
    if SERVICE.get().is_none() || crate::dev_overlay::is_inspector_blocking_game_pad() {
        return vec![];
    }
    stations(ui)
}

fn stations(ui: &UiBridgeState) -> Vec<(DoorIndicatorV1, String)> {
    // Prioritize an active interaction over a nearby owned permit.
    let selected = interaction::selected(ui);
    let key = if interaction::enabled() {
        interaction::caption()
    } else {
        "Loot".into()
    };
    let mut rows = interaction::CHANNELS
        .into_iter()
        .filter_map(|id| {
            let ch = ui.channels.get(&id)?;
            let ind = *ch.indicators.first()?;
            let label = [
                ("~INPUT_LOOT~ ", key.as_str()),
                ("~INPUT_CONTEXT~ ", "Context"),
            ]
            .into_iter()
            .find_map(|(prefix, control)| {
                if interaction::enabled()
                    && (selected.is_some() || prefix == "~INPUT_LOOT~ ")
                    && Some(id) != selected
                {
                    return None;
                }
                let text = ch.prompt.strip_prefix(prefix)?.trim();
                (!text.is_empty() && text.len() <= 96 && !text.chars().any(char::is_control)).then(
                    || {
                        let label = format!("{control}  /  {text}");
                        if id == PERMIT_CHANNEL && interaction::enabled() {
                            label.replace(
                                "Back cancels",
                                &format!("{} cancels", interaction::cancel_label()),
                            )
                        } else {
                            label
                        }
                    },
                )
            })
            .unwrap_or_default();
            Some((ind, label))
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|(_, label)| label.is_empty());
    rows.truncate(3);
    rows
}

pub(super) fn draw(handler: Option<usize>, frame: &[(DoorIndicatorV1, String)]) -> bool {
    let mut first = false;
    let Some(service) = SERVICE.get() else {
        return false;
    };
    let Some(handler) = handler else { return false };
    let mut rows = [Anchor::default(); 3];
    let mut label = "";
    let mut count = 0;
    // A preview is exclusive with stations. Never invite collection
    // of a zero-quantity model. Keep the title call outside both locks.
    let preview;
    let frame = if !crate::dev_overlay::menu_open()
        && let Some((point, name)) = crate::economy::loot_spawn::world::display_anchor()
    {
        preview = [(
            DoorIndicatorV1 {
                pos: point + Vec3::new(0., 0., 0.3),
                state: 3,
                alpha: 235,
                _pad: [0; 2],
            },
            format!("{name}  /  Stay back"),
        )];
        &preview[..]
    } else {
        frame
    };
    for (i, (ind, text)) in frame.iter().take(rows.len()).enumerate() {
        // SAFETY: version-checked GET_SCREEN_COORD_FROM_WORLD_COORD. The two
        // independent f32 outputs remain live until the handler returns.
        if let Some(anchor) = project(*ind, |args| unsafe { call_native(handler, args)[0] }) {
            if count == 0 {
                label = text;
                first = i == 0 && !text.is_empty() && !text.ends_with("Stay back");
            }
            rows[count] = anchor;
            count += 1;
        }
    }
    if count == 0 && RESULT.load(Ordering::Relaxed) == 0 {
        return false;
    }
    // SAFETY: validated fixed table, synchronous spans, no retained pointers.
    let accepted = unsafe {
        (service.table.submit)(
            service.context,
            rows.as_ptr(),
            count,
            label.as_ptr(),
            label.len(),
        )
    } == OK;
    RESULT.store(if accepted { count as u32 } else { 255 }, Ordering::Release);
    first && accepted
}

/// Debug status only. A successful submission does not prove visibility.
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_station_status_v1() -> u32 {
    (prompts::status() & 0xff)
        | (RESULT.load(Ordering::Acquire) << 8)
        | ((SERVICE.get().is_some() as u32) << 16)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checkout_and_owned_permits_have_distinct_dx12_captions() {
        let mut ui = UiBridgeState::default();
        let channel = |prompt: &str| PluginUiChannel {
            indicators: vec![DoorIndicatorV1 {
                pos: Vec3::new(1., 1., 1.),
                state: 2,
                alpha: 235,
                _pad: [0; 2],
            }],
            prompt: prompt.into(),
            ..Default::default()
        };
        ui.channels.insert(1, channel("~INPUT_LOOT~ unrelated"));
        assert!(stations(&ui).is_empty());
        ui.channels.insert(0xec00_0007, channel(""));
        for (prompt, expected) in [
            ("~INPUT_LOOT~ Buy", "Loot  /  Buy"),
            ("~INPUT_CONTEXT~ Check permit", "Context  /  Check permit"),
            ("~INPUT_CONTEXT~ Bad\ntext", ""),
        ] {
            ui.channels.insert(0xec00_0011, channel(prompt));
            let rows = stations(&ui);
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].1, expected);
        }
    }

    #[test]
    fn screen_projection_checks_handler_and_both_coordinates() {
        let ind = DoorIndicatorV1 {
            pos: Vec3::new(4., -5., 6.),
            state: 2,
            alpha: 235,
            _pad: [0; 2],
        };
        let run = |ok, x: f32, y: f32| {
            project(ind, |args| {
                assert_eq!(args[0] as u32, 4f32.to_bits());
                assert_eq!((args[0] >> 32) as u32, (-5f32).to_bits());
                assert_eq!(args[1], u64::from(6f32.to_bits()));
                // SAFETY: project lends two f32 output cells for this call.
                unsafe {
                    *(args[2] as *mut f32) = x;
                    *(args[3] as *mut f32) = y;
                }
                ok
            })
        };
        assert_eq!(run(1, 0.5, 0.4).unwrap().alpha, 235);
        assert!(run(0, 0.5, 0.4).is_none());
        assert!(run(1, f32::NAN, 0.4).is_none());
        assert!(run(1, 0.2, 1.1).is_none());
        assert!(project(ind, |_| 1).is_none());
    }
}
