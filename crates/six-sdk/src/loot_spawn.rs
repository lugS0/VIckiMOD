//! Planning and observation. A plan describes intended world loot. It does not
//! create entities, change inventory or mark an interior slot as collected.
//!
//! ```
//! use six_sdk::{loot::{Stack, WEED}, loot_spawn::Plan, math::Vec3};
//! let at = Vec3::new(1.0, 2.0, 3.0);
//! let prop = Plan::prop(at, WEED).unwrap();
//! let bag = Plan::filled(at, &[Stack { item: WEED, count: 10 }]).unwrap();
//! assert_eq!(bag.items()[0].count, 10);
//! ```
use crate::{
    catalog::LootSpawn,
    loot::{self, Bag, Item, Stack},
    math::Vec3,
};
use serde::Serialize;

/// Validation-only one-unit pickup in an equipped fillable bag.
pub mod trial;
pub mod world;
pub mod content;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Form {
    Prop,
    EmptyBag,
    FilledBag,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidPosition,
    EmptyContents,
    InvalidItem,
    InvalidCount,
    TooManyStacks,
    UnknownItem(u32),
    UnsupportedItem(u32),
    MissingBag,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    position: Vec3,
    form: Form,
    items: Vec<Stack>,
}
impl Plan {
    pub fn prop(position: Vec3, item: u32) -> Result<Self, Error> {
        Self::new(position, Form::Prop, &[Stack { item, count: 1 }])
    }
    pub fn empty(position: Vec3) -> Result<Self, Error> {
        Self::new(position, Form::EmptyBag, &[])
    }
    pub fn filled(position: Vec3, items: &[Stack]) -> Result<Self, Error> {
        if items.is_empty() {
            return Err(Error::EmptyContents);
        }
        Self::new(position, Form::FilledBag, items)
    }
    /// Reuse a configured interior position. Choose an explicit item ID.
    /// Interior base_value and prop_hash cannot determine native contents.
    pub fn at_interior(anchor: &LootSpawn, item: u32) -> Result<Self, Error> {
        Self::prop(anchor.pos, item)
    }
    /// Copy a confirmed manifest, excluding actor, inventory and world handles.
    pub fn from_bag(position: Vec3, bag: &Bag) -> Result<Self, Error> {
        if !crate::economy::valid(bag) {
            return Err(Error::MissingBag);
        }
        match bag.contents() {
            Some(items) => Self::filled(position, items),
            None => Self::empty(position),
        }
    }
    fn new(position: Vec3, form: Form, items: &[Stack]) -> Result<Self, Error> {
        if ![position.x, position.y, position.z]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err(Error::InvalidPosition);
        }
        // The current SDK snapshot format can verify at most 20 stacks.
        // This is not an in-game capacity or permission to create an item.
        if items.len() > 20 {
            return Err(Error::TooManyStacks);
        }
        let mut counts = std::collections::BTreeMap::<u32, i64>::new();
        for s in items {
            if matches!(s.item, 0 | loot::BAG | loot::FILLABLE_BAG) {
                return Err(Error::InvalidItem);
            }
            if s.count <= 0 {
                return Err(Error::InvalidCount);
            }
            let count = counts.entry(s.item).or_default();
            *count = count
                .checked_add(s.count)
                .filter(|n| *n <= i64::from(i32::MAX))
                .ok_or(Error::InvalidCount)?;
        }
        Ok(Self {
            position,
            form,
            items: counts
                .into_iter()
                .map(|(item, count)| Stack { item, count })
                .collect(),
        })
    }
    pub fn form(&self) -> Form {
        self.form
    }
    pub fn position(&self) -> Vec3 {
        self.position
    }
    pub fn items(&self) -> &[Stack] {
        &self.items
    }
    /// Reject currency, nested containers and unresolved items. A successful
    /// lookup does not imply a verified spawn or fill operation exists.
    pub fn check_catalog(&self, lookup: impl FnMut(u32) -> Option<Item>) -> Result<(), Error> {
        self.summarize(lookup).map(|_| ())
    }
    fn summarize(&self, mut lookup: impl FnMut(u32) -> Option<Item>) -> Result<[i64; 3], Error> {
        let mut categories = [0; 3];
        for s in &self.items {
            let item = lookup(s.item)
                .filter(|i| i.id == s.item)
                .ok_or(Error::UnknownItem(s.item))?;
            let i = match item.category {
                loot::JEWELRY => 0,
                loot::MARKED_BILLS => 1,
                loot::NARCOTICS => 2,
                _ => return Err(Error::UnsupportedItem(s.item)),
            };
            // At most 20 distinct rows, each bounded by i32::MAX.
            categories[i] += s.count;
        }
        Ok(categories)
    }
}
/// Outstanding requirements for a native operation. Seeing a model or a
/// registration on the same tick as a purchase cannot satisfy any of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Blocker {
    EntityOwnershipAndCleanup,
    LootConfiguration,
    ContainerInventory,
    CapacityAndFill,
    NativePickup,
}

/// Quantities in a proposal. These have no monetary value. The order in
/// `categories` is jewelry, marked bills, narcotics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Preview {
    pub form: Form,
    pub stacks: usize,
    pub units: i64,
    pub categories: [i64; 3],
    pub blockers: Vec<Blocker>,
}

impl Plan {
    /// Validate against the installed catalog, then present a dry run with
    /// explicit dependencies. Counts are exact units, never estimated prices.
    pub fn preview(&self, lookup: impl FnMut(u32) -> Option<Item>) -> Result<Preview, Error> {
        use Blocker::*;
        let categories = self.summarize(lookup)?;
        let mut blockers = vec![EntityOwnershipAndCleanup];
        match self.form {
            Form::Prop => blockers.push(LootConfiguration),
            Form::EmptyBag => blockers.push(ContainerInventory),
            Form::FilledBag => blockers.extend([ContainerInventory, CapacityAndFill]),
        }
        blockers.push(NativePickup);
        Ok(Preview {
            form: self.form,
            stacks: self.items.len(),
            units: categories.iter().sum(),
            categories,
            blockers,
        })
    }

    /// Compare a confirmation sample in any row order. No inventory handle,
    /// actor, or position is implied by a content match. A missing snapshot
    /// never confirms an empty bag. A loose prop cannot match a bag.
    pub fn matches_bag(&self, bag: &Bag) -> bool {
        self.form != Form::Prop && Self::from_bag(self.position, bag).as_ref() == Ok(self)
    }
}

/// Independent signals since the last validation context change. World
/// requests are global and may involve unrelated objects. The last model,
/// configuration and pickup must never be treated as a recipe for the item.
/// A bag creation or addition comes from a matching player inventory report.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize)]
pub struct Observation {
    pub actor: u32,
    pub sequence: u64,
    pub object_requests: u32,
    pub last_model: u64,
    pub last_config: u32,
    pub last_pickup: u32,
    pub registrations: u32,
    pub accepted: u32,
    pub last_flags: [u32; 3],
    /// Accepted registrations paired with a config call on the same
    /// transient entity input. Never establishes an item or model mapping.
    pub same_entity_links: u32,
    pub last_linked_config: u32,
    /// 1 = setup, 2 = loot type override, 3 = interaction table.
    pub last_linked_kind: u32,
    pub bag_creations: u32,
    pub collections: u32,
    pub last_transaction: u32,
    pub last_container: u32,
    pub last_item: u32,
    pub last_delta: i64,
    /// Quantity of the last collected item in that slot after collection.
    pub last_total: i64,
}

#[repr(C)]
pub struct ObservationApiV1 {
    pub size: u32,
    pub version: u32,
    pub latest: extern "system" fn() -> Observation,
}

/// Read the current opt-in diagnostic series. No hooks are installed by the
/// consumer. Older Cores, stale contexts and sessions with no signals return None.
#[cfg(windows)]
pub fn observe() -> Option<Observation> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll".encode_utf16().chain([0]).collect();
    // SAFETY: resident Core exports this specific read-only v1 table.
    let api = unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        let sym = GetProcAddress(module, c"six_core_loot_observation_v1".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const ObservationApiV1,
        >(sym);
        get().as_ref()?
    };
    if api.version != 1 || (api.size as usize) < size_of::<ObservationApiV1>() {
        return None;
    }
    let entry = (api.latest)();
    (entry.sequence != 0 && entry.actor <= 1 && entry.accepted <= entry.registrations)
        .then_some(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use loot::WEED;
    #[test]
    fn native_mix_keeps_equal_labels_separate_and_counts_exact_units() {
        let items = [
            (0x0E75D177, 6),
            (WEED, 5),
            (0xC7E59BAC, 1),
            (0xF0C21B48, 6),
            (0x961EDE90, 2),
        ];
        let mut bag = Bag {
            inventory: 1,
            source: loot::TREE,
            len: 5,
            ..Default::default()
        };
        for (s, (item, count)) in bag.stacks.iter_mut().zip(items) {
            *s = Stack { item, count };
        }
        let plan = Plan::from_bag(Vec3::ZERO, &bag).unwrap();
        let summary = plan
            .preview(|id| {
                Some(Item {
                    id,
                    category: match id {
                        0x0E75D177 => loot::MARKED_BILLS,
                        WEED => loot::NARCOTICS,
                        _ => loot::JEWELRY,
                    },
                    ..Default::default()
                })
            })
            .unwrap();
        assert_eq!(summary.categories, [9, 6, 5]);
        assert_eq!((summary.stacks, summary.units), (5, 20));
        assert!(summary.blockers.contains(&Blocker::CapacityAndFill));
        assert!(plan.matches_bag(&bag));
        bag.stacks.swap(1, 2);
        assert!(plan.matches_bag(&bag));
        bag.stacks[0].count -= 1;
        assert!(!plan.matches_bag(&bag));
        bag.stacks[0].count += 1;
        bag.stacks[1] = bag.stacks[0];
        assert!(!plan.matches_bag(&bag));
    }
    #[test]
    fn empty_requires_live_empty_evidence_and_props_never_match_bags() {
        let empty = Plan::empty(Vec3::ZERO).unwrap();
        assert!(!empty.matches_bag(&Bag::default()));
        let mut bag = Bag {
            inventory: 1,
            source: loot::COLLECTION,
            ..Default::default()
        };
        assert!(empty.matches_bag(&bag));
        assert_eq!(empty.preview(|_| None).unwrap().units, 0);
        let prop = Plan::prop(Vec3::ZERO, WEED).unwrap();
        bag.len = 1;
        bag.stacks[0] = Stack {
            item: WEED,
            count: 1,
        };
        assert!(!empty.matches_bag(&bag));
        assert!(!prop.matches_bag(&bag));
        let report = prop
            .preview(|id| {
                Some(Item {
                    id,
                    category: loot::NARCOTICS,
                    ..Default::default()
                })
            })
            .unwrap();
        assert!(report.blockers.contains(&Blocker::LootConfiguration));
        assert_eq!(report.categories, [0, 0, 1]);
        assert_eq!(
            prop.preview(|_| Some(Item::default())),
            Err(Error::UnknownItem(WEED))
        );
    }
    #[test]
    fn mixed_bag_uses_ids_and_counts_not_prices() {
        let bag = Plan::filled(
            Vec3::ZERO,
            &[
                Stack {
                    item: WEED,
                    count: 6,
                },
                Stack {
                    item: 0x961EDE90,
                    count: 2,
                },
                Stack {
                    item: WEED,
                    count: 4,
                },
            ],
        )
        .unwrap();
        assert_eq!(bag.form(), Form::FilledBag);
        assert_eq!(
            bag.items(),
            &[
                Stack {
                    item: 0x961EDE90,
                    count: 2
                },
                Stack {
                    item: WEED,
                    count: 10
                }
            ]
        );
        assert_eq!(
            bag.check_catalog(|id| Some(Item {
                id,
                category: loot::CASH,
                ..Default::default()
            })),
            Err(Error::UnsupportedItem(0x961EDE90))
        );
        assert_eq!(
            bag.check_catalog(|_| None),
            Err(Error::UnknownItem(0x961EDE90))
        );
    }
    #[test]
    fn rejects_unconfirmed_or_unrepresentable_plans() {
        let at = Vec3::ZERO;
        assert_eq!(Plan::from_bag(at, &Bag::default()), Err(Error::MissingBag));
        assert_eq!(
            Plan::prop(Vec3::new(f32::NAN, 1., 2.), WEED),
            Err(Error::InvalidPosition)
        );
        assert_eq!(Plan::prop(at, loot::BAG), Err(Error::InvalidItem));
        assert_eq!(Plan::filled(at, &[]), Err(Error::EmptyContents));
        for count in [-1, 0, i64::MAX] {
            assert_eq!(
                Plan::filled(at, &[Stack { item: WEED, count }]),
                Err(Error::InvalidCount)
            );
        }
        assert_eq!(
            Plan::filled(
                at,
                &[Stack {
                    item: WEED,
                    count: 1
                }; 21]
            ),
            Err(Error::TooManyStacks)
        );
        assert_eq!(
            Plan::filled(
                at,
                &[
                    Stack {
                        item: WEED,
                        count: i32::MAX.into()
                    },
                    Stack {
                        item: WEED,
                        count: 1
                    }
                ]
            ),
            Err(Error::InvalidCount)
        );
    }
}
