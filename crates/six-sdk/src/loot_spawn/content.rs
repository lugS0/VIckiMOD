//! Mod-owned item definitions, stack validation and persistent world sites.
//! Identity is the full namespaced key. Never pass a custom key to a native.
//! Consumers resolve dependencies again after a load. Hold missing content
//! dormant and keep its original record in the save callback.
use crate::math::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
mod collection;
pub use collection::{Collection, CollectionState};
pub const LIMIT: usize = 64;
pub const WIRE: usize = 768;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub id: String,
    pub name: String,
    /// An optional existing native catalog binding for a preview. Zero is unbound.
    pub native: u32,
    /// Optional content references. Registration never loads resources itself.
    pub model: Option<String>,
    pub icon: Option<String>,
    pub label: Option<String>,
    pub kind: Kind,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Kind {
    Item { group: String },
    Container { capacity: u32, accepts: Vec<String> },
}
fn part(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
pub fn key(s: &str) -> bool {
    s.len() <= 48 && s.split_once('.').is_some_and(|(a, b)| part(a) && part(b))
}
impl Definition {
    pub fn valid(&self) -> bool {
        key(&self.id)
            && !self.name.trim().is_empty()
            && self.name.len() <= 48
            && !self.name.chars().any(|c| c.is_control() || c == '~')
            && [self.model.as_ref(), self.icon.as_ref()]
                .into_iter()
                .flatten()
                .all(|s| key(s))
            && self.label.as_ref().is_none_or(|s| {
                s.starts_with("MOD_")
                    && s.len() > 4
                    && s.len() <= 48
                    && s.bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            })
            && match &self.kind {
                Kind::Item { group } => key(group),
                Kind::Container { capacity, accepts } => {
                    *capacity > 0
                        && !accepts.is_empty()
                        && accepts.len() <= 8
                        && accepts
                            .iter()
                            .enumerate()
                            .all(|(i, g)| key(g) && !accepts[..i].contains(g))
                }
            }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub position: Vec3,
    /// None for a loose stack. The container definition is independent of
    /// whatever the player is carrying.
    pub container: Option<String>,
    pub contents: BTreeMap<String, u32>,
    /// Game minutes until the next placement after verified collection.
    /// None makes collection permanent for this save.
    pub respawn: Option<u32>,
    pub collected_at: Option<u64>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Missing(String),
    WrongKind,
    Incompatible,
    Capacity,
}
impl Site {
    pub fn new(
        position: Vec3,
        container: Option<String>,
        items: impl IntoIterator<Item = (String, u32)>,
    ) -> Result<Self, Error> {
        let mut s = Site {
            position,
            container,
            contents: BTreeMap::new(),
            respawn: None,
            collected_at: None,
        };
        for (id, count) in items {
            if count == 0 || !key(&id) {
                return Err(Error::Invalid);
            }
            let row = s.contents.entry(id).or_default();
            *row = row.checked_add(count).ok_or(Error::Capacity)?;
            if s.contents.len() > LIMIT {
                return Err(Error::Capacity);
            }
        }
        if !s.valid() {
            return Err(Error::Invalid);
        }
        Ok(s)
    }
    pub fn valid(&self) -> bool {
        let p = self.position;
        [p.x, p.y, p.z]
            .iter()
            .all(|n| n.is_finite() && n.abs() <= 100_000.)
            && self.contents.len() <= LIMIT
            && self.respawn != Some(0)
            && self
                .container
                .as_ref()
                .map_or(self.contents.len() == 1, |s| key(s))
            && self.contents.iter().all(|(id, n)| key(id) && *n > 0)
    }
    /// Validate cross-mod dependencies and checked unit counts every time
    /// the site materializes. This method has no player inventory dependency.
    pub fn resolve(&self, mut get: impl FnMut(&str) -> Option<Definition>) -> Result<u32, Error> {
        if !self.valid() {
            return Err(Error::Invalid);
        }
        let mut lookup = |id: &str| {
            get(id)
                .filter(|d| d.id == id && d.valid())
                .ok_or_else(|| Error::Missing(id.into()))
        };
        let container = match &self.container {
            Some(id) => match lookup(id)?.kind {
                Kind::Container { capacity, accepts } => Some((capacity, accepts)),
                _ => return Err(Error::WrongKind),
            },
            None => None,
        };
        let mut sum = 0u32;
        for (id, n) in &self.contents {
            let Kind::Item { group } = lookup(id)?.kind else {
                return Err(Error::WrongKind);
            };
            sum = sum.checked_add(*n).ok_or(Error::Capacity)?;
            if let Some((cap, allowed)) = &container {
                if !allowed.contains(&group) {
                    return Err(Error::Incompatible);
                }
                if sum > *cap {
                    return Err(Error::Capacity);
                }
            }
        }
        Ok(sum)
    }
    pub fn available(&self, minute: u64) -> bool {
        self.valid()
            && self.collected_at.is_none_or(|start| {
                self.respawn.is_some_and(|delay| {
                    minute
                        .checked_sub(start)
                        .is_some_and(|d| d >= u64::from(delay))
                })
            })
    }
    /// Call only after the owning mod verifies collection, never on a preview.
    pub fn collected(&mut self, minute: u64) -> bool {
        if !self.available(minute) {
            return false;
        }
        self.collected_at = Some(minute);
        true
    }
}
// Fixed-size, owned, zero-padded messages avoid depending on Rust allocator
// or String layouts across the DLL boundary. Unknown fields fail closed.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Record(pub [u8; WIRE]);
impl Record {
    pub fn encode(d: &Definition) -> Option<Self> {
        if !d.valid() {
            return None;
        }
        let mut r = Self([0; WIRE]);
        serde_json::to_writer(&mut r.0[..WIRE - 1], d).ok()?;
        Some(r)
    }
    pub fn decode(&self) -> Option<Definition> {
        let n = self.0.iter().position(|&v| v == 0)?;
        if self.0[n..].iter().any(|&v| v != 0) {
            return None;
        }
        let d: Definition = serde_json::from_slice(&self.0[..n]).ok()?;
        d.valid().then_some(d)
    }
}
#[repr(C)]
pub struct ApiV1 {
    pub size: u32,
    pub version: u32,
    pub register: extern "system" fn(Record) -> bool,
    pub at: extern "system" fn(u32) -> Record,
    pub find: extern "system" fn(Key) -> Record,
}
#[cfg(windows)]
pub fn registry() -> Option<&'static ApiV1> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: Core is resident until shutdown. Check the table before use.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        let sym = GetProcAddress(module, c"six_core_content_v1".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const ApiV1,
        >(sym);
        let a = get().as_ref()?;
        (a.size as usize >= size_of::<ApiV1>() && a.version == 1).then_some(a)
    }
}
#[cfg(not(windows))]
pub fn registry() -> Option<&'static ApiV1> {
    None
}
impl ApiV1 {
    pub fn add(&self, d: &Definition) -> bool {
        Record::encode(d).is_some_and(|r| (self.register)(r))
    }
    pub fn lookup(&self, id: &str) -> Option<Definition> {
        if !key(id) {
            return None;
        }
        let mut k = [0; 48];
        k[..id.len()].copy_from_slice(id.as_bytes());
        (self.find)(Key(k)).decode().filter(|d| d.id == id)
    }
}
#[repr(C)]
pub struct Key(pub [u8; 48]);

#[cfg(test)]
mod tests {
    use super::*;
    fn item() -> Definition {
        Definition {
            id: "moda.apple".into(),
            name: "Apple".into(),
            native: 0,
            model: None,
            icon: Some("moda.fruit".into()),
            label: None,
            kind: Kind::Item {
                group: "shared.food".into(),
            },
        }
    }
    fn bag() -> Definition {
        Definition {
            id: "modb.lunchbox".into(),
            name: "Lunch Box".into(),
            kind: Kind::Container {
                capacity: 5,
                accepts: vec!["shared.food".into()],
            },
            ..item()
        }
    }
    fn lookup(id: &str) -> Option<Definition> {
        [item(), bag()].into_iter().find(|d| d.id == id)
    }
    #[test]
    fn cross_mod_capacity_missing_providers_and_invalid_contents() {
        let mut site =
            Site::new(Vec3::ZERO, Some(bag().id), [(item().id, 2), (item().id, 3)]).unwrap();
        assert_eq!(site.resolve(lookup), Ok(5));
        assert_eq!(site.resolve(|_| None), Err(Error::Missing(bag().id)));
        assert_eq!(
            site.resolve(|id| lookup(id).map(|mut d| {
                if d.id == item().id {
                    d.kind = Kind::Item {
                        group: "other.group".into(),
                    }
                }
                d
            })),
            Err(Error::Incompatible)
        );
        site.contents.insert(item().id, 6);
        assert_eq!(site.resolve(lookup), Err(Error::Capacity));
        site.contents.insert(bag().id, 1);
        site.contents.remove(&item().id);
        assert_eq!(site.resolve(lookup), Err(Error::WrongKind));
        assert!(Site::new(Vec3::ZERO, None, [(item().id, u32::MAX), (item().id, 1)]).is_err());
        assert!(Site::new(Vec3::ZERO, None, []).is_err());
    }
    #[test]
    fn respawn_and_slot_roundtrip_preserve_identifiers_only() {
        let mut s = Site::new(Vec3::ZERO, None, [(item().id, 4)]).unwrap();
        assert_eq!(s.resolve(lookup), Ok(4));
        assert!(s.collected(120));
        assert!(!s.collected(300));
        s.respawn = Some(30);
        let payload = serde_json::to_vec(&s).unwrap();
        let saved: Site = serde_json::from_slice(&payload).unwrap();
        assert!(!saved.available(100) && !saved.available(149) && saved.available(150));
        assert_eq!(saved.resolve(lookup), Ok(4));
        assert_eq!(saved, s);
    }
    #[test]
    fn rejects_malformed_or_ambiguous_registry_records() {
        let mut r = Record::encode(&bag()).unwrap();
        assert_eq!(r.decode(), Some(bag()));
        r.0[WIRE - 1] = 1;
        assert!(r.decode().is_none());
        for bad in ["foo", "a.b.c", "../case", "a.\0", "a.9", "A.key"] {
            assert!(!key(bad))
        }
        assert!(
            !Definition {
                label: Some("STOCK".into()),
                ..bag()
            }
            .valid()
        );
        assert!(
            !Definition {
                model: Some("file.ext/..".into()),
                ..bag()
            }
            .valid()
        );
    }
}
