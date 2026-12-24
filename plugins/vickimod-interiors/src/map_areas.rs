//! Reconcile optional map highlights independently of interior gameplay.
//! Invalid JSON preserves the last accepted set while a file is being edited.
use crate::engine::InteriorsEngine;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::SystemTime;
use std::{fs, path::Path};
use vickimod_sdk::abi::PLUGIN_CHANNEL_INTERIORS;
use vickimod_sdk::native_map::{AreaPadding, AreaStatus, AreaStyle, MapArea};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Highlight {
    placement_id: u32,
    archetype_hash: u32,
    style: AreaStyle,
    #[serde(default)]
    padding: AreaPadding,
}

#[derive(Default)]
pub(crate) struct Watcher {
    last: Option<(Vec<u8>, Option<SystemTime>)>,
    active: BTreeMap<u32, MapArea>,
}

impl Watcher {
    pub(crate) fn read(&mut self, path: &Path, stamp: Option<SystemTime>) -> Option<Vec<u8>> {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => b"[]".to_vec(),
            Err(_) => return None,
        };
        if self
            .last
            .as_ref()
            .is_some_and(|(old, catalog)| *old == data && *catalog == stamp)
        {
            return None;
        }
        self.last = Some((data.clone(), stamp));
        Some(data)
    }

    pub(crate) fn refresh(&mut self, data: &[u8], engine: &InteriorsEngine, log: impl FnMut(&str)) {
        self.reconcile(data, engine, log, |old, next| match (old, next) {
            (None, Some(area)) => area.show(),
            (Some(area), None) => area.hide(),
            (Some(area), Some(new)) => area.replace(&new),
            (None, None) => AreaStatus::Invalid,
        });
    }

    pub(crate) fn reconcile(
        &mut self,
        data: &[u8],
        engine: &InteriorsEngine,
        mut log: impl FnMut(&str),
        mut apply: impl FnMut(Option<MapArea>, Option<MapArea>) -> AreaStatus,
    ) {
        let highlights = match serde_json::from_slice::<Vec<Highlight>>(data) {
            Ok(items) => items,
            Err(e) => return log(&format!("map_areas.json: {e}")),
        };
        let mut desired = BTreeMap::new();
        for entry in highlights {
            let pid = entry.placement_id;
            let Some(profile) = engine
                .profile(pid)
                .filter(|p| p.archetype_hash == entry.archetype_hash)
            else {
                log(&format!("placement {pid} missing or archetype changed"));
                continue;
            };
            let Some(area) = MapArea::for_interior_padded(
                PLUGIN_CHANNEL_INTERIORS,
                profile,
                entry.style,
                entry.padding,
            ) else {
                log(&format!("placement {pid} has no supported room footprint"));
                continue;
            };
            if desired.insert(pid, area).is_some() {
                return log(&format!("map_areas.json: duplicate placement {pid}"));
            }
        }
        let mut ids: Vec<_> = self.active.keys().copied().collect();
        ids.extend(
            desired
                .keys()
                .filter(|id| !self.active.contains_key(id))
                .copied(),
        );
        for pid in ids {
            let old = self.active.get(&pid).copied();
            let next = desired.get(&pid).copied();
            if old == next {
                continue;
            }
            let status = apply(old, next);
            if let Some(area) = next.or(old) {
                log(&format!(
                    "placement {pid} area={:08X} {status:?}",
                    area.id()
                ));
            }
            if matches!(
                status,
                AreaStatus::Queued | AreaStatus::Created | AreaStatus::Hidden
            ) {
                if let Some(area) = next {
                    self.active.insert(pid, area);
                } else {
                    self.active.remove(&pid);
                }
            }
        }
    }
}
