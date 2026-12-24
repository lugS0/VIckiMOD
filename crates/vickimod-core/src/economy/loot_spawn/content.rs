//! Immutable process-local content catalog. No title registration side effects.
use parking_lot::Mutex;
use vickimod_sdk::loot_spawn::content::*;
#[derive(Default)]
struct Catalog(Vec<(String, Record)>);
impl Catalog {
    fn add(&mut self, r: Record) -> bool {
        let Some(d) = r.decode() else { return false };
        if let Some((_, old)) = self.0.iter().find(|(id, _)| *id == d.id) {
            return old.decode() == Some(d);
        }
        if self.0.len() >= LIMIT {
            return false;
        }
        self.0.push((d.id, r));
        true
    }
}
static DB: std::sync::LazyLock<Mutex<Catalog>> = std::sync::LazyLock::new(|| {
    let mut db = Catalog::default();
    for &(native, name) in &vickimod_sdk::loot_spawn::trial::ITEMS {
        let d = Definition {
            id: format!("vickimod.loot_{native:08x}"),
            name: name.into(),
            native,
            model: None,
            icon: None,
            label: None,
            kind: Kind::Item {
                group: "vickimod.loot".into(),
            },
        };
        if let Some(r) = Record::encode(&d) {
            db.add(r);
        }
    }
    Mutex::new(db)
});
const EMPTY: Record = Record([0; WIRE]);
extern "system" fn register(r: Record) -> bool {
    DB.lock().add(r)
}
extern "system" fn at(n: u32) -> Record {
    DB.lock().0.get(n as usize).map_or(EMPTY, |(_, r)| *r)
}
extern "system" fn find(k: Key) -> Record {
    let n = k.0.iter().position(|&b| b == 0).unwrap_or(k.0.len());
    if k.0[n..].iter().any(|&v| v != 0) {
        return EMPTY;
    }
    DB.lock()
        .0
        .iter()
        .find(|(id, _)| id.as_bytes() == &k.0[..n])
        .map_or(EMPTY, |(_, r)| *r)
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_content_v1() -> *const ApiV1 {
    static API: ApiV1 = ApiV1 {
        size: size_of::<ApiV1>() as u32,
        version: 1,
        register,
        at,
        find,
    };
    &API
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conflicts_and_capacity_do_not_replace_owners() {
        let mut db = Catalog::default();
        let mut d = Definition {
            id: "a.b".into(),
            name: "Original".into(),
            native: 0,
            model: None,
            icon: None,
            label: None,
            kind: Kind::Item {
                group: "a.group".into(),
            },
        };
        let r = Record::encode(&d).unwrap();
        assert!(db.add(r) && db.add(r));
        d.name = "Conflict".into();
        assert!(!db.add(Record::encode(&d).unwrap()));
        assert!(!db.add(EMPTY));
        for i in 1..=LIMIT {
            d.id = format!("a.b{i}");
            assert_eq!(db.add(Record::encode(&d).unwrap()), i < LIMIT);
        }
        assert!(db.add(r));
        assert_eq!(db.0[0].1.decode().unwrap().name, "Original");
    }
}
