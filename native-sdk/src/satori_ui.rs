//! Satori's screen on the client: the mod's own screen (as Joon's), in the old GUI's grey. Three
//! tabs: Structures and Biomes (a search box and a list: a click asks her to look) and Players (a
//! click asks where they are, which she answers only from her owner's head). Her answers come in
//! chat. What it shows comes from the server (`net::SatoriView`); what is asked goes back as
//! `net::SatoriAct`, sent on the next client tick.
//!
//! On her owner's back she also outlines the mobs and players near them, on their screen alone.

use std::sync::Mutex;

use mod_api::{ClientHost, DrawContext, Text};

use crate::net::{SatoriAct, SatoriView};
use crate::satori::{BIOME_REACH, STRUCTURE_REACH, pretty};

const MOD_ID: &str = crate::joon_ui::MOD_ID;

type Rect = [f32; 4];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Structures,
    Biomes,
    Players,
}

const TABS: [(Tab, &str); 3] = [(Tab::Structures, "Structures"), (Tab::Biomes, "Biomes"), (Tab::Players, "Players")];

#[derive(Debug, Default)]
struct Ui {
    view: Option<SatoriView>,
    open: bool,
    want_open: bool,
    want_close: bool,
    tab: Tab,
    query: String,
    top: usize,
    outbox: Vec<SatoriAct>,
}

static UI: Mutex<Option<Ui>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let mut g = UI.lock().ok()?;
    Some(f(g.get_or_insert_with(Ui::default)))
}

pub(crate) fn receive(data: &[u8]) {
    let Ok(v) = crate::net::decode_satori(data) else { return };
    with(|ui| match v {
        Some(v) => {
            if ui.view.is_none() {
                *ui = Ui { outbox: std::mem::take(&mut ui.outbox), ..Ui::default() };
                ui.want_open = true;
            }
            ui.view = Some(v);
        }
        None => {
            ui.view = None;
            ui.want_close = ui.open;
        }
    });
}

/// Her screen is the one up (Joon's shares the mod's screen, and is hers only when Satori's isn't).
pub(crate) fn ours(host: &dyn ClientHost, id: &str) -> bool {
    id == "mod" && host.mod_screen() == Some(MOD_ID) && with(|ui| ui.open && ui.view.is_some()) == Some(true)
}

fn send(host: &mut dyn ClientHost, a: &SatoriAct) {
    let _ = host.send_payload_to_server(
        &mod_api::PayloadId(crate::net::SATORI_ACT.into()),
        mod_api::PayloadBytes(crate::net::encode_satori_act(a)),
    );
}

pub(crate) fn tick(host: &mut dyn ClientHost) {
    let Some((out, open, close)) = with(|ui| (std::mem::take(&mut ui.outbox), std::mem::take(&mut ui.want_open), std::mem::take(&mut ui.want_close)))
    else {
        return;
    };
    for a in &out {
        send(host, a);
    }
    if close {
        if with(|ui| ui.open) == Some(true) {
            host.mod_screen_close(MOD_ID);
        }
        with(|ui| {
            ui.open = false;
            ui.view = None;
        });
        send(host, &SatoriAct::Close);
        return;
    }
    if open {
        let up = host.mod_screen() == Some(MOD_ID) || host.mod_screen_open(MOD_ID);
        with(|ui| {
            ui.open = up;
            if !up {
                ui.view = None;
                ui.outbox.push(SatoriAct::Close);
            }
        });
        return;
    }
    let shut = host.mod_screen() != Some(MOD_ID);
    let gone = with(|ui| {
        let gone = ui.open && shut;
        if gone {
            ui.open = false;
            ui.view = None;
        }
        gone
    });
    if gone == Some(true) {
        send(host, &SatoriAct::Close);
    }
}

// ---- What the lists hold ----

/// The ids whose id or name holds every word typed (a whole id first).
fn search(all: &[String], query: &str) -> Vec<String> {
    let q = query.trim().to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut found: Vec<String> = all
        .iter()
        .filter(|id| {
            let name = pretty(id).to_lowercase();
            words.iter().all(|w| id.contains(w) || name.contains(w))
        })
        .cloned()
        .collect();
    let exact = if q.contains(':') { q.clone() } else { format!("minecraft:{}", q.replace(' ', "_")) };
    if let Some(i) = found.iter().position(|id| *id == exact) {
        let hit = found.remove(i);
        found.insert(0, hit);
    }
    found
}

/// The rows of the tab shown: what each asks for, and its words.
fn rows(v: &SatoriView, tab: Tab, query: &str) -> Vec<(SatoriAct, String)> {
    match tab {
        Tab::Structures => search(&v.structures, query).into_iter().map(|id| (SatoriAct::Structure(id.clone()), pretty(&id))).collect(),
        Tab::Biomes => search(&v.biomes, query).into_iter().map(|id| (SatoriAct::Biome(id.clone()), pretty(&id))).collect(),
        Tab::Players => {
            let q = query.trim().to_lowercase();
            v.players.iter().filter(|(_, n)| n.to_lowercase().contains(&q)).map(|(u, n)| (SatoriAct::Player(*u), n.clone())).collect()
        }
    }
}

// ---- Layout ----

const PW: f32 = 256.0;
const PH: f32 = 222.0;
const PANEL: u32 = 0xFFC6_C6C6;
const LABEL: u32 = 0xFF40_4040;
const DIM: u32 = 0xFF70_7070;
const RED: u32 = 0xFFAA_0000;
const ROWS: usize = 11;
const ROW_H: f32 = 14.0;
const LIST_TOP: f32 = 44.0;

fn origin(window: Rect) -> [f32; 2] {
    let x = (window[0] + (window[2] - PW) / 2.0).floor();
    let y = (window[1] + (window[3] - PH) / 2.0 + 9.0).floor().max(window[1] + 20.0);
    [x, y]
}

fn at(o: [f32; 2], x: f32, y: f32, w: f32, h: f32) -> Rect {
    [o[0] + x, o[1] + y, w, h]
}

fn inside(r: Rect, p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

fn tab_rect(o: [f32; 2], t: Tab) -> Rect {
    let i = TABS.iter().position(|(k, _)| *k == t).unwrap_or(0) as f32;
    at(o, 4.0 + 74.0 * i, -19.0, 72.0, 21.0)
}

fn search_rect(o: [f32; 2]) -> Rect {
    at(o, 8.0, 24.0, 240.0, 14.0)
}

fn row_rect(o: [f32; 2], r: usize) -> Rect {
    at(o, 8.0, LIST_TOP + ROW_H * r as f32, 232.0, ROW_H)
}

// ---- Input ----

pub(crate) fn pressed(window: Rect, mouse: [f32; 2], button: i32) {
    if button != 0 {
        return;
    }
    let o = origin(window);
    with(|ui| {
        for (t, _) in TABS {
            if inside(tab_rect(o, t), mouse) && ui.tab != t {
                ui.tab = t;
                ui.query.clear();
                ui.top = 0;
                return;
            }
        }
        let Some(v) = ui.view.as_ref() else { return };
        let list = rows(v, ui.tab, &ui.query);
        for r in 0..ROWS {
            if inside(row_rect(o, r), mouse)
                && let Some((a, _)) = list.get(ui.top + r)
            {
                ui.outbox.push(a.clone());
                // Her answer is in chat: the screen makes way for it.
                ui.want_close = true;
                return;
            }
        }
    });
}

pub(crate) fn scrolled(window: Rect, mouse: [f32; 2], by: f64) {
    let o = origin(window);
    with(|ui| {
        let Some(v) = ui.view.as_ref() else { return };
        if !inside(at(o, 0.0, LIST_TOP, PW, ROW_H * ROWS as f32), mouse) || by == 0.0 {
            return;
        }
        let len = rows(v, ui.tab, &ui.query).len();
        let max = len.saturating_sub(ROWS);
        ui.top = if by > 0.0 { ui.top.saturating_sub(3) } else { (ui.top + 3).min(max) };
    });
}

pub(crate) fn typed(c: char) {
    with(|ui| {
        if !c.is_control() && ui.query.chars().count() < 40 {
            ui.query.extend(c.to_lowercase());
            ui.top = 0;
        }
    });
}

/// Backspace in the search; Enter takes the first row.
pub(crate) fn key(name: &str) {
    with(|ui| match name {
        "key.keyboard.backspace" => {
            ui.query.pop();
            ui.top = 0;
        }
        "key.keyboard.enter" | "key.keyboard.keypad.enter" => {
            let Some(v) = ui.view.as_ref() else { return };
            if let Some((a, _)) = rows(v, ui.tab, &ui.query).into_iter().next() {
                ui.outbox.push(a);
                ui.want_close = true;
            }
        }
        _ => {}
    });
}

// ---- Drawing (the old GUI's, as Joon's screen) ----

fn panel(d: &mut dyn DrawContext, r: Rect) {
    let [x, y, w, h] = r;
    d.fill([x + 1.0, y, w - 2.0, h], 0xFF00_0000);
    d.fill([x, y + 1.0, w, h - 2.0], 0xFF00_0000);
    d.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], 0xFFFF_FFFF);
    d.fill([x + 3.0, y + 3.0, w - 4.0, h - 4.0], 0xFF55_5555);
    d.fill([x + 3.0, y + 3.0, w - 6.0, h - 6.0], PANEL);
}

fn fit(d: &dyn DrawContext, text: &str, width: f32) -> String {
    if d.text_width(text) <= width {
        return text.to_owned();
    }
    let mut cut: String = text.to_owned();
    while !cut.is_empty() && d.text_width(&format!("{cut}...")) > width {
        cut.pop();
    }
    format!("{cut}...")
}

fn label(d: &mut dyn DrawContext, text: &str, at: [f32; 2], argb: u32) {
    d.text(text, at, argb, false);
}

fn scrollbar(d: &mut dyn DrawContext, track: Rect, top: usize, len: usize, shown: usize) {
    if len <= shown {
        return;
    }
    d.fill(track, 0xFF00_0000);
    let h = (track[3] * shown as f32 / len as f32).max(8.0);
    let y = track[1] + (track[3] - h) * top as f32 / (len - shown) as f32;
    d.fill([track[0], y, track[2], h], 0xFF80_8080);
    d.fill([track[0], y, track[2] - 1.0, h - 1.0], 0xFFC0_C0C0);
}

fn blink() -> bool {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(true, |t| t.as_millis() / 500 % 2 == 0)
}

pub(crate) fn draw(_host: &dyn ClientHost, d: &mut dyn DrawContext, window: Rect, mouse: [f32; 2]) {
    let Some(Some((v, tab, query, top))) =
        UI.lock().ok().map(|g| g.as_ref().and_then(|ui| ui.view.clone().map(|v| (v, ui.tab, ui.query.clone(), ui.top))))
    else {
        return;
    };
    let o = origin(window);
    d.fill(window, 0x9010_1010);
    for (other, _) in TABS.iter().filter(|(t, _)| *t != tab) {
        let tr = tab_rect(o, *other);
        panel(d, [tr[0], tr[1] + 2.0, tr[2], tr[3]]);
        d.fill([tr[0] + 3.0, tr[1] + 5.0, tr[2] - 6.0, tr[3] - 6.0], 0xFFA0_A0A0);
    }
    panel(d, [o[0], o[1], PW, PH]);
    let cr = tab_rect(o, tab);
    panel(d, cr);
    d.fill([cr[0] + 3.0, cr[1] + 3.0, cr[2] - 6.0, cr[3]], PANEL);
    for (t, name) in TABS {
        let r = tab_rect(o, t);
        let w = d.text_width(name);
        let y = if t == tab { r[1] + 7.0 } else { r[1] + 9.0 };
        label(d, name, [(r[0] + (r[2] - w) / 2.0).floor(), y], if t == tab { LABEL } else { DIM });
    }
    let title = match tab {
        Tab::Structures => "What should Satori look for?",
        Tab::Biomes => "Which biome should Satori find?",
        Tab::Players => "Whose mind should Satori read?",
    };
    label(d, title, [o[0] + 8.0, o[1] + 10.0], LABEL);
    // The search box.
    let field = search_rect(o);
    d.fill(field, 0xFFA0_A0A0);
    d.fill([field[0] + 1.0, field[1] + 1.0, field[2] - 2.0, field[3] - 2.0], 0xFF00_0000);
    let caret = if blink() { "_" } else { "" };
    let shown = if query.is_empty() && !blink() { "Type to search".to_owned() } else { format!("{query}{caret}") };
    let mut text = shown;
    while d.text_width(&text) > field[2] - 6.0 && !text.is_empty() {
        text.remove(0);
    }
    d.text(&text, [field[0] + 3.0, field[1] + 3.0], if query.is_empty() { 0xFF70_7070 } else { 0xFFE0_E0E0 }, true);
    // The list.
    let list = rows(&v, tab, &query);
    let top = top.min(list.len().saturating_sub(ROWS));
    let mut tip = None;
    for r in 0..ROWS {
        let Some((a, name)) = list.get(top + r) else { break };
        let rr = row_rect(o, r);
        let hover = inside(rr, mouse);
        if hover {
            d.fill(rr, 0xFF7E_88BF);
        } else if r % 2 == 1 {
            d.fill(rr, 0xFFB8_B8B8);
        }
        let colour = if hover { 0xFFFF_FFA0 } else { LABEL };
        let name = fit(d, name, rr[2] - 8.0);
        d.text(&name, [rr[0] + 4.0, rr[1] + 3.0], colour, hover);
        if hover && let SatoriAct::Structure(id) | SatoriAct::Biome(id) = a {
            tip = Some(id.clone());
        }
    }
    scrollbar(d, [o[0] + 243.0, o[1] + LIST_TOP, 4.0, ROW_H * ROWS as f32], top, list.len(), ROWS);
    if list.is_empty() {
        let none = if tab == Tab::Players && v.players.is_empty() { "Nobody else is here" } else { "Nothing found" };
        label(d, none, [o[0] + 12.0, o[1] + LIST_TOP + 4.0], RED);
    }
    let (a, b) = match tab {
        Tab::Structures => (format!("She looks within {STRUCTURE_REACH} blocks, and stops"), "rather than make the server lag.".to_owned()),
        Tab::Biomes => (format!("She looks as far as {BIOME_REACH} blocks,"), "a little at a time: far ones take a while.".to_owned()),
        Tab::Players if v.on_head => ("A closed third eye can't be read.".to_owned(), "Her answer comes in chat.".to_owned()),
        Tab::Players => ("Wear her on your back to read minds.".to_owned(), "A closed third eye can't be read.".to_owned()),
    };
    let warn = tab == Tab::Players && !v.on_head;
    label(d, &a, [o[0] + 8.0, o[1] + 200.0], if warn { RED } else { DIM });
    label(d, &b, [o[0] + 8.0, o[1] + 210.0], DIM);
    if let Some(tip) = tip {
        let _ = d.gui_tooltip(&[Text::literal(tip)], mouse);
    }
}

// ---- On the back: who is near ----

/// How near a mob or player must be to be outlined, in blocks.
const SEE: f64 = 32.0;

/// Whether the local player wears a Satori Doll on their back, by name in what they were told.
fn wearing(host: &dyn ClientHost) -> Option<(u32, [f64; 3])> {
    let me = host.local_player()?;
    if !crate::summons::client_sight() {
        let name = me.name(host)?;
        let worn = crate::CLIENT_WORN.lock().ok()?.get(&name).cloned()?;
        if !worn.iter().flatten().any(|d| d.name == crate::goals::SATORI) {
            return None;
        }
    }
    let e = me.entity();
    Some((e.id(), e.position(host)?))
}

/// What a mob, an animal or a doll isn't. A client can't ask whether anything but its own player is
/// living, so this goes by the kind.
const LIFELESS: [&str; 41] = [
    "area_effect_cloud", "armor_stand", "arrow", "spectral_arrow", "breeze_wind_charge", "wind_charge", "block_display",
    "item_display", "text_display", "dragon_fireball", "egg", "end_crystal", "ender_pearl", "evoker_fangs",
    "experience_bottle", "experience_orb", "eye_of_ender", "falling_block", "fireball", "small_fireball",
    "firework_rocket", "fishing_bobber", "glow_item_frame", "item_frame", "interaction", "item", "leash_knot",
    "lightning_bolt", "llama_spit", "marker", "ominous_item_spawner", "painting", "potion", "splash_potion",
    "lingering_potion", "shulker_bullet", "snowball", "tnt", "trident", "wither_skull", "minecart",
];

/// Whether an entity of this kind is alive.
fn alive(kind: &str) -> bool {
    let (space, path) = kind.split_once(':').unwrap_or(("minecraft", kind));
    !(LIFELESS.contains(&path)
        || ["_minecart", "_boat", "_raft", "_bullet"].iter().any(|end| path.ends_with(end))
        || matches!(space, "lunatic" | "horizon_magic_brooms"))
}

/// A mob or player near the one wearing her: outlined white, as by a spectral arrow, on their
/// screen alone.
pub(crate) fn outline(host: &dyn ClientHost, entity_id: u32, kind: &str, outline: &mut Option<u32>) {
    if outline.is_some() || !alive(kind) {
        return;
    }
    let Some((me, at)) = wearing(host) else { return };
    if entity_id == me {
        return;
    }
    let Some(e) = host.entity(entity_id) else { return };
    let Some(p) = e.position(host) else { return };
    let d2 = (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2) + (p[2] - at[2]).powi(2);
    if d2 <= SEE * SEE {
        *outline = Some(0xFF_FF_FF);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobs_are_told_from_things() {
        for kind in ["minecraft:zombie", "minecraft:cow", "minecraft:player", "thmobs:cirno", "arcadiandream:fairy", "alice_dolls:doll"] {
            assert!(alive(kind), "{kind}");
        }
        for kind in ["minecraft:item", "minecraft:oak_boat", "minecraft:chest_minecart", "arcadiandream:star_bullet", "lunatic:gourd_flail", "minecraft:armor_stand"] {
            assert!(!alive(kind), "{kind}");
        }
    }

    #[test]
    fn the_search_finds_by_id_or_name_and_puts_a_whole_id_first() {
        let all: Vec<String> = ["minecraft:village_desert", "minecraft:village_plains", "minecraft:desert_pyramid"].map(String::from).to_vec();
        assert_eq!(search(&all, "village"), vec!["minecraft:village_desert", "minecraft:village_plains"]);
        assert_eq!(search(&all, "desert pyramid"), vec!["minecraft:desert_pyramid"]);
        assert_eq!(search(&all, "village plains")[0], "minecraft:village_plains");
    }
}
