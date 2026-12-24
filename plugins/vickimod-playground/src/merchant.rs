//! Local merchant identity and stock label evidence. Only the worker reads the log.
//! A stock text lookup cannot identify a statement row or its icon.
use super::*;
use std::{io::Read, path::PathBuf};

pub(super) fn definition(debit: bool) -> Option<TransactionType> {
    if debit {
        TransactionType::new("vickimod_playground.garage", "VIckiMOD Garage", ICON_GARAGE)
    } else {
        TransactionType::new(
            "vickimod_playground.delivery",
            "VIckiMOD Delivery",
            ICON_PAYMENT,
        )
    }
}

#[derive(Default)]
pub(super) struct Book {
    bindings: [Option<u32>; 2],
    matched: [Option<Receipt>; 2],
}

impl Book {
    pub(super) fn bind(&mut self, debit: bool, entry: TransactionType) -> Option<u32> {
        let registry = transaction_types()?;
        let label = (registry.register)(entry);
        if label < 0x8000_0000 || (registry.lookup)(label) != entry {
            return None;
        }
        self.bindings[usize::from(debit)] = Some(label);
        Some(label)
    }

    pub(super) fn observe(&mut self, r: Receipt) {
        let debit = r.request.delta < 0;
        let index = usize::from(debit);
        if self.bindings[index] == Some(r.request.label)
            && definition(debit).is_some_and(|d| d.icon == r.request.icon)
            && r.token != 0
            && r.submitted == 1
            && r.report != 0
            && r.trial.transaction != 0
            && r.trial.status == MATCHED
            && r.request.actor == r.trial.actor
            && r.request.delta == r.trial.delta
            && r.trial.before.checked_add(r.trial.delta) == Some(r.trial.expected)
        {
            self.matched[index] = Some(r);
        }
    }

    pub(super) fn receipt_line(&self, debit: bool) -> String {
        let name = if debit { "Garage" } else { "Delivery" };
        match self.matched[usize::from(debit)] {
            None => format!("{name}    No confirmed payment"),
            Some(r) => format!(
                "{name}    {:+}    Checking  {} -> {}",
                r.trial.delta, r.trial.before, r.trial.expected
            ),
        }
    }
    pub(super) fn evidence(&self) -> Value {
        let entries = [false, true].map(|debit| {
            let index = usize::from(debit);
            let kind = definition(debit)?;
            let receipt = self.matched[index].map(|r| {
                json!({
                    "token":r.token,"actor":r.trial.actor,"delta":r.trial.delta,
                    "transaction":r.trial.transaction,"report":r.report,
                    "before":r.trial.before,"after":r.trial.expected
                })
            });
            let confidence = if receipt.is_some() {
                "native_amount_matched"
            } else if self.bindings[index].is_some() {
                "registered_in_vickimod"
            } else {
                "definition_only"
            };
            Some(json!({
                "id":kind.id(),"name":kind.display_name(),"icon":kind.icon,
                "core_label":self.bindings[index],"matched_receipt":receipt,
                "confidence":confidence
            }))
        });
        json!({"types":entries,"phone_binding":null,"phone_label_verified":false,"phone_icon_verified":false})
    }
}

// Accept only known names emitted by the opt-in host trace. Never copy arbitrary
// log lines, file paths, text from plugins or title memory into bridge output.
const STOCK: &[&str] = &[
    "BuckMe",
    "Checking Account",
    "View Transactions",
    "Transactions",
    "Unknown",
    "Vice Auto Customs",
    "Pay 'n' Spray",
    "Pay ’n’ Spray",
    "Yasmani",
    "Tyrone",
    "Zenon's Pawn Shop",
    "Zenon’s Pawn Shop",
    "Prestige Firearms",
];
// Tracing uses the runtime binary's crate name as its target.
const PREFIX: &str = "vicki::mods::text::merchant: mods: merchant ";
const MAX_LINE: usize = 384;

fn candidate(s: &str) -> Option<(u32, &'static str, u32)> {
    let (hex, fields) = s
        .strip_prefix("stock label candidate key=0x")?
        .split_once(" name=\"")?;
    let (name, hits) = fields.split_once("\" hits=")?;
    let name = *STOCK.iter().find(|&&n| n == name)?;
    if hex.len() != 8 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let key = u32::from_str_radix(hex, 16).ok()?;
    let hits = hits.parse::<u32>().ok()?;
    (key != 0 && hits != 0).then_some((key, name, hits))
}

#[derive(Default)]
struct Labels {
    hits: std::collections::BTreeMap<(u32, &'static str), u64>,
    ready: bool,
    incomplete: bool,
    line: Vec<u8>,
    skipping: bool,
}
impl Labels {
    fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if b == b'\n' {
                if !self.skipping
                    && let Ok(line) = std::str::from_utf8(&self.line)
                    && let Some((_, body)) = line.trim_end().split_once(PREFIX)
                {
                    if body == "stock label trace ready" {
                        self.ready = true;
                    } else if body.starts_with("label trace incomplete") {
                        self.incomplete = true;
                    } else if let Some((key, name, n)) = candidate(body) {
                        if self.hits.len() >= 32 && !self.hits.contains_key(&(key, name)) {
                            self.incomplete = true;
                        } else {
                            let count = self.hits.entry((key, name)).or_default();
                            *count = count.saturating_add(u64::from(n));
                        }
                    }
                }
                self.line.clear();
                self.skipping = false;
            } else if self.line.len() < MAX_LINE {
                self.line.push(b);
            } else {
                self.skipping = true;
            }
        }
    }
}

// Keep a single file descriptor at the append cursor. Reading from EOF again
// works while the Windows writer is still holding the runtime log open.
#[derive(Default)]
pub(crate) struct Trace {
    file: Option<std::fs::File>,
    labels: Labels,
}

impl Trace {
    pub(crate) fn new() -> Self {
        Self {
            file: Self::open(),
            ..Default::default()
        }
    }
    fn open() -> Option<std::fs::File> {
        if std::env::var("VICKIMOD_MERCHANT_TRACE").ok()?.as_str() != "1" {
            return None;
        }
        let (dir, _) = crate::bridge::profile()?;
        let file = PathBuf::from(std::env::var_os("LARP_LOG_FILE")?);
        let name = file.file_name()?.to_str()?.strip_suffix("-runtime.log")?;
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_digit() || b == b'-')
            || file.canonicalize().ok()? != dir.parent()?.join("logs").join(file.file_name()?)
            || !file.is_file()
        {
            return None;
        }
        std::fs::File::open(file).ok()
    }
    pub(crate) fn annotate(&mut self, diagnostics: &mut Value) {
        let Some(book) = diagnostics
            .get_mut("merchants")
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        let mut backlog = false;
        if let Some(file) = &mut self.file {
            let mut buf = [0u8; 16384];
            for _ in 0..16 {
                match file.read(&mut buf) {
                    Ok(n) => {
                        self.labels.feed(&buf[..n]);
                        backlog = n == buf.len();
                        if !backlog {
                            break;
                        }
                    }
                    Err(_) => {
                        self.labels.incomplete = true;
                        break;
                    }
                }
            }
        }
        let entries: Vec<_> = self
            .labels
            .hits
            .iter()
            .map(|(&(key, name), n)| json!({"name":name,"key":format!("{key:08X}"),"hits":n}))
            .collect();
        book.insert(
            "stock_trace".into(),
            json!({
                "available":self.file.is_some(),"ready":self.labels.ready,
                "incomplete":self.labels.incomplete,"catching_up":backlog,
                "confidence":"text_lookup_only","labels":entries
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn label_trace_counts_only_complete_known_records_and_never_binds_unknown() {
        let mut trace = Trace::default();
        let line =
            format!("{PREFIX}stock label candidate key=0x0c7108c0 name=\"Unknown\" hits=7\r\n");
        let mut view = json!({"merchants":Book::default().evidence()});
        trace
            .labels
            .feed(format!("{PREFIX}stock label trace ready\n").as_bytes());
        trace.labels.feed(&line.as_bytes()[..16]);
        assert!(trace.labels.hits.is_empty());
        trace.labels.feed(&line.as_bytes()[16..]);
        trace.labels.feed(line.as_bytes());
        trace
            .labels
            .feed(line.replace("Unknown", "untrusted label").as_bytes());
        trace
            .labels
            .feed(line.replace("hits=7", "hits=-5").as_bytes());
        trace
            .labels
            .feed(line.replace("0c7108c0", "bad").as_bytes());
        trace.labels.feed(&[b'x'; MAX_LINE + 1]);
        trace.labels.feed(line.as_bytes());
        trace
            .labels
            .feed(format!("{PREFIX}label trace incomplete dropped=1\n").as_bytes());
        trace.annotate(&mut view);
        let labels = &view["merchants"]["stock_trace"];
        assert_eq!(labels["ready"], true);
        assert_eq!(labels["incomplete"], true);
        assert_eq!(
            labels["labels"],
            json!([{"key":"0C7108C0","name":"Unknown","hits":14}])
        );
        assert_eq!(view["merchants"]["phone_label_verified"], false);
        assert!(view["merchants"]["phone_binding"].is_null());
    }

    #[test]
    fn two_receipts_survive_changed_selection_and_conflicting_observations() {
        let mut book = Book::default();
        for (i, delta) in [5, -5].into_iter().enumerate() {
            let label = 0x80000000 + i as u32;
            let mut request = Request::new(
                1,
                1,
                delta,
                VICKIMOD_PLAYGROUND,
                "",
                definition(i == 1).unwrap().icon,
            )
            .unwrap();
            request.label = label;
            let r = Receipt {
                token: i as u64 + 1,
                request,
                trial: Trial {
                    actor: 1,
                    before: 100,
                    expected: 100 + delta,
                    delta,
                    status: MATCHED,
                    transaction: 12,
                    ..Default::default()
                },
                submitted: 1,
                report: 13,
            };
            book.observe(r);
            assert!(book.matched[i].is_none());
            book.bindings[i] = Some(label);
            book.observe(Receipt { report: 0, ..r });
            book.observe(Receipt {
                trial: Trial {
                    status: UNCERTAIN,
                    ..r.trial
                },
                ..r
            });
            assert!(book.matched[i].is_none());
            book.observe(r);
        }
        let view = book.evidence();
        assert_eq!(view["types"][0]["matched_receipt"]["delta"], 5);
        assert_eq!(view["types"][1]["matched_receipt"]["delta"], -5);
        assert!(book.receipt_line(false).contains("+5"));
        assert!(book.receipt_line(true).contains("-5"));
        assert_eq!(view["phone_icon_verified"], false);
    }
}
