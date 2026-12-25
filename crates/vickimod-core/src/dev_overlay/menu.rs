//! Navigation is owned by Core. A plugin never receives the Enter that opened it.
use super::*;
const LOOT: u32 = 0xec00_0006;
const PLAYGROUND: u32 = 0x56494d50;
const GROUPS: [&str; 4] = ["Mods", "Testing", "Money", "Details"];

fn entry(id: u32) -> (usize, u8, &'static str, &'static str) {
    match id {
        1 => (0, 0, "Interiors", "Rooms and access"),
        2 => (0, 1, "Properties", "Garages and ownership"),
        LOOT => (1, 0, "Loot Lab", "Inspect and change equipped bags"),
        0xec00_0009 => (1, 1, "Native previews", "Temporary in-game objects"),
        0xec00_0007 => (1, 2, "World Loot", "Place and inspect a loot site"),
        PLAYGROUND => (1, 3, "Playground", "Stations, vehicles and samples"),
        0xec00_0004 => (2, 0, "BuckMe", "Review and confirm a transfer"),
        0xec00_0005 => (2, 1, "Payments", "Request a credit or debit"),
        0xec00_0001 => (2, 2, "Economy", "Cash and account tests"),
        0xec00_0008 => (3, 0, "Inventory", "Equipment and stack IDs"),
        0xec00_0002 => (3, 1, "Evidence", "Inventory reports and transfers"),
        0xec00_0003 => (3, 2, "Loot", "Item catalog"),
        _ => (0, 255, "", "Plugin controls"),
    }
}
fn title(id: u32, t: &DevTabModel) -> &str {
    match entry(id).2 {
        "" => &t.tab_name,
        s => s,
    }
}
fn pages(tabs: &BTreeMap<u32, DevTabModel>, group: usize) -> Vec<u32> {
    let mut ids: Vec<_> = tabs
        .keys()
        .copied()
        .filter(|&k| entry(k).0 == group)
        .collect();
    ids.sort_by_key(|&k| entry(k).1);
    ids
}
fn step(i: usize, n: usize, forward: bool) -> usize {
    (i + if forward { 1 } else { n - 1 }) % n
}
impl OverlayState {
    pub(super) fn review_page(&mut self, page: u32) -> bool {
        let channel = match page {
            1 => 0xec00_0001,
            2 => 0xec00_0004,
            _ => return false,
        };
        if !self.inspector_open || self.f10_menu_open || !self.tabs.contains_key(&channel) {
            return false;
        }
        self.drain();
        self.home = false;
        self.active_channel = channel;
        true
    }

    pub(super) fn drain(&mut self) {
        self.nav_up = false;
        self.nav_down = false;
        self.nav_left = false;
        self.nav_right = false;
        self.nav_confirm = false;
        self.nav_back = false;
    }
    fn section(&mut self, forward: bool) {
        let mut group = entry(self.active_channel).0;
        for _ in 1..GROUPS.len() {
            group = step(group, GROUPS.len(), forward);
            if let Some(id) = pages(&self.tabs, group).first() {
                self.active_channel = *id;
                break;
            }
        }
        self.drain()
    }
    pub(super) fn cycle(&mut self, forward: bool) {
        let group = entry(self.active_channel).0;
        let list = pages(&self.tabs, group);
        if let Some(i) = list.iter().position(|k| *k == self.active_channel) {
            self.active_channel = list[step(i, list.len(), forward)]
        }
        self.drain();
    }
    pub(super) fn navigate(&mut self, edge: [bool; 10]) {
        let [toggle, _, up, down, left, right, enter, back, prev, next] = edge;
        if toggle {
            self.inspector_open = !self.inspector_open;
            if self.inspector_open && !self.started {
                self.home = true;
                self.started = true;
                if self.tabs.contains_key(&LOOT) {
                    self.active_channel = LOOT
                }
            }
            self.drain();
            return;
        }
        if !self.inspector_open {
            return;
        }
        if back {
            if self.home {
                self.inspector_open = false
            }
            self.home = true;
            self.drain();
        } else if prev || next {
            if prev != next {
                if self.home {
                    self.section(next)
                } else {
                    self.cycle(next)
                }
            }
        } else if self.home {
            self.drain();
            if left != right {
                self.section(right)
            } else if up != down {
                self.cycle(down)
            } else if enter && !left && !up && self.tabs.contains_key(&self.active_channel) {
                self.home = false
            }
        } else {
            self.nav_up |= up;
            self.nav_down |= down;
            self.nav_left |= left;
            self.nav_right |= right;
            if self.nav_up || self.nav_down || self.nav_left || self.nav_right {
                self.nav_confirm = false
            } else {
                self.nav_confirm |= enter;
            }
        }
    }
}

pub(super) struct Card {
    pub header: String,
    pub subtitle: String,
    pub rows: Vec<String>,
    pub selected: usize,
    pub footer: &'static str,
    pub sections: Vec<usize>,
    pub group: usize,
}
pub(super) fn card(tabs: &BTreeMap<u32, DevTabModel>, id: u32, home: bool) -> Option<Card> {
    let active = tabs.get(&id)?;
    let group = entry(id).0;
    let group_pages = pages(tabs, group);
    let index = group_pages.iter().position(|&k| k == id)?;
    let sections = (0..GROUPS.len())
        .filter(|&g| tabs.keys().any(|&k| entry(k).0 == g))
        .collect();
    Some(if home {
        Card {
            header: "VICKIMOD    /    Developer tools".into(),
            subtitle: String::new(),
            rows: group_pages
                .iter()
                .map(|&k| format!("{}\t{}", title(k, &tabs[&k]), entry(k).3))
                .collect(),
            selected: index,
            footer: "Left / Right   Section       Up / Down   Tool       Enter   Open       Back   Close",
            sections,
            group,
        }
    } else {
        Card {
            header: format!(
                "VICKIMOD    /    {}    /    {}",
                GROUPS[group],
                title(id, active)
            ),
            subtitle: active.status_line.clone(),
            rows: active.rows.clone(),
            selected: active.selected_row,
            footer: if group_pages.len() > 1 {
                "Backspace   All tools          PgUp / PgDn   Switch tool          F11   Close"
            } else {
                "Backspace   All tools          F11   Close"
            },
            sections: vec![],
            group,
        }
    })
}
pub(super) fn draw(
    card: Card,
    dc: HDC,
    pixels: &mut [u32],
    w: usize,
    h: usize,
) -> (i32, i32, i32, i32) {
    let (left, top) = (22, 46);
    let width = 600.min(w as i32 - 40);
    let home = !card.sections.is_empty();
    let step = if home { 42 } else { 27 };
    let count = card
        .rows
        .len()
        .min(((h as i32 - top - 124) / step).max(1) as usize);
    let start = card
        .selected
        .saturating_sub(count / 2)
        .min(card.rows.len() - count);
    let height = 111 + step * count as i32;
    let clip = RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    };
    let ink = 0x00f9f6ed;
    let muted = 0x00c4b4a6;
    let mint = 0x00cbdc62;
    let text = |x, y, s: &str, c| draw_text_clipped(dc, left + x, top + y, &clip, s, c);
    let mut fill = |x, y, dx, dy, c| fill_premul_rect(pixels, w, h, left + x, top + y, dx, dy, c);
    fill(0, 0, width, height, premul_argb(242, 15, 22, 31));
    fill(0, 0, width, 3, premul_argb(255, 98, 220, 203));
    text(16, 12, &card.header, ink);
    if home {
        let stride = (width - 32) / card.sections.len() as i32;
        for (i, g) in card.sections.iter().enumerate() {
            let x = 16 + i as i32 * stride;
            if *g == card.group {
                fill(x, 61, stride - 14, 2, premul_argb(255, 98, 220, 203));
            }
            text(
                x,
                38,
                GROUPS[*g],
                if *g == card.group { mint } else { muted },
            );
        }
    } else {
        text(16, 39, &card.subtitle, mint);
    }
    for (i, row) in card.rows.iter().enumerate().skip(start).take(count) {
        let y = 71 + step * (i - start) as i32;
        let selected = i == card.selected;
        if selected {
            fill(9, y, width - 18, step - 2, premul_argb(250, 30, 66, 73));
            fill(9, y, 3, step - 2, premul_argb(255, 98, 220, 203));
        }
        let top = y + (step - 21) / 2;
        let c = if selected { ink } else { muted };
        if home && let Some((name, description)) = row.split_once('\t') {
            text(21, top, name, if selected { mint } else { ink });
            text(186, top, description, c);
        } else {
            text(19, top, row, c);
        }
    }
    fill(15, height - 35, width - 30, 1, premul_argb(255, 53, 67, 81));
    text(16, height - 27, card.footer, muted);
    fixup_gdi_text_alpha_region(pixels, w, h, left, top, width, height);
    (left, top, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn press(g: &mut OverlayState, i: usize) {
        let mut keys = [false; 10];
        keys[i] = true;
        g.navigate(keys);
    }
    fn fixture() -> OverlayState {
        let mut g = OverlayState::default();
        for id in [
            1,
            2,
            LOOT,
            0xec00_0009,
            0xec00_0004,
            0xec00_0005,
            0xec00_0008,
            88,
        ] {
            g.tabs.insert(
                id,
                DevTabModel {
                    tab_name: "External".into(),
                    ..Default::default()
                },
            );
        }
        g.active_channel = 1;
        g
    }
    #[test]
    fn payment_handoff_requires_f11_and_discards_all_navigation() {
        let mut g = OverlayState::default();
        for id in [0xec00_0001, 0xec00_0004] {
            g.tabs.insert(id, DevTabModel::default());
        }
        assert!(!g.review_page(1));
        g.inspector_open = true;
        g.f10_menu_open = true;
        assert!(!g.review_page(2));
        g.f10_menu_open = false;
        assert!(!g.review_page(3));
        for (page, id) in [(1, 0xec00_0001), (2, 0xec00_0004)] {
            g.home = true;
            g.nav_confirm = true;
            g.nav_left = true;
            assert!(g.review_page(page));
            assert_eq!(g.active_channel, id);
            assert!(!g.home && !g.nav_left && !g.nav_confirm);
            g.tabs.remove(&id);
            assert!(!g.review_page(page));
        }
    }

    #[test]
    fn release_requires_validation_or_explicit_opt_in() {
        assert!(!developer_ui(None, None, false, false));
        assert!(developer_ui(None, None, false, true));
        assert!(developer_ui(Some("1"), None, false, false));
        assert!(developer_ui(None, Some("7d"), false, false));
        assert!(developer_ui(None, None, true, false));
        assert!(!developer_ui(Some("0"), Some("7d"), true, true))
    }
    #[test]
    fn home_enter_is_consumed_and_back_cannot_confirm() {
        let mut g = fixture();
        press(&mut g, 0);
        assert_eq!(g.active_channel, LOOT);
        assert!(g.home && g.inspector_open);
        let view = card(&g.tabs, LOOT, g.home).unwrap();
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.sections, vec![0, 1, 2, 3]);
        press(&mut g, 6);
        assert!(!g.home && !g.nav_confirm);
        press(&mut g, 6);
        assert!(g.nav_confirm);
        press(&mut g, 7);
        assert!(g.home && !g.nav_confirm);
        press(&mut g, 7);
        assert!(!g.inspector_open);
    }
    #[test]
    fn sections_skip_empty_groups_and_keep_payments_adjacent() {
        let mut g = fixture();
        press(&mut g, 0);
        press(&mut g, 5);
        press(&mut g, 3);
        assert_eq!(g.active_channel, 0xec00_0005);
        press(&mut g, 6);
        press(&mut g, 8);
        assert_eq!(g.active_channel, 0xec00_0004);
        assert!(!g.nav_confirm && !g.nav_down && !g.nav_right);
        press(&mut g, 7);
        g.tabs.remove(&0xec00_0008);
        press(&mut g, 5);
        assert_eq!(g.active_channel, 1);
        press(&mut g, 2);
        assert_eq!(g.active_channel, 88);
        assert!(card(&g.tabs, 88, true).unwrap().rows[2].contains("External"));
    }
    #[test]
    fn no_input_leaks_on_close_or_mixed_keys() {
        let mut g = fixture();
        press(&mut g, 0);
        press(&mut g, 6);
        press(&mut g, 3);
        press(&mut g, 6);
        assert!(!g.nav_confirm);
        press(&mut g, 0);
        assert!(!g.nav_down);
        press(&mut g, 0);
        assert!(!g.home && !g.nav_confirm);
        press(&mut g, 9);
        assert_eq!(g.active_channel, 0xec00_0009);
        press(&mut g, 9);
        assert_eq!(g.active_channel, LOOT)
    }
}
