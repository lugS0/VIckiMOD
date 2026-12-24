//! VIckiMOD receipt metadata only. Never dispatch to the game or other mods
//! while holding the registry lock. Registrations last until process exit.
use super::*;

#[derive(Default)]
struct Registry(Vec<(u32, TransactionType)>);
static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Default::default);

impl Registry {
    fn register(&mut self, t: TransactionType) -> u32 {
        if !t.valid() {
            return 0;
        }
        let Some(id) = t.id() else { return 0 };
        // Stable across load order. Reserve the upper half for custom types.
        // Treat any collision as a conflict, never an alias.
        let label = id.bytes().fold(2166136261u32, |hash, b| {
            (hash ^ u32::from(b)).wrapping_mul(16777619)
        }) | 0x8000_0000;
        if let Some(old) = self.lookup(label) {
            return if old == t { label } else { 0 };
        }
        if self.0.len() >= 32 {
            return 0;
        }
        self.0.push((label, t));
        label
    }
    fn lookup(&self, label: u32) -> Option<TransactionType> {
        self.0.iter().find(|(l, _)| *l == label).map(|(_, t)| *t)
    }
}

pub(super) fn accepts(q: &Request) -> bool {
    q.valid_fields()
        && (q.label_name().is_some()
            || REGISTRY
                .lock()
                .lookup(q.label)
                .is_some_and(|t| t.icon == q.icon))
}

extern "system" fn register(t: TransactionType) -> u32 {
    REGISTRY.lock().register(t)
}
extern "system" fn lookup(label: u32) -> TransactionType {
    REGISTRY.lock().lookup(label).unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_buckme_types_v1() -> *const TransactionTypesV1 {
    static API: TransactionTypesV1 = TransactionTypesV1 {
        size: size_of::<TransactionTypesV1>() as u32,
        version: 1,
        register,
        lookup,
    };
    &API
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_immutable_registry() {
        let mut registry = Registry::default();
        let id = "vickimod_playground.delivery";
        let t = TransactionType::new(id, "VIckiMOD Delivery", 2).unwrap();
        let label = registry.register(t);
        assert_ne!(label, 0);
        assert_eq!(registry.register(TransactionType::default()), 0);
        assert_eq!(
            registry.register(TransactionType::new(id, "Other", 2).unwrap()),
            0
        );
        assert_eq!(
            registry.register(TransactionType::new(id, "VIckiMOD Delivery", 1).unwrap()),
            0
        );
        for i in 1..32 {
            assert_ne!(
                registry
                    .register(TransactionType::new(&format!("test.order{i}"), "Test", 0).unwrap()),
                0
            );
        }
        assert_eq!(
            registry.register(TransactionType::new("more.test", "Test", 0).unwrap()),
            0
        );
        assert_eq!(registry.register(t), label);
        assert_eq!(registry.lookup(label), Some(t));
        assert_eq!(registry.lookup(VICKIMOD_CORE), None);
    }
}
