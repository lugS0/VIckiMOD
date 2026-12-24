//! Filesystem I/O and JSON stay on the worker. Only allow named actions.
use crate::Sample;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, SyncSender},
    },
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Ping,
    Mark,
    Clear,
    Notify,
    Sample,
    Survey,
    Bagpreview,
    Weedpreview,
    Billspreview,
    Previewclear,
    Placecase,
    Placeapproach,
    Placeloose,
    Approachsite,
    #[serde(rename = "teleport_to_site")]
    ToSite,
    #[serde(rename = "teleport_to_coordinates")]
    ToCoordinates,
    #[serde(rename = "teleport_to_waypoint")]
    ToWaypoint,
    #[serde(rename = "set_waypoint")]
    SetWaypoint,
    #[serde(rename = "return_to_previous_position")]
    Return,
    Inspectsite,
    Lookleft,
    Lookright,
    Lookup,
    Lookdown,
    Collectsite,
    Spawnprop,
    Spawnbag,
    Spawnobject,
    Spawnpair,
    Loadplacements,
    Clearplacements,
    Inspectplacement,
    Openplacement,
    Streampair,
    Stopstream,
    Inspectleft,
    Inspectright,
    Moveleft,
    Consumeleft,
    Respawnleft,
    Keeppair,
    Restorepair,
    Removepair,
    Forgetpair,
    Spawncustom,
    Spawncase,
    Spawnsupply,
    Moveobject,
    Thawobject,
    Freezeobject,
    Inspectobject,
    Removeobject,
    Openobject,
    Keepobject,
    Restoreobject,
    Forgetobject,
    Spawncrates,
    Permitentry,
    Site1,
    Site2,
    Site3,
    Site4,
    Keepjewels,
    Spawnvehicle,
    Removevehicle,
    Entervehicle,
    Exitvehicle,
    Watchdrop,
    Focus,
    Spawncrate,
    Inspectcrate,
    Clearcrate,
    Reviewcash,
    Reviewbank,
    Permitcash,
    Permitbank,
    Permitcancel,
    Keeppropa,
    Keeppropb,
    Keepbag,
    Keepprop,
    Showprop,
    Forgetprop,
    Takebag,
    Inspectprop,
    Collectprop,
    Clearprop,
    Clearsite,
    Addunit,
    Removeunit,
    Credit1,
    Credit5,
    Credit25,
    Debit1,
    Debit5,
    Debit25,
}
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Request {
    session: String,
    pub seq: u64,
    utc_ms: u64,
    pub id: String,
    pub action: Action,
    #[serde(default, deserialize_with = "present")]
    pub placement: Option<u8>,
    #[serde(default, deserialize_with = "present")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub actor: Option<u8>,
    #[serde(default, deserialize_with = "present")]
    pub site: Option<crate::travel::Destination>,
    #[serde(default, deserialize_with = "present")]
    pub x: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    pub y: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    pub z: Option<f64>,
}

// Absent is permitted for some actions. Explicit null is never a parameter.
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

pub fn utc() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn hex(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn profile() -> Option<(PathBuf, String)> {
    let session = std::env::var("VICKIMOD_PLAYGROUND_SESSION").ok()?;
    if !hex(&session)
        || !vickimod_sdk::save_events::synchronized()
        || vickimod_sdk::save_events::profile() != Some("7d")
    {
        return None;
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let root = exe.parent()?.parent()?.join("validation-7d");
    for (key, sub) in [
        ("LARP_MODS_DIR", "mods"),
        ("LARP_DATA_DIR", "data"),
        ("VICKI_VALIDATION_MODS_DIR", "mods"),
        ("VICKI_VALIDATION_DATA_DIR", "data"),
    ] {
        if PathBuf::from(std::env::var_os(key)?).canonicalize().ok()? != root.join(sub) {
            return None;
        }
    }
    // Core may load after ASI discovery. Check its loaded location again at READY.
    let mods = root.join("mods");
    if vickimod_sdk::loaded_mods_root("vickimod_playground.asi")?
        .canonicalize()
        .ok()?
        != mods
        || mods.join("vickimod_core.dll").canonicalize().ok()? != mods.join("vickimod_core.dll")
    {
        return None;
    }
    let dir = root.join("playground");
    (dir.canonicalize().ok()? == dir).then_some((dir, session))
}

impl Request {
    fn fresh(&self, session: &str, seq: u64, now: u64) -> bool {
        self.placement.is_none_or(|n| (1..=4).contains(&n))
            && self.valid_arguments()
            && self.session == session
            && hex(&self.id)
            && self.seq > 0
            && self.seq <= seq
            && seq - self.seq <= 15
            && self.utc_ms <= now
            && now - self.utc_ms < 1800
    }
}

pub struct Worker {
    tx: SyncSender<Sample>,
    request: Arc<Mutex<Option<Request>>>,
    session: String,
}
impl Worker {
    pub fn start(dir: PathBuf, session: String) -> Option<Self> {
        let (tx, rx) = mpsc::sync_channel::<Sample>(4);
        let request = Arc::new(Mutex::new(None));
        let control = request.clone();
        let token = session.clone();
        std::thread::Builder::new()
            .name("vickimod-playground".into())
            .spawn(move || {
                let mut sink = Sink {
                    history: Journal::open(&dir),
                    dir,
                    token,
                    seen: VecDeque::new(),
                    events: VecDeque::new(),
                    last: None,
                };
                let mut labels = crate::payment::Trace::new();
                let mut scanned = 0;
                let mut registry = json!({"status":"idle"});
                while let Ok(mut sample) = rx.recv() {
                    if utc().abs_diff(sample.utc_ms) > 2000 {
                        continue;
                    }
                    labels.annotate(&mut sample.diagnostics);
                    if let Some(id) = sample.diagnostics["survey"]
                        .as_u64()
                        .filter(|&id| id > scanned)
                    {
                        scanned = id;
                        registry = if sample.ready {
                            sink.survey(sample.seq)
                        } else {
                            json!({"status":"unavailable"})
                        };
                    }
                    sample.diagnostics["registry"] = registry.clone();
                    if let Some(cmd) = sink.update(&sample) {
                        *control.lock() = Some(cmd);
                    }
                }
            })
            .ok()?;
        Some(Self {
            tx,
            request,
            session,
        })
    }
    pub fn request(&self, seq: u64) -> Option<Request> {
        self.request
            .try_lock()?
            .take()
            .filter(|r| r.fresh(&self.session, seq, utc()))
    }
    pub fn send(&self, sample: Sample) {
        let _ = self.tx.try_send(sample);
    }
}
const MAX_HISTORY: u64 = 32 * 1024 * 1024;
struct Journal {
    file: Option<fs::File>,
    bytes: u64,
    seq: u64,
    truncated: bool,
}
impl Journal {
    fn open(dir: &Path) -> Self {
        // Exclusive creation also refuses an old file or a linked target.
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(dir.join("history.jsonl"))
            .ok();
        Self {
            truncated: file.is_none(),
            file,
            bytes: 0,
            seq: 0,
        }
    }
    fn observe(&mut self, seq: u64) {
        if seq != self.seq + 1 {
            self.truncated = true;
        }
        self.seq = seq;
    }
    fn append(&mut self, v: &Value) {
        let Some(f) = self.file.as_mut() else { return };
        let Ok(mut line) = serde_json::to_vec(v) else {
            self.truncated = true;
            return;
        };
        line.push(b'\n');
        if self.bytes + line.len() as u64 > MAX_HISTORY || f.write_all(&line).is_err() {
            self.truncated = true;
            self.file = None;
        } else {
            self.bytes += line.len() as u64
        }
    }
}
struct Sink {
    history: Journal,
    dir: PathBuf,
    token: String,
    seen: VecDeque<String>,
    events: VecDeque<Value>,
    last: Option<Value>,
}
fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("next");
    let mut f = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
    let result = f.write_all(data);
    drop(f);
    let result = result.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
impl Sink {
    fn survey(&self, seq: u64) -> Value {
        let mut primary = Vec::new();
        let mut fallback = Vec::new();
        let mut leads = Vec::new();
        for (key, flags) in vickimod_sdk::loot_spawn::world::survey() {
            let status = flags & 255;
            for (i, (_, name)) in vickimod_sdk::loot_spawn::trial::ITEMS.iter().enumerate() {
                if flags & (1 << (8 + i)) != 0 {
                    leads.push(json!({"key":key,"candidate":name}));
                }
            }
            if status == 4 {
                fallback.push(key)
            } else {
                let name = match status {
                    1 => "inactive",
                    2 => "loaded",
                    3 => "mismatch",
                    _ => "unreadable",
                };
                primary.push(json!({"key":key,"status":name}));
            }
        }
        let report = json!({"session":self.token,"seq":seq,"primary":primary,"fallback":fallback,"candidates":leads});
        let written = serde_json::to_vec(&report)
            .is_ok_and(|b| write(&self.dir.join("registry.json"), &b).is_ok());
        let status = if !written {
            "write failed"
        } else if primary.is_empty() && fallback.is_empty() {
            "unavailable"
        } else {
            "captured"
        };
        json!({"status":status,"seq":seq,"candidates":leads.len(),"primary":primary.len(),"fallback":fallback.len(),"loaded":primary.iter().filter(|v|v["status"]=="loaded").count()})
    }
    fn update(&mut self, s: &Sample) -> Option<Request> {
        if self.dir.canonicalize().ok()? != self.dir {
            return None;
        }
        let mut value = serde_json::to_value(s).ok()?;
        value["session"] = json!(self.token);
        self.history.observe(s.seq);
        value["history_truncated"] = json!(self.history.truncated);
        let key = json!([
            s.ready,
            s.status,
            s.ack,
            s.station,
            s.debit,
            s.bag,
            s.balances,
            s.payment,
            s.pickup,
            s.world_loot,
            s.inventory_tree,
            s.save,
            s.posting,
            s.settlement,
            s.loot,
            s.loot_observation,
            s.experiment,
            s.label,
            s.diagnostics["interactions"],
            s.diagnostics["merchants"],
            s.diagnostics["registry"],
            s.diagnostics["vehicle_demo"]["state"],
            s.diagnostics["focus"],
            s.diagnostics["travel"],
            s.diagnostics["visual"]
        ]);
        if self.last.as_ref() != Some(&key) || !s.changes.is_empty() {
            self.last = Some(key);
            if self.events.len() >= 64 {
                self.events.pop_front();
            }
            self.history.append(&value);
            value["history_truncated"] = json!(self.history.truncated);
            self.events.push_back(value.clone());
            let mut data = vec![];
            for event in &self.events {
                serde_json::to_writer(&mut data, event).ok()?;
                data.push(b'\n');
            }
            let _ = write(&self.dir.join("events.jsonl"), &data);
        }
        write(
            &self.dir.join("state.json"),
            &serde_json::to_vec(&value).ok()?,
        )
        .ok()?;
        let p = self.dir.join("command.json");
        if p.canonicalize().ok()? != p || !p.is_file() {
            return None;
        }
        let mut buf = vec![];
        fs::File::open(&p)
            .ok()?
            .take(1025)
            .read_to_end(&mut buf)
            .ok()?;
        fs::remove_file(p).ok()?;
        if !s.ready || buf.len() > 1024 {
            return None;
        }
        let r: Request = serde_json::from_slice(&buf).ok()?;
        if !r.fresh(&self.token, s.seq, utc()) || self.seen.contains(&r.id) {
            return None;
        }
        if self.seen.len() == 64 {
            self.seen.pop_front();
        }
        self.seen.push_back(r.id.clone());
        Some(r)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_are_typed_session_bound_and_expire() {
        let mut data =
            json!({"session":"s","seq":1,"utc_ms":1000,"id":"f".repeat(32),"action":"mark"});
        let c: Request = serde_json::from_value(data.clone()).unwrap();
        assert!(c.fresh("s", 2, 1200));
        assert!(!c.fresh("other", 2, 1200));
        assert!(!c.fresh("s", 0, 1200));
        assert!(!c.fresh("s", 2, 3000));
        data["action"] = json!("execute");
        assert!(serde_json::from_value::<Request>(data.clone()).is_err());
        data["action"] = json!("ping");
        data["args"] = json!([]);
        assert!(serde_json::from_value::<Request>(data).is_err());
    }
}

#[cfg(test)]
mod filesystem_tests {
    use super::*;
    #[test]
    fn snapshots_commands_replay_and_event_window() {
        let dir = std::env::temp_dir().join(format!(
            "vickimod-playground-{}-{}",
            std::process::id(),
            utc()
        ));
        fs::create_dir(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let mut sink = Sink {
            history: Journal::open(&dir),
            dir: dir.clone(),
            token: "a".repeat(32),
            seen: VecDeque::new(),
            events: VecDeque::new(),
            last: None,
        };
        let mut sample = Sample {
            diagnostics: json!({}),
            seq: 1,
            utc_ms: utc(),
            ready: false,
            host: None,
            frame: None,
            changes: vec!["waiting"],
            status: "test",
            ack: None,
            station: None,
            label: false,
            balances: None,
            bag: vec![],
            debit: None,
            route_points: None,
            posting: None,
            payment: None,
            pickup: None,
            world_loot: None,
            inventory_tree: None,
            save: Value::Null,
            settlement: None,
            loot: None,
            loot_observation: None,
            experiment: None,
        };
        let cmd = dir.join("command.json");
        let request = || {
            json!({"session":"a".repeat(32),"seq":1,"utc_ms":utc(),
                            "id":"b".repeat(32),"action":"sample"})
            .to_string()
        };
        fs::write(&cmd, request()).unwrap();
        assert!(sink.update(&sample).is_none());
        assert!(!cmd.exists());
        sample.ready = true;
        sample.seq = 2;
        fs::write(&cmd, request()).unwrap();
        assert!(matches!(
            sink.update(&sample).unwrap().action,
            Action::Sample
        ));
        sample.seq = 3;
        fs::write(&cmd, request()).unwrap();
        assert!(sink.update(&sample).is_none());
        sample.seq = 4;
        fs::write(&cmd, [b'x'; 1025]).unwrap();
        assert!(sink.update(&sample).is_none());
        assert!(!cmd.exists());
        for seq in 5..=75 {
            sample.seq = seq;
            assert!(sink.update(&sample).is_none());
        }
        let events = fs::read_to_string(dir.join("events.jsonl")).unwrap();
        let history: Vec<Value> = events
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(history.len(), 64);
        assert_eq!(history[0]["seq"], 12);
        let state: Value =
            serde_json::from_slice(&fs::read(dir.join("state.json")).unwrap()).unwrap();
        assert_eq!(state, history[63]);
        fs::remove_file(dir.join("state.json")).unwrap();
        fs::remove_file(dir.join("events.jsonl")).unwrap();
        let journal = dir.join("history.jsonl");
        assert!(fs::read_to_string(&journal).unwrap().lines().count() > 64);
        assert!(Journal::open(&dir).truncated);
        let size = journal.metadata().unwrap().len();
        assert!(!sink.history.truncated);
        sink.history.bytes = MAX_HISTORY;
        sink.history.append(&state);
        assert!(sink.history.truncated);
        assert_eq!(journal.metadata().unwrap().len(), size);
        drop(sink);
        fs::remove_file(journal).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
