//! Validation-only observation of script calls. Do not call a native here.
//! Inventory reports, script return values and BuckMe history are distinct.
use super::*;

type Handler = unsafe extern "system" fn(usize);
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Pickup,
    Config,
    Register,
    Add,
    Buy,
    Sell,
    Collection,
    Earned,
    SaleStat,
    ShopEntry,
    ShopExit,
    ApplyCollection,
    Commit,
    CreateObject,
}
use Kind::*;
pub(in crate::economy) struct Site {
    name: &'static str,
    pub(in crate::economy) hash: u64,
    pub(in crate::economy) rva: usize,
    pub(in crate::economy) signature: [u8; 16],
    displaced: usize,
    hook: Handler,
    kind: Kind,
}
// Whole Win64 instructions through the stack adjustment. No RIP-relative operands.
pub(in crate::economy) const SITES: &[Site] = &[
    Site {
        name: "CREATE_PICKUP",
        hash: 0xC22A05A7045F73AF,
        rva: 0x4C12CA0,
        signature: [
            0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0x90, 0x00, 0x00, 0x00, 0x83,
            0x79, 0x10,
        ],
        displaced: 13,
        hook: tap::<0>,
        kind: Pickup,
    },
    Site {
        name: "_SETUP_ENTITY_LOOT_CONFIG",
        hash: 0x489EE2373C24DB9B,
        rva: 0x3C16B80,
        signature: [
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x78,
            0x35, 0x48,
        ],
        displaced: 6,
        hook: tap::<1>,
        kind: Config,
    },
    Site {
        name: "_REGISTER_LOOTABLE_ENTITY",
        hash: 0x588B18CEA936D6EB,
        rva: 0x3C10650,
        signature: [
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x78,
            0x3C, 0x48,
        ],
        displaced: 6,
        hook: tap::<2>,
        kind: Register,
    },
    Site {
        name: "_INVENTORY_ADD_ITEM_BY_GUID",
        hash: 0x89A26B655BE4EE2C,
        rva: 0x3E89270,
        signature: [
            0x56, 0x48, 0x83, 0xEC, 0x30, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x0F, 0x88,
            0x92, 0x00,
        ],
        displaced: 5,
        hook: tap::<3>,
        kind: Add,
    },
    Site {
        name: "_INVENTORY_COMMIT_BUY_AWARD",
        hash: 0x805257DB900F3DE4,
        rva: 0x3E89760,
        signature: [
            0x56, 0x48, 0x83, 0xEC, 0x30, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x0F, 0x88,
            0x92, 0x00,
        ],
        displaced: 5,
        hook: tap::<4>,
        kind: Buy,
    },
    Site {
        name: "_INVENTORY_SELL_ITEM",
        hash: 0xBA84388F35C64927,
        rva: 0x3E8B110,
        signature: [
            0x56, 0x48, 0x83, 0xEC, 0x30, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x0F, 0x88,
            0x92, 0x00,
        ],
        displaced: 5,
        hook: tap::<5>,
        kind: Sell,
    },
    Site {
        name: "_INVENTORY_SET_TRANSACTION_ITEM_COLLECTION_INFO",
        hash: 0xDBEAF62AAB3C57DD,
        rva: 0x3E8B350,
        signature: [
            0x56, 0x48, 0x83, 0xEC, 0x30, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x0F, 0x88,
            0x97, 0x00,
        ],
        displaced: 5,
        hook: tap::<6>,
        kind: Collection,
    },
    Site {
        name: "_STAT_LOG_MONEY_EARNED",
        hash: 0x591D551A3AEFC4CC,
        rva: 0x44641C0,
        signature: [
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x78,
            0x2B, 0x48,
        ],
        displaced: 6,
        hook: tap::<7>,
        kind: Earned,
    },
    Site {
        name: "_STAT_LOG_MONEY_FROM_SALE",
        hash: 0x76964E85722C83E5,
        rva: 0x4464210,
        signature: [
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x78,
            0x2B, 0x48,
        ],
        displaced: 6,
        hook: tap::<8>,
        kind: SaleStat,
    },
    Site {
        name: "_TELEMETRY_SHOP_ENTRY",
        hash: 0x4A08B8D89855593D,
        rva: 0x44CAFC0,
        signature: [
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x78,
            0x35, 0x48,
        ],
        displaced: 6,
        hook: tap::<9>,
        kind: ShopEntry,
    },
    Site {
        name: "_TELEMETRY_SHOP_EXIT",
        hash: 0xD7E9B1D714DD08B9,
        rva: 0x44CB020,
        signature: [
            0x56, 0x48, 0x83, 0xEC, 0x20, 0x83, 0x79, 0x10, 0x00, 0x78, 0x21, 0x48, 0x8D, 0x35,
            0xAE, 0x94,
        ],
        displaced: 5,
        hook: tap::<10>,
        kind: ShopExit,
    },
    Site {
        name: "_INVENTORY_APPLY_ITEM_COLLECTION",
        hash: 0xF6ED769F4BE5742,
        rva: 0x3E896A0,
        signature: [
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x78,
            0x30, 0x48,
        ],
        displaced: 6,
        hook: tap::<11>,
        kind: ApplyCollection,
    },
    Site {
        name: "_INVENTORY_COMMIT_ITEMS",
        hash: 0x33A0BCDC3D828DE9,
        rva: 0x3E899A0,
        signature: [
            0x56, 0x48, 0x83, 0xEC, 0x30, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x0F, 0x88,
            0x92, 0x00,
        ],
        displaced: 5,
        hook: tap::<12>,
        kind: Commit,
    },
    Site {
        name: "_INVENTORY_COMMIT_ITEM_CHANGE",
        hash: 0xFE42D314AE5BFD32,
        rva: 0x3E89820,
        signature: [
            0x56, 0x48, 0x83, 0xEC, 0x30, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x0F, 0x88,
            0x92, 0x00,
        ],
        displaced: 5,
        hook: tap::<13>,
        kind: Commit,
    },
    Site {
        name: "_INVENTORY_COMMIT_ITEM_REQUEST",
        hash: 0xC9EDCC5CD8AED9FD,
        rva: 0x3E898E0,
        signature: [
            0x56, 0x48, 0x83, 0xEC, 0x30, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x0F, 0x88,
            0x92, 0x00,
        ],
        displaced: 5,
        hook: tap::<14>,
        kind: Commit,
    },
    Site {
        name: "CREATE_OBJECT",
        hash: 0x62D7F2A8EC299D67,
        rva: 0x4C12A70,
        signature: [
            0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x58, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89,
            0xCE, 0x78,
        ],
        displaced: 8,
        hook: tap::<15>,
        kind: CreateObject,
    },
    Site {
        name: "CREATE_OBJECT_NO_OFFSET",
        hash: 0xB5D931480F975EE7,
        rva: 0x4C129C0,
        signature: [
            0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x60, 0x83, 0x79, 0x10, 0x00,
            0x48, 0x89,
        ],
        displaced: 10,
        hook: tap::<16>,
        kind: CreateObject,
    },
    Site {
        name: "_OVERRIDE_ENTITY_LOOT_TYPE",
        hash: 0x977B4F1DC245AD87,
        rva: 0x3C0F910,
        signature: [
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x78,
            0x35, 0x48,
        ],
        displaced: 6,
        hook: tap::<17>,
        kind: Config,
    },
    Site {
        name: "_SET_INTERACTION_LOOT_TABLE",
        hash: 0x44726F38EDF74992,
        rva: 0x44C33F0,
        signature: [
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xCE, 0x78,
            0x35, 0x48,
        ],
        displaced: 6,
        hook: tap::<18>,
        kind: Config,
    },
];
static ORIGINALS: [AtomicUsize; SITES.len()] = [const { AtomicUsize::new(0) }; SITES.len()];
static NOTES: Mutex<VecDeque<Note>> = Mutex::new(VecDeque::new());
static TAGS: std::sync::OnceLock<std::hash::RandomState> = std::sync::OnceLock::new();

fn entity_tag(args: usize, tags: &std::hash::RandomState) -> Option<u64> {
    use std::hash::BuildHasher;
    let cells = read::<[u64; 2]>(args, 0)?;
    if matches!(cells[0], 0 | u64::MAX) {
        return None;
    }
    // No pointer or handle leaves this scope. Match only in this process.
    Some(tags.hash_one(cells))
}
static MISSED: AtomicUsize = AtomicUsize::new(0);

pub(super) fn install(mgr: &mut DetourManager, base: usize) -> Result<usize, String> {
    let mut specs = Vec::with_capacity(SITES.len());
    for (i, site) in SITES.iter().enumerate() {
        if crate::game_thread::native_rva(site.hash) != Some(site.rva as u32)
            || peek_val::<[u8; 16]>(base + site.rva) != Some(site.signature)
        {
            return Err(format!("unrecognized {}", site.name));
        }
        specs.push(DetourSpec {
            name: site.name,
            target: base + site.rva,
            entry: &site.signature[..site.displaced],
            rip_relative: &[],
            hook: site.hook as usize,
            original: &ORIGINALS[i],
        });
    }
    TAGS.get_or_init(std::hash::RandomState::new);
    NOTES.lock().reserve(LIMIT);
    mgr.install_all_atomic(&specs)
}

struct Note {
    epoch: u64,
    at: Instant,
    revision: u64,
    site: &'static Site,
    scalar: Option<u32>,
    entity_tag: Option<u64>,
    model: Option<u64>,
    position: Option<vickimod_sdk::math::Vec3>,
    fields: Option<[u32; 5]>,
    result: Option<i32>,
}
// Buy/sell use distinct managed requests. Only read scalar offsets consumed by
// the matching title functions. Unknown descriptors must remain opaque.
fn fields(kind: Kind, args: usize) -> Option<[u32; 5]> {
    let (tag, offsets) = match kind {
        Buy => (0x447d103c1b7c54u64, [8, 12, 20, 24, 28]),
        Sell => (0u64.wrapping_sub(0x10e3779cff478330), [8, 36, 40, 44, 48]),
        _ => return None,
    };
    let request = read::<usize>(args, 8)?;
    let descriptor = read::<usize>(request, 0)?;
    if read::<u64>(descriptor, 16)? != tag {
        return None;
    }
    let mut values = [0; 5];
    for (v, offset) in values.iter_mut().zip(offsets) {
        *v = read(request, offset)?;
    }
    Some(values)
}

fn position(kind: Kind, count: i32, args: usize) -> Option<vickimod_sdk::math::Vec3> {
    if count >= 3 && matches!(kind, CreateObject | Pickup) {
        read::<vickimod_sdk::math::Vec3>(args, 8).filter(|p| vickimod_sdk::loot::nearby::valid(*p))
    } else {
        None
    }
}

impl Note {
    fn start(ctx: usize, site: &'static Site) -> Option<Self> {
        // Negative counts select the title's alternate dispatch path.
        let count = read::<i32>(ctx, 16)?;
        if !(0..=32).contains(&count) {
            return None;
        }
        let args = read::<usize>(ctx, 0)?;
        let scalar = match site.kind {
            Register | ShopExit | CreateObject => None,
            Config if count < 3 => None,
            Config => read(args, 16),
            _ => read(args, 0),
        };
        Some(Self {
            epoch: super::super::accounts::epoch(),
            // The 1.0.2.1 object and pickup handlers copy the packed
            // vector at args + 8. Never retain or query a returned handle.
            position: if super::super::nearby::enabled() {
                position(site.kind, count, args)
            } else {
                None
            },
            at: Instant::now(),
            revision: crate::host::economy_revision(),
            site,
            scalar,
            entity_tag: if matches!((site.kind, count), (Config, 3..) | (Register, 2..)) {
                TAGS.get().and_then(|tags| entity_tag(args, tags))
            } else {
                None
            },
            model: if site.kind == CreateObject {
                read(args, 0)
            } else {
                None
            },
            fields: fields(site.kind, args),
            result: None,
        })
    }
    fn render(&self, now: Instant) -> String {
        let age = now.saturating_duration_since(self.at).as_millis();
        let mut text = format!(
            "route={} rev={} age_ms={age}",
            self.site.name, self.revision
        );
        use std::fmt::Write;
        if let Some(model) = self.model {
            let _ = write!(text, " model={model:016X}");
        }
        if let Some(v) = self.scalar {
            let label = match self.site.kind {
                Add | Buy | Sell | Commit => "inventory",
                Collection | ApplyCollection => "collection",
                ShopEntry => "shop_arg",
                Config => "config",
                Pickup => "pickup",
                _ => "arg0",
            };
            let _ = write!(text, " {label}={v:08X}");
        }
        if let Some(values) = self.fields {
            let _ = write!(text, " request_fields={values:08X?}");
        }
        if let Some(value) = self.result {
            let label = match self.site.kind {
                Add | Buy | Sell | Commit | ApplyCollection => "returned_tx",
                _ => "accepted",
            };
            let _ = write!(text, " {label}={value}");
        }
        text
    }
}

unsafe fn forward(ctx: usize, site: &'static Site, original: Handler) -> Option<Note> {
    let note = Note::start(ctx, site);
    // SAFETY: caller supplies the original Win64 handler and its unmodified context.
    unsafe { original(ctx) };
    let mut note = note?;
    if matches!(
        site.kind,
        Add | Buy | Sell | Commit | ApplyCollection | Register | Collection
    ) {
        note.result = read::<usize>(ctx, 8).and_then(|p| read(p, 0));
    }
    Some(note)
}

unsafe extern "system" fn tap<const I: usize>(ctx: usize) {
    // SAFETY: install checks the native hash, RVA and full entry before
    // publishing a trampoline. Each site uses its own original.
    let original = unsafe { std::mem::transmute::<usize, Handler>(ORIGINALS[I].load(Acquire)) };
    let Some(note) = (unsafe { forward(ctx, &SITES[I], original) }) else {
        return;
    };
    if matches!(note.site.kind, ShopEntry | ShopExit) {
        let id = if note.site.kind == ShopEntry {
            note.scalar.unwrap_or(0)
        } else {
            0
        };
        SHOP_ID.store(0, Release);
        if let Some(mut context) = SHOP_CONTEXT.try_lock() {
            *context = Some((note.epoch, note.at));
            SHOP_ID.store(id as usize, Release);
        }
    }
    if let Some(mut q) = NOTES.try_lock()
        && q.len() < LIMIT
    {
        q.push_back(note);
    } else {
        MISSED.fetch_add(1, Relaxed);
    }
}
// Shop telemetry spans purchase-related save revisions. Treat this as a
// nearby session only. Neither this value nor a reason identifies a payee.
static SHOP_ID: AtomicUsize = AtomicUsize::new(0);
static SHOP_CONTEXT: Mutex<Option<(u64, Instant)>> = Mutex::new(None);
pub(super) fn shop(now: Instant, epoch: u64) -> u32 {
    let guard = SHOP_CONTEXT.lock();
    if guard.is_some_and(|(seen, at)| {
        seen == epoch && now >= at && now.duration_since(at).as_secs() < 600
    }) {
        SHOP_ID.load(Acquire) as u32
    } else {
        0
    }
}
pub(super) fn drain(now: Instant, logs: &mut Vec<String>, links: &mut Vec<super::links::Link>) {
    let missed = MISSED.swap(0, Relaxed);
    if missed != 0 {
        super::tracker::discard_world_links();
        logs.push(format!("routes_dropped={missed}"));
    }
    let notes = NOTES.lock().drain(..).collect::<Vec<_>>();
    for n in notes {
        if missed == 0 {
            use crate::economy::loot_spawn::Request;
            let request = match n.site.kind {
                CreateObject => n.model.map(Request::Object),
                Config => n.scalar.map(Request::Config),
                Pickup => n.scalar.map(Request::Pickup),
                _ => None,
            };
            if let Some(tag) = n.entity_tag {
                let q = match (n.site.kind, n.scalar, n.result) {
                    (Config, Some(v), _) if v != 0 => {
                        let kind = match n.site.hash {
                            0x489EE2373C24DB9B => 1,
                            0x977B4F1DC245AD87 => 2,
                            0x44726F38EDF74992 => 3,
                            _ => 0,
                        };
                        Request::Entity {
                            at: n.at,
                            tag,
                            config: Some((kind, v)),
                        }
                    }
                    (Register, _, Some(1)) => Request::Entity {
                        at: n.at,
                        tag,
                        config: None,
                    },
                    _ => Request::Rejected(tag),
                };
                if let Some((kind, config)) =
                    super::tracker::world_request(now, n.at, n.epoch, n.revision, q)
                {
                    logs.push(format!("loot_entity_link rev={} kind={kind} config={config:08X} mapping=unverified", n.revision));
                }
            }
            if let Some(request) = request {
                if let Some(pos) = n.position {
                    super::super::nearby::record(n.at, n.epoch, n.revision, pos, n.model, n.scalar);
                }
                let _ = super::tracker::world_request(now, n.at, n.epoch, n.revision, request);
            }
        }
        if missed == 0
            && matches!(n.site.kind, Add | Buy | Sell | Commit | ApplyCollection)
            && let Some(tx) = n.result
        {
            links.push(super::links::Link {
                at: n.at,
                rev: n.revision,
                epoch: n.epoch,
                tx: tx as u32,
                via: n.site.name,
            });
        }
        logs.push(n.render(now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_spawn_positions_require_the_whole_vector() {
        let mut args = [17u32, 0, 1f32.to_bits(), 2f32.to_bits(), 3f32.to_bits(), 0];
        let p = args.as_ptr() as usize;
        std::hint::black_box(&args);
        for site in [&SITES[0], &SITES[15], &SITES[16]] {
            assert_eq!(
                position(site.kind, 3, p),
                Some(vickimod_sdk::math::Vec3::new(1., 2., 3.))
            );
            assert!(position(site.kind, 2, p).is_none());
        }
        args[2] = f32::NAN.to_bits();
        std::hint::black_box(&args);
        assert!(position(Pickup, 3, p).is_none());
    }
    #[test]
    fn loot_spawn_tag_compares_both_handle_cells() {
        let key = std::hash::RandomState::new();
        let tag = |v: [u64; 2]| entity_tag(std::hint::black_box(&v).as_ptr() as usize, &key);
        assert_eq!(tag([0, 1]), None);
        assert_eq!(tag([1, 2]), tag([1, 2]));
        assert_ne!(tag([1, 2]), tag([1, 3]));
    }
    #[test]
    fn forwards_every_site_and_only_reads_known_results() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "system" fn original(ctx: usize) {
            CALLS.fetch_add(1, Relaxed);
            unsafe {
                *((*(ctx as *const [usize; 3]))[1] as *mut u64) = 123;
            }
        }
        let args = [17usize, 0, 42];
        let mut result = 0u64;
        let mut ctx = [
            args.as_ptr() as usize,
            (&mut result as *mut u64) as usize,
            3,
        ];
        for (i, site) in SITES.iter().enumerate() {
            result = 0;
            let n = unsafe { forward(ctx.as_ptr() as usize, site, original) }.unwrap();
            assert_eq!(CALLS.load(Relaxed), i + 1);
            assert_eq!(result, 123);
            assert_eq!(
                n.result.is_some(),
                matches!(
                    site.kind,
                    Add | Buy | Sell | Commit | ApplyCollection | Register | Collection
                )
            );
            assert_eq!(
                n.scalar,
                match site.kind {
                    Register | ShopExit | CreateObject => None,
                    Config => Some(42),
                    _ => Some(17),
                }
            );
            assert_eq!(n.model, (site.kind == CreateObject).then_some(17));
            assert!(n.fields.is_none());
            assert!(n.render(Instant::now()).contains(site.name));
        }
        ctx[2] = 2;
        let partial = Note::start(ctx.as_ptr() as usize, &SITES[1]).unwrap();
        assert!(partial.scalar.is_none());
        assert!(partial.entity_tag.is_none());
        ctx[2] = usize::MAX;
        assert!(unsafe { forward(ctx.as_ptr() as usize, &SITES[0], original) }.is_none());
        assert_eq!(CALLS.load(Relaxed), SITES.len() + 1);
    }
    #[test]
    fn typed_requests_ignore_wrong_descriptors() {
        for (kind, tag, want) in [
            (Buy, 0x447d103c1b7c54u64, [2, 3, 5, 6, 7]),
            (
                Sell,
                0u64.wrapping_sub(0x10e3779cff478330),
                [2, 9, 10, 11, 12],
            ),
        ] {
            let desc = [0, 0, tag];
            let mut req = [0u32; 13];
            for (i, v) in req.iter_mut().enumerate() {
                *v = i as u32;
            }
            let addr = desc.as_ptr() as usize;
            req[0] = addr as u32;
            req[1] = (addr >> 32) as u32;
            let args = [0usize, req.as_ptr() as usize];
            let p = std::hint::black_box(args.as_ptr()) as usize;
            assert_eq!(fields(kind, p), Some(want));
            assert_eq!(fields(if kind == Buy { Sell } else { Buy }, p), None);
        }
    }
}
