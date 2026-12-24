//! Immutable, mod-owned assets. Resolve CPU data locally before submitting
//! to a renderer. Never pass candidate keys to a replacement provider or
//! game native.
use crate::{
    hash::joaat_ci,
    loot_spawn::content::{Definition, key},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
    sync::Arc,
};
pub mod archetypes;
pub mod scene;

const MAX_ENTRIES: usize = 1024;
const MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug)]
pub struct Texture {
    pub width: u16,
    pub height: u16,
    /// Top row first, tightly packed, straight alpha.
    pub rgba: Vec<u8>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
}

#[derive(Debug)]
pub struct Prop {
    pub texture: String,
    pub vertices: Vec<Vertex>,
    /// Triangle list. All indices refer to this prop's vertices.
    pub indices: Vec<u16>,
}

#[derive(Debug)]
pub enum Asset {
    Texture(Texture),
    Prop(Prop),
    Label(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Invalid(String),
    Collision(String),
    Missing(String),
    WrongKind(String),
    Budget,
}

impl Asset {
    fn hash(&self, id: &str) -> Option<u32> {
        match self {
            Self::Label(_) => Some(joaat_ci(&label_name(id)?)),
            _ => Some(joaat_ci(&id.replace('.', "_"))),
        }
    }
    fn size(&self) -> Option<usize> {
        match self {
            Self::Texture(t) => {
                let w = usize::from(t.width);
                let h = usize::from(t.height);
                ((1..=4096).contains(&w) && (1..=4096).contains(&h) && t.rgba.len() == w * h * 4)
                    .then_some(t.rgba.len())
            }
            Self::Prop(p) => {
                let valid = key(&p.texture)
                    && (3..=65536).contains(&p.vertices.len())
                    && (3..=393216).contains(&p.indices.len())
                    && p.indices.len().is_multiple_of(3)
                    && p.vertices
                        .iter()
                        .all(|v| v.position.iter().chain(&v.uv).all(|f| f.is_finite()))
                    && p.indices.iter().all(|&i| usize::from(i) < p.vertices.len())
                    && p.indices.as_chunks::<3>().0.iter().all(|t| {
                        // Distinct indices can still form a zero-area face.
                        // Use f64 so valid finite f32 inputs cannot overflow.
                        let [a, b, c] =
                            t.map(|i| p.vertices[usize::from(i)].position.map(f64::from));
                        let [x, y, z] = [0, 1, 2].map(|i| b[i] - a[i]);
                        let [u, v, w] = [0, 1, 2].map(|i| c[i] - a[i]);
                        [y * w - z * v, z * u - x * w, x * v - y * u] != [0.; 3]
                    });
                valid.then(|| p.vertices.len() * size_of::<Vertex>() + p.indices.len() * 2)
            }
            Self::Label(s) => ((1..=1024).contains(&s.len()) && !s.chars().any(char::is_control))
                .then_some(s.len()),
        }
    }
}

/// Generate the name used by both the content registry and the label ABI.
pub fn label_name(id: &str) -> Option<String> {
    (key(id) && id.len() <= 44)
        .then(|| format!("MOD_{}", id.replace('.', "_").to_ascii_uppercase()))
}

#[derive(Debug)]
pub struct Material<'a> {
    pub prop: &'a Prop,
    pub texture: &'a Texture,
}

#[derive(Debug)]
pub struct Bound<'a> {
    pub model: Option<Material<'a>>,
    pub icon: Option<&'a Texture>,
    pub label: Option<&'a str>,
}

/// Keep this within one plugin or tool. It does not cross a DLL boundary.
/// Reserve known stock and earlier provider hashes before loading new packs.
pub struct Catalog {
    occupied: BTreeSet<u32>,
    entries: BTreeMap<String, Asset>,
    labels: BTreeMap<String, String>,
    mounted: BTreeMap<String, Arc<()>>,
    bytes: usize,
}

/// Local ownership of one temporary namespace. Keep the handle to unmount
/// that exact registration. A name alone cannot unload another provider.
#[derive(Debug)]
pub struct Provider {
    namespace: String,
    token: Arc<()>,
    bytes: usize,
}

impl Catalog {
    pub fn new(reserved: impl IntoIterator<Item = u32>) -> Self {
        Self {
            occupied: reserved.into_iter().collect(),
            entries: BTreeMap::new(),
            labels: BTreeMap::new(),
            mounted: BTreeMap::new(),
            bytes: 0,
        }
    }

    /// Register a removable batch in an unused namespace. The same validation
    /// and dependency rules apply as in [Self::add]. Dropping the handle alone
    /// does not remove the batch.
    pub fn mount(
        &mut self,
        owner: &str,
        batch: impl IntoIterator<Item = (String, Asset)>,
    ) -> Result<Provider, Error> {
        if self
            .entries
            .keys()
            .any(|id| id.split_once('.').is_some_and(|(ns, _)| ns == owner))
        {
            return Err(Error::Collision(owner.into()));
        }
        let mut items = batch.into_iter().peekable();
        if items.peek().is_none() {
            return Err(Error::Invalid(owner.into()));
        }
        let before = self.bytes;
        self.add(owner, items)?;
        let token = Arc::new(());
        self.mounted.insert(owner.into(), token.clone());
        Ok(Provider {
            namespace: owner.into(),
            token,
            bytes: self.bytes - before,
        })
    }

    /// Stop submitting dependent draws first. Borrowed materials cannot
    /// outlive this operation. Dependent props stay dormant until their
    /// dependencies resolve again. Stock reservations are never released.
    pub fn unmount(&mut self, provider: &Provider) -> bool {
        let owner = &provider.namespace;
        if !self
            .mounted
            .get(owner)
            .is_some_and(|id| Arc::ptr_eq(id, &provider.token))
        {
            return false;
        }
        self.mounted.remove(owner);
        self.bytes -= provider.bytes;
        self.entries.retain(|id, asset| {
            if id.split_once('.').is_none_or(|(ns, _)| ns != owner) {
                return true;
            }
            self.occupied
                .remove(&asset.hash(id).expect("validated key"));
            if matches!(asset, Asset::Label(_)) {
                self.labels
                    .remove(&label_name(id).expect("validated label"));
            }
            false
        });
        true
    }

    /// Reject a whole batch on conflict. A reference to another provider is
    /// checked by [Self::bind] after registration, independent of load order.
    pub fn add(
        &mut self,
        owner: &str,
        batch: impl IntoIterator<Item = (String, Asset)>,
    ) -> Result<(), Error> {
        if self.mounted.contains_key(owner) {
            return Err(Error::Collision(owner.into()));
        }
        let mut staged = BTreeMap::new();
        let mut hashes = BTreeSet::new();
        let mut labels = BTreeMap::new();
        let mut bytes = self.bytes;
        for (id, asset) in batch {
            if self.entries.len() + staged.len() >= MAX_ENTRIES {
                return Err(Error::Budget);
            }
            if !key(&id) || id.split_once('.').map(|v| v.0) != Some(owner) {
                return Err(Error::Invalid(id));
            }
            let size = asset.size().ok_or_else(|| Error::Invalid(id.clone()))?;
            bytes = bytes
                .checked_add(size)
                .filter(|&n| n <= MAX_BYTES)
                .ok_or(Error::Budget)?;
            let hash = asset.hash(&id).ok_or_else(|| Error::Invalid(id.clone()))?;
            if let Asset::Label(_) = &asset {
                labels.insert(label_name(&id).expect("validated label"), id.clone());
            }
            if hash == 0
                || self.occupied.contains(&hash)
                || !hashes.insert(hash)
                || self.entries.contains_key(&id)
                || staged.contains_key(&id)
            {
                return Err(Error::Collision(id));
            }
            staged.insert(id, asset);
        }
        self.entries.append(&mut staged);
        self.occupied.append(&mut hashes);
        self.labels.append(&mut labels);
        self.bytes = bytes;
        Ok(())
    }

    pub fn texture(&self, id: &str) -> Result<&Texture, Error> {
        match self.entries.get(id) {
            Some(Asset::Texture(t)) => Ok(t),
            None => Err(Error::Missing(id.into())),
            _ => Err(Error::WrongKind(id.into())),
        }
    }

    pub fn model(&self, id: &str) -> Result<Material<'_>, Error> {
        match self.entries.get(id) {
            Some(Asset::Prop(prop)) => Ok(Material {
                prop,
                texture: self.texture(&prop.texture)?,
            }),
            None => Err(Error::Missing(id.into())),
            _ => Err(Error::WrongKind(id.into())),
        }
    }

    pub fn label(&self, name: &str) -> Result<&str, Error> {
        match self.labels.get(name).and_then(|id| self.entries.get(id)) {
            Some(Asset::Label(text)) => Ok(text),
            _ => Err(Error::Missing(name.into())),
        }
    }

    /// Resolve every declared reference by full key. An unresolved placement
    /// stays dormant until its providers are available again.
    pub fn bind(&self, d: &Definition) -> Result<Bound<'_>, Error> {
        if !d.valid() {
            return Err(Error::Invalid(d.id.clone()));
        }
        Ok(Bound {
            model: d.model.as_deref().map(|id| self.model(id)).transpose()?,
            icon: d.icon.as_deref().map(|id| self.texture(id)).transpose()?,
            label: d
                .label
                .as_deref()
                .map(|name| self.label(name))
                .transpose()?,
        })
    }

    /// Call synchronously from the provider's vicki_labels_v1 export. Never
    /// retain the emitter. The host decides whether to accept the full batch.
    ///
    /// # Safety
    /// Supply the unmodified context and callbacks from VIcki. The read
    /// callback must remain callable throughout the plugin's lifetime.
    pub unsafe fn offer_labels(&self, ctx: *mut c_void, emit: Emit, read: Read) -> Option<Reader> {
        for name in self.labels.keys() {
            let text = self.label(name).ok()?;
            // SAFETY: host copies both validated spans during this call.
            if !unsafe { emit(ctx, name.as_ptr(), name.len(), text.as_ptr(), text.len()) } {
                return None;
            }
        }
        Some(Reader(read))
    }
}

pub type Emit = unsafe extern "system" fn(*mut c_void, *const u8, usize, *const u8, usize) -> bool;
pub type Read = unsafe extern "system" fn(u32, *mut u8, usize) -> usize;

pub struct Reader(Read);
impl Reader {
    /// Verify the exact catalog text after startup. This cannot prove which
    /// provider won an identical offer, or whether the title displayed it.
    pub fn matches(&self, catalog: &Catalog, name: &str) -> bool {
        let Ok(expected) = catalog.label(name) else {
            return false;
        };
        let mut buf = [0; 1024];
        // SAFETY: the host reader is resident and receives a bounded span.
        let written = unsafe { (self.0)(joaat_ci(name), buf.as_mut_ptr(), buf.len()) };
        buf.get(..written) == Some(expected.as_bytes())
    }
}

#[cfg(test)]
mod tests;
