
use std::collections::HashSet;
use std::sync::Mutex;

use mod_api::{ClientHost, DrawContext, Text};

const MOD_ID: &str = crate::joon_ui::MOD_ID;

type Rect = [f32; 4];

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Row {
    pub id: u32,
    pub kind: u8,
    pub nickname: String,
    pub owner: String,
    pub doing: String,
    pub place: String,
    pub ai_off: bool,
    pub hostile: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct View {
    pub rows: Vec<Row>,
    pub pe: u16,
    pub pe_max: u16,
    pub phantom: bool,
    pub level: u16,
    pub fe: u32,
    pub fe_max: u32,
    pub baubles: Vec<String>,
    pub chips: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Action {
    Close = 0,
    Refresh,
    Standby,
    Follow,
    Patrol,
    AiOn,
    AiOff,
    Here,
    Anchor,
    Locate,
    Mine,
    GiveNext,
    Change,
    Open,
    Drive,
    Backpack,
    Rename,
    Lance,
    HostileOn,
    HostileOff,
    SendBack,
    ToBack,
    Guignol,
    GuignolNear,
    Clone,
    ToOwner,
    AliceMenu,
    ClearPhantoms,
    Secret,
    Ender,
    Slots,
    Scan,
}

const ACTIONS: [Action; 32] = [
    Action::Close,
    Action::Refresh,
    Action::Standby,
    Action::Follow,
    Action::Patrol,
    Action::AiOn,
    Action::AiOff,
    Action::Here,
    Action::Anchor,
    Action::Locate,
    Action::Mine,
    Action::GiveNext,
    Action::Change,
    Action::Open,
    Action::Drive,
    Action::Backpack,
    Action::Rename,
    Action::Lance,
    Action::HostileOn,
    Action::HostileOff,
    Action::SendBack,
    Action::ToBack,
    Action::Guignol,
    Action::GuignolNear,
    Action::Clone,
    Action::ToOwner,
    Action::AliceMenu,
    Action::ClearPhantoms,
    Action::Secret,
    Action::Ender,
    Action::Slots,
    Action::Scan,
];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Act {
    pub action: Action,
    pub ids: Vec<u32>,
    pub kind: u8,
    pub text: String,
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    let b = &s.as_bytes()[..s.len().min(u16::MAX as usize)];
    out.extend((b.len() as u16).to_le_bytes());
    out.extend(b);
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

pub(crate) fn encode_view(v: &View) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((v.rows.len().min(u16::MAX as usize) as u16).to_le_bytes());
    for r in v.rows.iter().take(u16::MAX as usize) {
        out.extend(r.id.to_le_bytes());
        out.push(r.kind);
        put_str(&mut out, &r.nickname);
        put_str(&mut out, &r.owner);
        put_str(&mut out, &r.doing);
        put_str(&mut out, &r.place);
        out.push(u8::from(r.ai_off) | (u8::from(r.hostile) << 1));
    }
    out.extend(v.pe.to_le_bytes());
    out.extend(v.pe_max.to_le_bytes());
    out.push(u8::from(v.phantom));
    out.extend(v.level.to_le_bytes());
    out.extend(v.fe.to_le_bytes());
    out.extend(v.fe_max.to_le_bytes());
    for list in [&v.baubles, &v.chips] {
        out.push(list.len().min(32) as u8);
        for s in list.iter().take(32) {
            put_str(&mut out, s);
        }
    }
    out
}

pub(crate) fn decode_view(data: &[u8]) -> Option<View> {
    let mut r = Reader(data);
    let n = r.u16()?;
    let mut rows = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let (id, kind, nickname, owner, doing, place, flags) = (r.u32()?, r.u8()?, r.str()?, r.str()?, r.str()?, r.str()?, r.u8()?);
        rows.push(Row { id, kind, nickname, owner, doing, place, ai_off: flags & 1 != 0, hostile: flags & 2 != 0 });
    }
    let mut v = View { rows, pe: r.u16()?, pe_max: r.u16()?, phantom: r.u8()? != 0, level: r.u16()?, fe: r.u32()?, fe_max: r.u32()?, ..View::default() };
    for k in 0..2 {
        let n = r.u8()?;
        let list: Vec<String> = (0..n).map(|_| r.str()).collect::<Option<_>>()?;
        if k == 0 {
            v.baubles = list;
        } else {
            v.chips = list;
        }
    }
    Some(v)
}

pub(crate) fn encode_act(a: &Act) -> Vec<u8> {
    let mut out = vec![a.action as u8];
    out.extend((a.ids.len().min(u16::MAX as usize) as u16).to_le_bytes());
    for id in a.ids.iter().take(u16::MAX as usize) {
        out.extend(id.to_le_bytes());
    }
    out.push(a.kind);
    put_str(&mut out, &a.text);
    out
}

pub(crate) fn decode_act(data: &[u8]) -> Option<Act> {
    let mut r = Reader(data);
    let action = *ACTIONS.get(r.u8()? as usize)?;
    let n = r.u16()?;
    let mut ids = Vec::with_capacity(n.min(4096) as usize);
    for _ in 0..n {
        ids.push(r.u32()?);
    }
    Some(Act { action, ids, kind: r.u8()?, text: r.str()? })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Dolls,
    Change,
    Slots,
    Pack,
}

static PACK_SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ON_BACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static OPEN_PACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn open_pack() {
    OPEN_PACK.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn tabs() -> Vec<(Tab, &'static str)> {
    let mut t = TABS.to_vec();
    if PACK_SHOWN.load(std::sync::atomic::Ordering::Relaxed) {
        t.push((Tab::Pack, "Backpack"));
    }
    t
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Field {
    #[default]
    Search,
    Name,
}

#[derive(Debug, Default)]
struct Ui {
    view: Option<View>,
    open: bool,
    want_open: bool,
    tab: Tab,
    field: Field,
    query: String,
    name: String,
    top: usize,
    ticked: HashSet<u32>,
    outbox: Vec<Act>,
}

static UI: Mutex<Option<Ui>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let mut g = UI.lock().ok()?;
    Some(f(g.get_or_insert_with(Ui::default)))
}

pub(crate) fn receive(data: &[u8]) {
    let Some(v) = decode_view(data) else { return };
    with(|ui| {
        if ui.view.is_none() || !ui.open {
            ui.want_open = true;
        }
        let ids: HashSet<u32> = v.rows.iter().map(|r| r.id).collect();
        ui.ticked.retain(|id| ids.contains(id));
        ui.view = Some(v);
    });
}

const PICKED: u32 = 0xFF_AA_00;

pub(crate) fn outline(id: u32, outline: &mut Option<u32>) {
    if with(|ui| ui.ticked.contains(&id)) == Some(true) {
        *outline = Some(PICKED);
    }
}

pub(crate) fn untick_all() {
    with(|ui| ui.ticked.clear());
}

pub(crate) fn receive_close() {
    with(|ui| {
        ui.view = None;
        ui.open = false;
        ui.ticked.clear();
    });
}

pub(crate) fn ours(host: &dyn ClientHost, id: &str) -> bool {
    id == "mod" && host.mod_screen() == Some(MOD_ID) && with(|ui| ui.open && ui.view.is_some()) == Some(true)
}

fn send(host: &mut dyn ClientHost, a: &Act) {
    let _ = host.send_payload_to_server(&mod_api::PayloadId(crate::net::TEND_ACT.into()), mod_api::PayloadBytes(encode_act(a)));
}

fn act(action: Action) -> Act {
    Act { action, ids: Vec::new(), kind: 0, text: String::new() }
}

pub(crate) fn tick(host: &mut dyn ClientHost) {
    if OPEN_PACK.swap(false, std::sync::atomic::Ordering::Relaxed) {
        let _ = host.send_payload_to_server(&mod_api::PayloadId("horizon_backpacks:open_backpack".into()), mod_api::PayloadBytes(vec![1]));
    }
    let Some((out, open)) = with(|ui| (std::mem::take(&mut ui.outbox), std::mem::take(&mut ui.want_open))) else { return };
    for a in &out {
        send(host, a);
    }
    if open {
        let up = host.mod_screen() == Some(MOD_ID) || host.mod_screen_open(MOD_ID);
        with(|ui| {
            ui.open = up;
            if !up {
                ui.view = None;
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
        send(host, &act(Action::Close));
    }
}

fn kind_name(kind: u8) -> &'static str {
    crate::DOLLS.get(kind as usize).map_or("Doll", |d| d.name)
}

fn kind_item(kind: u8) -> &'static str {
    crate::DOLLS.get(kind as usize).map_or("alice_dolls:shanghai_doll", |d| d.item)
}

fn title(r: &Row) -> String {
    crate::titled(kind_name(r.kind), &r.nickname)
}

fn shown<'a>(v: &'a View, query: &str) -> Vec<&'a Row> {
    let q = query.trim().to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    v.rows
        .iter()
        .filter(|r| {
            let hay = format!("{} {} {} {}", title(r), r.owner, r.place, r.doing).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .collect()
}

const SMALLEST: [f32; 2] = [300.0, 230.0];
const LARGEST: [f32; 2] = [500.0, 330.0];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Lay {
    o: [f32; 2],
    w: f32,
    h: f32,
    list_w: f32,
    button_w: f32,
    button_h: f32,
    rows: usize,
}

impl std::ops::Index<usize> for Lay {
    type Output = f32;
    fn index(&self, i: usize) -> &f32 {
        &self.o[i]
    }
}
const PANEL: u32 = 0xFFC6_C6C6;
const LABEL: u32 = 0xFF40_4040;
const DIM: u32 = 0xFF70_7070;
const RED: u32 = 0xFFAA_0000;
const ROW_H: f32 = 20.0;
const LIST_TOP: f32 = 42.0;
const GRID: usize = 9;
const CELL: f32 = 20.0;

const TABS: [(Tab, &str); 3] = [(Tab::Dolls, "Dolls"), (Tab::Change, "Change doll"), (Tab::Slots, "Her slots")];

const BUTTONS: [(Option<Action>, &str); 26] = [
    (None, "All / none"),
    (Some(Action::Refresh), "Refresh"),
    (Some(Action::Standby), "Standby"),
    (Some(Action::Follow), "Follow"),
    (Some(Action::Patrol), "Patrol"),
    (Some(Action::Here), "Bring here"),
    (Some(Action::AiOn), "AI on"),
    (Some(Action::AiOff), "AI off"),
    (Some(Action::Anchor), "To anchor"),
    (Some(Action::Locate), "Locate"),
    (Some(Action::Mine), "Make mine"),
    (Some(Action::GiveNext), "Give next"),
    (Some(Action::Open), "Open"),
    (Some(Action::Drive), "Remote"),
    (Some(Action::Backpack), "Backpack"),
    (Some(Action::SendBack), "Send back"),
    (Some(Action::HostileOn), "Hostile"),
    (Some(Action::HostileOff), "Not hostile"),
    (Some(Action::ToBack), "On my back"),
    (Some(Action::Guignol), "Guignol"),
    (Some(Action::GuignolNear), "Guignol near"),
    (Some(Action::Clone), "Phantom clone"),
    (Some(Action::ClearPhantoms), "Clear phantoms"),
    (Some(Action::ToOwner), "To owner"),
    (Some(Action::AliceMenu), "Alice menu"),
    (Some(Action::Secret), "Next mode"),
];

fn origin(window: Rect) -> Lay {
    let w = (window[2] - 16.0).clamp(SMALLEST[0], LARGEST[0]).floor();
    let h = (window[3] - 32.0).clamp(SMALLEST[1], LARGEST[1]).floor();
    let x = (window[0] + (window[2] - w) / 2.0).floor();
    let y = (window[1] + (window[3] - h) / 2.0 + 9.0).floor().max(window[1] + 20.0);
    let button_w = (50.0 + (w - SMALLEST[0]) * 0.32).min(86.0).floor();
    Lay {
        o: [x, y],
        w,
        h,
        list_w: w - 2.0 * button_w - 26.0,
        button_w,
        button_h: ((h - 74.0) / 14.0).floor().clamp(11.0, 16.0),
        rows: ((h - 70.0) / ROW_H).floor() as usize,
    }
}

fn at(o: Lay, x: f32, y: f32, w: f32, h: f32) -> Rect {
    [o[0] + x, o[1] + y, w, h]
}

fn inside(r: Rect, p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

fn tab_rect(o: Lay, t: Tab) -> Rect {
    let all = tabs();
    let i = all.iter().position(|(k, _)| *k == t).unwrap_or(0) as f32;
    let w = ((o.w - 8.0) / all.len() as f32 - 2.0).min(110.0).floor();
    at(o, 4.0 + (w + 2.0) * i, -19.0, w, 21.0)
}

fn search_rect(o: Lay) -> Rect {
    at(o, 8.0, 24.0, o.list_w, 14.0)
}

fn row_rect(o: Lay, r: usize) -> Rect {
    at(o, 8.0, LIST_TOP + ROW_H * r as f32, o.list_w - 6.0, ROW_H)
}

fn button_rect(o: Lay, i: usize) -> Rect {
    let (col, row) = ((i % 2) as f32, (i / 2) as f32);
    at(o, o.list_w + 14.0 + col * (o.button_w + 4.0), 24.0 + row * o.button_h, o.button_w, o.button_h)
}

fn scan_rect(o: Lay) -> Rect {
    at(o, o.list_w + 14.0, 9.0, o.button_w * 2.0 + 4.0, 12.0)
}

fn name_rect(o: Lay) -> Rect {
    at(o, o.list_w + 14.0, 27.0 + 13.0 * o.button_h, o.button_w * 2.0 + 4.0, 14.0)
}

fn rename_rect(o: Lay) -> Rect {
    at(o, o.list_w + 14.0, 43.0 + 13.0 * o.button_h, o.button_w * 2.0 + 4.0, o.button_h)
}

fn cell_step(o: Lay) -> f32 {
    ((o.w - 12.0) / GRID as f32).floor()
}

fn cell_rect(o: Lay, i: usize) -> Rect {
    let (col, row) = ((i % GRID) as f32, (i / GRID) as f32);
    let step = cell_step(o);
    at(o, 8.0 + ((step - CELL) / 2.0 - 4.0).max(2.0).floor() + col * step, 40.0 + row * (CELL + 14.0), CELL, CELL)
}

fn ticked_ids(ui: &Ui) -> Vec<u32> {
    let Some(v) = ui.view.as_ref() else { return Vec::new() };
    v.rows.iter().map(|r| r.id).filter(|id| ui.ticked.contains(id)).collect()
}

fn push(ui: &mut Ui, action: Action) {
    let ids = ticked_ids(ui);
    ui.outbox.push(Act { action, ids, kind: 0, text: String::new() });
}

pub(crate) fn pressed(window: Rect, mouse: [f32; 2], button: i32) {
    if button != 0 {
        return;
    }
    let o = origin(window);
    with(|ui| {
        for (t, _) in tabs() {
            if inside(tab_rect(o, t), mouse) && ui.tab != t {
                if t == Tab::Pack {
                    OPEN_PACK.store(true, std::sync::atomic::Ordering::Relaxed);
                } else {
                    ui.tab = t;
                }
                return;
            }
        }
        let Some(v) = ui.view.clone() else { return };
        match ui.tab {
            Tab::Pack => {}
            Tab::Dolls => {
                if inside(search_rect(o), mouse) {
                    ui.field = Field::Search;
                    return;
                }
                if inside(scan_rect(o), mouse) {
                    push(ui, Action::Scan);
                    return;
                }
                if inside(name_rect(o), mouse) {
                    ui.field = Field::Name;
                    return;
                }
                if inside(rename_rect(o), mouse) {
                    let ids = ticked_ids(ui);
                    let text = std::mem::take(&mut ui.name);
                    ui.outbox.push(Act { action: Action::Rename, ids, kind: 0, text });
                    return;
                }
                let list = shown(&v, &ui.query);
                for r in 0..o.rows {
                    if inside(row_rect(o, r), mouse)
                        && let Some(row) = list.get(ui.top + r)
                    {
                        if !ui.ticked.remove(&row.id) {
                            ui.ticked.insert(row.id);
                        }
                        return;
                    }
                }
                for (i, (action, _)) in BUTTONS.iter().enumerate() {
                    if !inside(button_rect(o, i), mouse) {
                        continue;
                    }
                    match action {
                        None => {
                            let all: HashSet<u32> = list.iter().map(|r| r.id).collect();
                            if all.is_subset(&ui.ticked) && !all.is_empty() {
                                ui.ticked.retain(|id| !all.contains(id));
                            } else {
                                ui.ticked.extend(all);
                            }
                        }
                        Some(a) => push(ui, *a),
                    }
                    return;
                }
            }
            Tab::Change => {
                for (k, i) in change_kinds().into_iter().enumerate() {
                    if inside(cell_rect(o, k), mouse) {
                        let ids = ticked_ids(ui);
                        ui.outbox.push(Act { action: Action::Change, ids, kind: i as u8, text: String::new() });
                        return;
                    }
                }
            }
            Tab::Slots => {
                let on_slot = (0..9).any(|i| inside(at(o, 12.0 + (i % 3) as f32 * 22.0, 24.0 + (i / 3) as f32 * 22.0, 20.0, 20.0), mouse))
                    || (0..9).any(|i| inside(at(o, 12.0 + i as f32 * 22.0, 108.0, 20.0, 20.0), mouse));
                if on_slot || inside(slots_button(o), mouse) {
                    push(ui, Action::Slots);
                } else if inside(pack_button(o), mouse) {
                    push(ui, Action::Backpack);
                } else if inside(ender_button(o), mouse) {
                    push(ui, Action::Ender);
                }
            }
        }
    });
}

fn slots_button(o: Lay) -> Rect {
    at(o, 12.0, 146.0, 150.0, 18.0)
}

fn pack_button(o: Lay) -> Rect {
    at(o, 12.0, 168.0, 73.0, 18.0)
}

fn ender_button(o: Lay) -> Rect {
    at(o, 89.0, 168.0, 73.0, 18.0)
}

pub(crate) const PACK_TITLE: &str = "Alice Doll's backpack";

fn pack_ender_rect(rect: Rect) -> Rect {
    [rect[0] + rect[2] - 68.0, rect[1] + 4.0, 60.0, 12.0]
}

pub(crate) fn draw_pack_button(d: &mut dyn DrawContext, title: &str, rect: Rect, mouse: [f32; 2]) {
    if title.starts_with(PACK_TITLE) {
        let r = pack_ender_rect(rect);
        button(d, r, "Ender chest", inside(r, mouse));
    }
}

pub(crate) fn pack_pressed(title: &str, rect: Rect, mouse: [f32; 2]) -> bool {
    if !title.starts_with(PACK_TITLE) || !inside(pack_ender_rect(rect), mouse) {
        return false;
    }
    with(|ui| ui.outbox.push(act(Action::Ender)));
    true
}

pub(crate) fn scrolled(window: Rect, mouse: [f32; 2], by: f64) {
    let o = origin(window);
    with(|ui| {
        let Some(v) = ui.view.as_ref() else { return };
        if ui.tab != Tab::Dolls || !inside(at(o, 0.0, LIST_TOP, o.list_w + 8.0, ROW_H * o.rows as f32), mouse) || by == 0.0 {
            return;
        }
        let max = shown(v, &ui.query).len().saturating_sub(o.rows);
        ui.top = if by > 0.0 { ui.top.saturating_sub(2) } else { (ui.top + 2).min(max) };
    });
}

pub(crate) fn typed(c: char) {
    with(|ui| {
        if c.is_control() {
            return;
        }
        match ui.field {
            Field::Search if ui.query.chars().count() < 40 => {
                ui.query.extend(c.to_lowercase());
                ui.top = 0;
            }
            Field::Name if ui.name.chars().count() < crate::NICKNAME_MAX => ui.name.push(c),
            _ => {}
        }
    });
}

pub(crate) fn key(name: &str) {
    with(|ui| match name {
        "key.keyboard.backspace" => match ui.field {
            Field::Search => {
                ui.query.pop();
                ui.top = 0;
            }
            Field::Name => {
                ui.name.pop();
            }
        },
        "key.keyboard.tab" => ui.field = if ui.field == Field::Search { Field::Name } else { Field::Search },
        "key.keyboard.enter" | "key.keyboard.keypad.enter" if ui.field == Field::Name => {
            let ids = ticked_ids(ui);
            let text = std::mem::take(&mut ui.name);
            ui.outbox.push(Act { action: Action::Rename, ids, kind: 0, text });
        }
        _ => {}
    });
}

fn panel(d: &mut dyn DrawContext, r: Rect) {
    let [x, y, w, h] = r;
    d.fill([x + 1.0, y, w - 2.0, h], 0xFF00_0000);
    d.fill([x, y + 1.0, w, h - 2.0], 0xFF00_0000);
    d.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], 0xFFFF_FFFF);
    d.fill([x + 3.0, y + 3.0, w - 4.0, h - 4.0], 0xFF55_5555);
    d.fill([x + 3.0, y + 3.0, w - 6.0, h - 6.0], PANEL);
}

pub(crate) fn button(d: &mut dyn DrawContext, r: Rect, text: &str, hover: bool) {
    let [x, y, w, h] = r;
    d.fill(r, 0xFF00_0000);
    d.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], if hover { 0xFFBE_C8FF } else { 0xFFAA_AAAA });
    d.fill([x + 2.0, y + 2.0, w - 3.0, h - 3.0], if hover { 0xFF5A_64A0 } else { 0xFF55_5555 });
    d.fill([x + 2.0, y + 2.0, w - 4.0, h - 4.0], if hover { 0xFF7E_88BF } else { 0xFF6F_6F6F });
    let text = fit(d, text, w - 4.0);
    let tw = d.text_width(&text);
    d.text(&text, [(x + (w - tw) / 2.0).floor(), y + (h - 8.0) / 2.0], if hover { 0xFFFF_FFA0 } else { 0xFFE0_E0E0 }, true);
}

fn slot(d: &mut dyn DrawContext, r: Rect, hover: bool) {
    let [x, y, w, h] = r;
    d.fill([x, y, w, 1.0], 0xFF37_3737);
    d.fill([x, y, 1.0, h], 0xFF37_3737);
    d.fill([x + 1.0, y + h - 1.0, w - 1.0, 1.0], 0xFFFF_FFFF);
    d.fill([x + w - 1.0, y + 1.0, 1.0, h - 1.0], 0xFFFF_FFFF);
    d.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], if hover { 0xFFC5_C5FF } else { 0xFF8B_8B8B });
}

fn field(d: &mut dyn DrawContext, r: Rect, text: &str, hint: &str, focused: bool) {
    d.fill(r, if focused { 0xFFFF_FFFF } else { 0xFFA0_A0A0 });
    d.fill([r[0] + 1.0, r[1] + 1.0, r[2] - 2.0, r[3] - 2.0], 0xFF00_0000);
    let caret = if focused && blink() { "_" } else { "" };
    let mut shown = if text.is_empty() && !focused { hint.to_owned() } else { format!("{text}{caret}") };
    while d.text_width(&shown) > r[2] - 6.0 && !shown.is_empty() {
        shown.remove(0);
    }
    d.text(&shown, [r[0] + 3.0, r[1] + 3.0], if text.is_empty() { 0xFF70_7070 } else { 0xFFE0_E0E0 }, true);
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

fn icon(host: &dyn ClientHost, d: &mut dyn DrawContext, item: &str, at: [f32; 2]) {
    if let Some(key) = mod_api::Identifier::parse(item).ok().and_then(|i| host.item_key(&i)) {
        let _ = d.item(key, at, 16.0);
    }
}

pub(crate) fn draw(host: &dyn ClientHost, d: &mut dyn DrawContext, window: Rect, mouse: [f32; 2]) {
    let Some(Some((v, tab, fld, query, name, top, ticked))) = UI.lock().ok().map(|g| {
        g.as_ref().and_then(|ui| ui.view.clone().map(|v| (v, ui.tab, ui.field, ui.query.clone(), ui.name.clone(), ui.top, ui.ticked.clone())))
    }) else {
        return;
    };
    let o = origin(window);
    let wearing = host.local_player().is_some_and(|p| crate::tend::wearer(p.entity().id()));
    ON_BACK.store(wearing, std::sync::atomic::Ordering::Relaxed);
    PACK_SHOWN.store(wearing && crate::me_with_backpack(host), std::sync::atomic::Ordering::Relaxed);
    d.fill(window, 0x9010_1010);
    for (other, _) in tabs().iter().filter(|(t, _)| *t != tab) {
        let tr = tab_rect(o, *other);
        panel(d, [tr[0], tr[1] + 2.0, tr[2], tr[3]]);
        d.fill([tr[0] + 3.0, tr[1] + 5.0, tr[2] - 6.0, tr[3] - 6.0], 0xFFA0_A0A0);
    }
    panel(d, [o[0], o[1], o.w, o.h]);
    let cr = tab_rect(o, tab);
    panel(d, cr);
    d.fill([cr[0] + 3.0, cr[1] + 3.0, cr[2] - 6.0, cr[3]], PANEL);
    for (t, label) in tabs() {
        let r = tab_rect(o, t);
        let w = d.text_width(label);
        let y = if t == tab { r[1] + 7.0 } else { r[1] + 9.0 };
        d.text(label, [(r[0] + (r[2] - w) / 2.0).floor(), y], if t == tab { LABEL } else { DIM }, false);
    }
    let picked = v.rows.iter().filter(|r| ticked.contains(&r.id)).count();
    let mut tip: Option<Vec<Text>> = None;
    match tab {
        Tab::Pack => {}
        Tab::Dolls => {
            d.text(&format!("Every doll: {}   ticked: {picked}", v.rows.len()), [o[0] + 8.0, o[1] + 10.0], LABEL, false);
            field(d, search_rect(o), &query, "Search name, owner or place", fld == Field::Search);
            let list = shown(&v, &query);
            let top = top.min(list.len().saturating_sub(o.rows));
            for r in 0..o.rows {
                let Some(row) = list.get(top + r) else { break };
                let rr = row_rect(o, r);
                let hover = inside(rr, mouse);
                let on = ticked.contains(&row.id);
                if on {
                    d.fill(rr, 0xFF9C_B4E0);
                } else if hover {
                    d.fill(rr, 0xFFB4_BEE6);
                } else if r % 2 == 1 {
                    d.fill(rr, 0xFFB8_B8B8);
                }
                let bx = [rr[0] + 2.0, rr[1] + 6.0, 8.0, 8.0];
                d.fill(bx, 0xFF37_3737);
                d.fill([bx[0] + 1.0, bx[1] + 1.0, 6.0, 6.0], if on { 0xFF40_C040 } else { 0xFFE0_E0E0 });
                icon(host, d, kind_item(row.kind), [rr[0] + 12.0, rr[1] + 2.0]);
                let top_line = fit(d, &format!("{}  ({})", title(row), row.owner), rr[2] - 32.0);
                d.text(&top_line, [rr[0] + 30.0, rr[1] + 2.0], LABEL, false);
                let mut low = format!("{} · {}", row.doing, row.place);
                if row.ai_off {
                    low.push_str(" · AI off");
                }
                if row.hostile {
                    low.push_str(" · hostile");
                }
                if hover {
                    tip = Some(vec![Text::literal(title(row)), Text::literal(format!("Owner: {}", row.owner)), Text::literal(low.clone())]);
                }
                let low = fit(d, &low, rr[2] - 32.0);
                d.text(&low, [rr[0] + 30.0, rr[1] + 11.0], if row.ai_off || row.hostile { RED } else { DIM }, false);
            }
            scrollbar(d, [o[0] + o.list_w + 3.0, o[1] + LIST_TOP, 4.0, ROW_H * o.rows as f32], top, list.len(), o.rows);
            if list.is_empty() {
                d.text("No dolls found", [o[0] + 12.0, o[1] + LIST_TOP + 4.0], RED, false);
            }
            for (i, (action, label)) in BUTTONS.iter().enumerate() {
                let r = button_rect(o, i);
                let label = if *action == Some(Action::ToBack) && ON_BACK.load(std::sync::atomic::Ordering::Relaxed) { "Off my back" } else { label };
                button(d, r, label, inside(r, mouse));
            }
            let sr = scan_rect(o);
            button(d, sr, "Scan for dolls", inside(sr, mouse));
            field(d, name_rect(o), &name, "A name for one doll", fld == Field::Name);
            let rr = rename_rect(o);
            button(d, rr, "Name the ticked doll", inside(rr, mouse));
        }
        Tab::Change => {
            d.text(&format!("Pick what the {picked} ticked dolls become"), [o[0] + 8.0, o[1] + 10.0], LABEL, false);
            d.text("Base forms only: they grow again with love.", [o[0] + 8.0, o[1] + 22.0], DIM, false);
            for (k, i) in change_kinds().into_iter().enumerate() {
                let doll = &crate::DOLLS[i];
                let r = cell_rect(o, k);
                let hover = inside(r, mouse);
                slot(d, [r[0] - 1.0, r[1] - 1.0, r[2] + 2.0, r[3] + 2.0], hover);
                icon(host, d, doll.item, [r[0] + 2.0, r[1] + 2.0]);
                let short = doll.name.trim_end_matches(" Doll");
                let label = fit(d, short, cell_step(o) - 2.0);
                let w = d.text_width(&label);
                d.text(&label, [(r[0] + (r[2] - w) / 2.0).floor(), r[1] + r[3] + 2.0], if hover { 0xFF20_20A0 } else { DIM }, false);
                if hover {
                    tip = Some(vec![Text::literal(doll.name), Text::literal(format!("Turn {picked} ticked dolls into this"))]);
                }
            }
        }
        Tab::Slots => {}
    }
    if tab == Tab::Slots {
        d.text("Baubles", [o[0] + 8.0, o[1] + 10.0], LABEL, false);
        for i in 0..9 {
            let r = at(o, 12.0 + (i % 3) as f32 * 22.0, 24.0 + (i / 3) as f32 * 22.0, 20.0, 20.0);
            let hover = inside(r, mouse);
            slot(d, r, hover);
            if i == crate::NITORI_BATTERY {
                d.fill([r[0] + 1.0, r[1] + r[3] - 3.0, r[2] - 2.0, 2.0], 0xFF40_C040);
            }
            let item = v.baubles.get(i).filter(|s| !s.is_empty());
            if let Some(item) = item {
                icon(host, d, item, [r[0] + 2.0, r[1] + 2.0]);
            }
            if hover {
                let what = item.map_or_else(|| "Empty".to_owned(), |s| s.rsplit(':').next().unwrap_or(s).replace('_', " "));
                let line = if i == crate::NITORI_BATTERY { format!("{what} (battery slot)") } else { what };
                tip = Some(vec![Text::literal(line)]);
            }
        }
        let filled = v.baubles.iter().filter(|s| !s.is_empty()).count();
        d.text(&format!("{filled} / 9 worn"), [o[0] + 84.0, o[1] + 30.0], DIM, false);
        d.text("Battery: the middle slot", [o[0] + 84.0, o[1] + 42.0], DIM, false);
        d.text("Chips", [o[0] + 8.0, o[1] + 96.0], LABEL, false);
        for i in 0..9 {
            let r = at(o, 12.0 + i as f32 * 22.0, 108.0, 20.0, 20.0);
            let hover = inside(r, mouse);
            slot(d, r, hover);
            let item = v.chips.get(i).filter(|s| !s.is_empty());
            if let Some(item) = item {
                icon(host, d, item, [r[0] + 2.0, r[1] + 2.0]);
            }
            if hover {
                tip = Some(vec![Text::literal(item.map_or_else(|| "Empty".to_owned(), |s| s.rsplit(':').next().unwrap_or(s).replace('_', " ")))]);
            }
        }
        let chips = v.chips.iter().filter(|s| !s.is_empty()).count();
        let note = if chips == 0 { "No chips in".to_owned() } else { format!("{chips} chips in") };
        d.text(&note, [o[0] + 12.0, o[1] + 134.0], if chips == 0 { RED } else { DIM }, false);
        let br = slots_button(o);
        button(d, br, "Change them from your hotbar", inside(br, mouse));
        for (r, label) in [(pack_button(o), "Backpack"), (ender_button(o), "Ender chest")] {
            button(d, r, label, inside(r, mouse));
        }
    }
    let bars = [
        (o.h - 26.0, if v.pe_max > 0 { f32::from(v.pe) / f32::from(v.pe_max) } else { 0.0 }, 0xFF40_70E0, format!("Heart {} / {} PE", v.pe, v.pe_max)),
        (
            o.h - 16.0,
            if v.fe_max > 0 { v.fe as f32 / v.fe_max as f32 } else { 0.0 },
            0xFFE0_3030,
            if v.fe_max > 0 { format!("Battery {} FE", short_fe(v.fe)) } else { "No battery".to_owned() },
        ),
    ];
    for (y, fill, colour, label) in bars {
        let bar = at(o, 8.0, y, 90.0, 8.0);
        d.fill(bar, 0xFF00_0000);
        d.fill([bar[0] + 1.0, bar[1] + 1.0, (bar[2] - 2.0) * fill.clamp(0.0, 1.0), bar[3] - 2.0], colour);
        d.text(&label, [o[0] + 102.0, o[1] + y], LABEL, false);
    }
    let line = format!("{:.0} health", crate::tend::pool(0));
    let w = d.text_width(&line);
    d.text(&line, [o[0] + o.w - 10.0 - w, o[1] + o.h - 26.0], LABEL, false);
    let phantom = if v.phantom { "Out with you" } else { "Hotbar: out" };
    let w = d.text_width(phantom);
    d.text(phantom, [o[0] + o.w - 10.0 - w, o[1] + o.h - 16.0], DIM, false);
    if let Some(lines) = tip {
        let _ = d.gui_tooltip(&lines, mouse);
    }
}

fn change_kinds() -> Vec<usize> {
    (0..crate::DOLLS.len()).filter(|&i| !crate::tend::grown(crate::DOLLS[i].name)).collect()
}

fn short_fe(fe: u32) -> String {
    match fe {
        0..10_000 => fe.to_string(),
        10_000..10_000_000 => format!("{}k", fe / 1000),
        _ => format!("{}M", fe / 1_000_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn her_view_and_acts_cross_the_wire() {
        let v = View {
            rows: vec![Row { id: 7, kind: 3, nickname: "Bob".into(), owner: "Ann".into(), doing: "Patrol".into(), place: "overworld 1 2 3".into(), ai_off: true, hostile: true }],
            pe: 20,
            pe_max: 35,
            phantom: true,
            level: 3,
            fe: 9000,
            fe_max: 10000,
            baubles: vec![String::new(), "kappa_tech:battery".into()],
            chips: vec!["kappa_tech:solar_chip".into()],
        };
        assert_eq!(decode_view(&encode_view(&v)), Some(v));
        let a = Act { action: Action::Change, ids: vec![1, 2, 3], kind: 5, text: "x".into() };
        assert_eq!(decode_act(&encode_act(&a)), Some(a));
        for (i, a) in ACTIONS.iter().enumerate() {
            assert_eq!(*a as usize, i);
        }
    }

    #[test]
    fn the_panel_fits_any_window_and_nothing_overlaps() {
        for (w, h) in [(320.0, 240.0), (427.0, 270.0), (458.0, 321.0), (640.0, 360.0), (1920.0, 1080.0)] {
            let l = origin([0.0, 0.0, w, h]);
            assert!(l[0] >= 0.0 && l[0] + l.w <= w, "{w}x{h}");
            let last = button_rect(l, BUTTONS.len() - 1);
            assert!(last[1] + last[3] <= name_rect(l)[1]);
            assert!(last[0] + last[2] <= l[0] + l.w - 4.0);
            assert!(name_rect(l)[1] + 14.0 <= rename_rect(l)[1]);
            assert!(rename_rect(l)[1] + l.button_h <= l[1] + l.h - 26.0, "{w}x{h}");
            assert!(row_rect(l, l.rows - 1)[1] + ROW_H <= l[1] + l.h - 26.0);
            assert!(l.list_w + 8.0 < last[0] - l[0]);
            let cell = cell_rect(l, GRID - 1);
            assert!(cell[0] + CELL <= l[0] + l.w - 3.0);
        }
        let big = origin([0.0, 0.0, 458.0, 321.0]);
        assert!(big.list_w >= 240.0 && big.button_w >= 84.0 && big.rows >= 10);
    }

    #[test]
    fn the_search_finds_by_owner_and_place() {
        let v = View {
            rows: vec![
                Row { id: 1, kind: 0, owner: "Ann".into(), place: "nether".into(), ..Row::default() },
                Row { id: 2, kind: 0, owner: "Bea".into(), place: "overworld".into(), ..Row::default() },
            ],
            ..View::default()
        };
        assert_eq!(shown(&v, "ann").len(), 1);
        assert_eq!(shown(&v, "overworld").len(), 1);
        assert_eq!(shown(&v, "").len(), 2);
    }
}
