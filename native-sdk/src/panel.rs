//! A doll's own menu, after Touhou Little Maid's: right-click her with an empty hand. Two rows of
//! buttons, then her bauble grid and her row of extension chips, which go in and out here as in
//! any slots. The buttons: her mode (click for the next), her anchor (the nearest of yours in
//! range, or word that there is none), her inventory, her work AI, her experience, her chat level,
//! her love, her own screen (Alice's panel, Yukari's gaps, Joon's trades) and picking her up; under
//! them whether she empties into the chest by her anchor, a quarrying Horai's keep-or-void switch,
//! the doll a storage doll follows and whether it picks up dropped items, and Moscow's ender chest.
//!
//! The screen's slots are the doll's (`doll_menu::open_panel`); a click on a button is caught by the
//! client and sent here (`net::PANEL`), as the slots' own clicks never reach the mod.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use mod_api::{Holder, ServerHost, Tag, Text};

use crate::doll_menu;
use crate::players::{DollPlayerAccess, PlayerView};
use crate::stacks::{DollStack as ItemStack, StackData};
use crate::{DOLL, DollData, Mod, goals};

const MODE: usize = 0;
const ANCHOR: usize = 1;
const INVENTORY: usize = 2;
const WORK: usize = 3;
const XP: usize = 4;
const LOVE: usize = 6;
const OWN: usize = 7;
const PICK_UP: usize = 8;
const DEPOSIT: usize = 9;
const VOID: usize = 10;
const FOLLOW: usize = 11;
const ENDER: usize = 12;
const FILTER: usize = 13;
const COLLECT: usize = 14;
const FORM: usize = 15;
/// The menu's buttons: its first two rows.
const MENU_BUTTONS: usize = 18;

/// The end of the menu's title, by which the client knows it.
pub const TITLE_END: &str = " - Menu";

/// Who has which doll's menu open: player -> (window, doll).
static OPEN: LazyLock<Mutex<HashMap<u128, (i32, u32)>>> = LazyLock::new(Default::default);
/// Menus asked for by a click, opened in the doll's tick: (player, doll).
static PENDING: Mutex<Vec<(u128, u32)>> = Mutex::new(Vec::new());
/// Button clicks the clients sent: (player, button, shift).
static CLICKS: Mutex<Vec<(u128, usize, bool, bool)>> = Mutex::new(Vec::new());

pub(crate) fn ask(player: u128, doll: u32) {
    PENDING.lock().ok().map(|mut p| p.push((player, doll)));
}

pub(crate) fn take_pending() -> Vec<(u128, u32)> {
    PENDING.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default()
}

pub(crate) fn clicked(player: u128, slot: usize, shift: bool, right: bool) {
    if let Ok(mut c) = CLICKS.lock()
        && c.len() < 64
        && slot < doll_menu::BUTTON_SLOTS
    {
        c.push((player, slot, shift, right));
    }
}

pub(crate) fn take_clicks() -> Vec<(u128, usize, bool, bool)> {
    CLICKS.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default()
}

/// The menu `player` has open: its window and doll.
/// Who has doll `doll`'s menu open.
pub(crate) fn viewer(doll: u32) -> Option<u128> {
    OPEN.lock().ok()?.iter().find(|(_, (_, d))| *d == doll).map(|(p, _)| *p)
}

pub(crate) fn open_of(player: u128) -> Option<(i32, u32)> {
    OPEN.lock().ok()?.get(&player).copied()
}

/// `player`'s menu `window` closed.
pub(crate) fn closed(player: u128, window: i32) {
    let Ok(mut open) = OPEN.lock() else { return };
    if let Some((w, doll)) = open.get(&player).copied()
        && w == window
    {
        open.remove(&player);
        if !open.values().any(|(_, d)| *d == doll) {
            doll_menu::forget_buttons(doll);
        }
    }
}

/// Client: the menu's button under the mouse, if `screen` is a doll's menu.
pub(crate) fn button_at(host: &dyn mod_api::ClientHost, screen: &mod_api::ScreenView<'_>) -> Option<usize> {
    if !screen.menu.is_some_and(|m| m.starts_with("alice_dolls_native:inventory_")) {
        return None;
    }
    let title = screen.title.and_then(|t| host.text_string(t).ok())?;
    let count = if title.ends_with(TITLE_END) {
        MENU_BUTTONS
    } else if title.ends_with(crate::filter::TITLE_END) {
        doll_menu::BUTTON_SLOTS
    } else {
        return None;
    };
    let [mx, my] = screen.mouse;
    (0..count).find(|i| {
        let x = screen.rect[0] + 8.0 + 18.0 * (i % 9) as f32;
        let y = screen.rect[1] + 18.0 + 18.0 * (i / 9) as f32;
        (x..x + 16.0).contains(&mx) && (y..y + 16.0).contains(&my)
    })
}

fn named(item: &str, text: &str) -> Option<ItemStack> {
    let mut s = ItemStack::new(item, 1);
    s.extra = Some(Box::new(StackData { custom_name: Some(Tag::String(text.into())), ..StackData::default() }));
    Some(s)
}

fn mode_icon(mode: u8) -> &'static str {
    match mode {
        goals::STANDBY => "minecraft:clock",
        goals::PATROL => "minecraft:compass",
        goals::FOLLOW => "minecraft:lead",
        goals::RIDE => "minecraft:saddle",
        _ => "minecraft:nether_star",
    }
}

fn place(p: [i32; 3]) -> String {
    format!("{} {} {}", p[0], p[1], p[2])
}

/// Where doll `id` is, and in which dimension.
fn where_is(host: &dyn ServerHost, id: u32) -> Option<(String, [f64; 3])> {
    let entity = host.entity(id)?;
    Some((entity.level(host)?.dimension_id().to_owned(), entity.position(host)?))
}

fn is_storage(name: &str) -> bool {
    name == goals::RUSSIA || name == goals::MOSCOW
}

fn buttons(host: &dyn ServerHost, id: u32, data: &DollData) -> Vec<Option<ItemStack>> {
    let doll = crate::doll_of(host, id);
    let name = doll.map_or("Doll", |d| d.name);
    let mut row = vec![named("minecraft:gray_stained_glass_pane", " "); MENU_BUTTONS];
    if !crate::follow_only(name) {
        row[MODE] = named(mode_icon(data.mode), &format!("{} (click: next)", crate::mode_name(data.mode)));
    }
    let nearest = where_is(host, id).and_then(|(dim, at)| crate::nearest_anchor(&dim, data.owner, at));
    let anchor = match (data.anchor, nearest) {
        (Some(now), Some(near)) if now == near => format!("Anchored at {}", place(now)),
        (_, Some(near)) => format!("Anchor: click to anchor her at {}", place(near)),
        (Some(now), None) => format!("Anchored at {}; no anchor of yours in range now", place(now)),
        (None, None) => "Anchor: no doll anchor of yours in range".to_owned(),
    };
    row[ANCHOR] = named(if nearest.is_some() { crate::ANCHOR } else { "minecraft:barrier" }, &anchor);
    row[INVENTORY] = named("minecraft:chest", "Inventory");
    row[WORK] = named(
        if data.enabled { "minecraft:redstone_torch" } else { "minecraft:lever" },
        if data.enabled { "Work AI: ON (click to turn off)" } else { "Work AI: OFF (click to turn on)" },
    );
    row[XP] = named(
        "minecraft:experience_bottle",
        &if data.xp > 0 { format!("Experience: {} points (click to take)", data.xp) } else { "Experience: none".to_owned() },
    );
    let (level, into, need) = crate::favour_level(data.favour);
    row[LOVE] = named("minecraft:poppy", &format!("Love level {level} ({into}/{need})"));
    match name {
        goals::ALICE => row[OWN] = named("minecraft:string", "Your other dolls"),
        goals::YUKARI => row[OWN] = named("minecraft:ender_pearl", "Gaps: the travel screen"),
        goals::JOON => row[OWN] = named("minecraft:emerald", "Her trades"),
        goals::SATORI => row[OWN] = named("minecraft:spyglass", "Her search: structures, biomes and players"),
        _ => {}
    }
    let earlier = crate::earlier_forms(name);
    if crate::wears_pacifier(data) && !earlier.is_empty() {
        let shown = crate::pacified_form(name, data).unwrap_or(name);
        let icon = crate::doll_named(shown).map_or(crate::ANCHOR, |d| d.item);
        row[FORM] = named(icon, &format!("Age Regression Bauble: looks like {shown} (click: next form)"));
    }
    row[PICK_UP] = named(doll.map_or(crate::ANCHOR, |d| d.item), &format!("Pick up {name}"));
    row[DEPOSIT] = if data.no_deposit {
        named("minecraft:barrel", "Keeps what she carries: click to empty it into the chest by her anchor")
    } else {
        named("minecraft:hopper", "Empties into the chest by her anchor: click to keep it all")
    };
    if crate::has_rock_switch(name) {
        row[VOID] = if data.keep_rock {
            named("minecraft:cobblestone", "Keeping stone and earth: click to void it")
        } else {
            named("minecraft:lava_bucket", "Voiding stone and earth: click to keep it")
        };
    }
    if is_storage(name) {
        let following = (data.bound != 0)
            .then(|| crate::doll_by_uuid(data.bound))
            .flatten()
            .and_then(|other| crate::doll_of(host, other))
            .map(|d| d.name);
        let text = match following {
            Some(other) => format!("Following {other} (click: your next doll; shift-click: you again)"),
            None => "Following you (click: follow one of your dolls)".to_owned(),
        };
        row[FOLLOW] = named("minecraft:lead", &text);
        row[COLLECT] = if data.no_collect {
            named("minecraft:minecart", "Leaves dropped items: click to pick them up")
        } else {
            named("minecraft:hopper_minecart", "Picks up dropped items: click to leave them")
        };
    }
    if name == goals::MOSCOW {
        row[ENDER] = named("minecraft:ender_chest", "Your ender chest");
    }
    if name != goals::JOON {
        let set = data.filter.iter().flatten().count();
        let kind = if data.whitelist { "whitelist" } else { "blacklist" };
        row[FILTER] = named("minecraft:cauldron", &format!("Void filter: {set} items, {kind} (click to open)"));
    }
    row
}

fn view(host: &dyn ServerHost, player: u128) -> Option<PlayerView> {
    host.server_players().into_iter().find(|p| p.uuid == player)
}

impl Mod {
    pub(crate) fn open_panel(&self, host: &mut dyn ServerHost, player: u128, id: u32) {
        let holder = Holder::Entity(id);
        let Ok(data) = DOLL.get(host, holder) else { return };
        if data.owner != player {
            return;
        }
        let name = crate::doll_of(host, id).map_or("Doll", |d| d.name);
        doll_menu::set_buttons(id, buttons(host, id, &data));
        // Her name, if she has one, is in the title: the client's name box starts from it.
        let title = Text::literal(format!("{}{TITLE_END}", crate::titled(name, &data.nickname)));
        let Some(window) = doll_menu::open_panel(host, player, id, title, false) else { return };
        OPEN.lock().ok().map(|mut o| o.insert(player, (window, id)));
    }

    pub(crate) fn panel_clicked(&self, host: &mut dyn ServerHost, player: u128, window: i32, id: u32, slot: usize, shift: bool) {
        if slot >= MENU_BUTTONS {
            return;
        }
        let holder = Holder::Entity(id);
        let close = |host: &mut dyn ServerHost| {
            OPEN.lock().ok().map(|mut o| o.remove(&player));
            host.close_menu(player);
        };
        if host.entity(id).is_none() || !DOLL.has(host, holder).unwrap_or(false) {
            close(host);
            return;
        }
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        if data.owner != player {
            return;
        }
        let Some(p) = view(host, player) else { return };
        let name = crate::doll_of(host, id).map_or("Doll", |d| d.name);
        match slot {
            MODE if !crate::follow_only(name) => {
                data.mode = crate::next_mode_of(goals::acts_as(id).unwrap_or(name), data.mode);
                if data.mode == goals::PATROL
                    && let Some((dim, at)) = where_is(host, id)
                {
                    data.anchor = crate::nearest_anchor(&dim, player, at);
                    if data.anchor.is_some() {
                        crate::say(host, id, &data, 2, "Anchored");
                    }
                }
                crate::say(host, id, &data, 1, crate::mode_name(data.mode));
                crate::click(host, id);
            }
            ANCHOR => match where_is(host, id).and_then(|(dim, at)| crate::nearest_anchor(&dim, player, at)) {
                Some(at) => {
                    data.anchor = Some(at);
                    crate::say(host, id, &data, 1, &format!("Anchored at {}", place(at)));
                    crate::click(host, id);
                }
                None => host.action_bar(player, Text::literal(format!("{name} : there is no doll anchor of yours in range"))),
            },
            INVENTORY => {
                close(host);
                crate::PENDING.lock().ok().map(|mut q| q.push((player, id)));
                return;
            }
            WORK => {
                data.enabled = !data.enabled;
                crate::say(host, id, &data, 1, if data.enabled { "Work AI ON" } else { "Work AI OFF" });
                crate::click(host, id);
            }
            XP if data.xp > 0 => {
                let xp = std::mem::take(&mut data.xp);
                host.give_experience(player, xp);
                crate::say(host, id, &data, 1, &format!("Here are {xp} experience points"));
            }
            OWN if name == goals::ALICE => {
                close(host);
                crate::PENDING_ALICE.lock().ok().map(|mut q| q.push((player, id)));
                return;
            }
            FORM if crate::wears_pacifier(&data) && !crate::earlier_forms(name).is_empty() => {
                let forms: Vec<&str> = std::iter::once("").chain(crate::earlier_forms(name)).collect();
                let now = forms.iter().position(|f| *f == data.form).unwrap_or(0);
                data.form = forms[(now + 1) % forms.len()].to_owned();
                let shown = if data.form.is_empty() { name } else { data.form.as_str() };
                crate::say(host, id, &data, 1, &format!("Now I look like {shown}"));
                crate::click(host, id);
            }
            OWN if name == goals::SATORI => {
                close(host);
                crate::satori::used(player);
                return;
            }
            OWN if name == goals::YUKARI => {
                close(host);
                // Yukari Gaps opens its travel screen from her when the client asks it to.
                crate::send_doll_packet(host, player, crate::net::GAPS, &id.to_le_bytes());
                return;
            }
            OWN if name == goals::JOON => {
                close(host);
                crate::joon_play::PENDING_JOON.lock().ok().map(|mut q| q.push((player, id, crate::joon_play::View::Edit)));
                return;
            }
            PICK_UP => {
                close(host);
                self.pick_up(host, id, &data, &p);
                return;
            }
            DEPOSIT => {
                data.no_deposit = !data.no_deposit;
                crate::say(host, id, &data, 1, if data.no_deposit { "I'll keep what I carry" } else { "I'll empty into the chest by my anchor" });
                crate::click(host, id);
            }
            COLLECT if is_storage(name) => {
                data.no_collect = !data.no_collect;
                crate::say(host, id, &data, 1, if data.no_collect { "I'll leave what's dropped" } else { "I'll pick up what's dropped" });
                crate::click(host, id);
            }
            VOID if crate::has_rock_switch(name) => {
                data.keep_rock = !data.keep_rock;
                goals::set_keep_rock(id, data.keep_rock);
                crate::say(host, id, &data, 1, if data.keep_rock { "Keeping stone and earth" } else { "Voiding stone and earth" });
                crate::click(host, id);
            }
            FOLLOW if is_storage(name) => {
                if shift {
                    data.bound = 0;
                    goals::set_bound(id, None);
                    crate::say(host, id, &data, 1, "Unbound: back to looking after you");
                    crate::click(host, id);
                } else {
                    self.next_bound(host, id, &mut data, &p);
                }
            }
            ENDER if name == goals::MOSCOW => {
                close(host);
                let _ = DOLL.set(host, holder, data);
                self.at_doll(host, id, crate::ORDER_WAIT, Box::new(move |m: &Mod, host: &mut dyn ServerHost| m.open_ender(host, player, id)));
                return;
            }
            FILTER if name != goals::JOON => {
                OPEN.lock().ok().map(|mut o| o.remove(&player));
                self.open_filter(host, player, id);
                return;
            }
            _ => return,
        }
        crate::tell_state(id, &data);
        doll_menu::set_buttons(id, buttons(host, id, &data));
        let _ = DOLL.set(host, holder, data);
        doll_menu::refresh_panel(host, player, id, window, false);
        crate::player_sound(host, &p.dimension, "minecraft:ui.button.click", p.position, 0.4, 1.2);
    }
}

/// Client: a doll's menu and her void filter in Touhou Little Maid's look (the GUI Kit's
/// `little_maid` style), drawn over Horizon's plain panel before the slots' items: the maid
/// screen's panel, its button frame round each of the menu's buttons, and its slots.
pub(crate) fn draw_maid(host: &dyn mod_api::ClientHost, draw: &mut dyn mod_api::DrawContext, screen: &mod_api::ScreenView<'_>) {
    let Some(rows) = screen.menu.and_then(|m| m.strip_prefix("alice_dolls_native:inventory_")).and_then(|r| r.parse::<usize>().ok()) else {
        return;
    };
    let Some(title) = screen.title.and_then(|t| host.text_string(t).ok()) else { return };
    let buttons = if title.ends_with(TITLE_END) {
        MENU_BUTTONS
    } else if title.ends_with(crate::filter::TITLE_END) {
        doll_menu::BUTTON_SLOTS
    } else {
        return;
    };
    let [x, y, w, h] = screen.rect;
    let mut gui = crate::gui_kit::Gui::new(draw, [x, y]).with_style(crate::gui_kit::LITTLE_MAID);
    gui.panel(w, h);
    for i in 0..rows * 9 {
        let (sx, sy) = (8.0 + 18.0 * (i % 9) as f32, 18.0 + 18.0 * (i / 9) as f32);
        if i < buttons {
            gui.button(sx, sy, false);
        } else {
            gui.slot(crate::gui_kit::Slot::Normal, sx, sy);
        }
    }
    gui.inventory_slots(8.0, 31.0 + 18.0 * rows as f32);
    // The menu's last row is its chip slots: a chip's outline in each, drawn under what is in
    // them, so it shows in the empty ones, as the armour slots have theirs.
    if buttons == MENU_BUTTONS && title.starts_with(goals::NITORI) {
        let fe = crate::client_nitori_fe();
        crate::nitori_power(draw, screen.rect, screen.mouse, Some(MENU_BUTTONS + goals::bauble_slot_cell(crate::NITORI_BATTERY)), fe);
    }
    if buttons == MENU_BUTTONS {
        for i in chip_slots(rows) {
            let (sx, sy) = (x + 8.0 + 18.0 * (i % 9) as f32, y + 18.0 + 18.0 * (i / 9) as f32);
            draw.sprite(CHIP_OUTLINE, [0.0, 0.0, 16.0, 16.0], [sx, sy, 16.0, 16.0], None);
        }
    }
}

const CHIP_OUTLINE: &str = "alice_dolls_native:gui/extension_slot";

/// The menu's chip slots, by screen slot: its last row, under the buttons and the bauble grid.
fn chip_slots(rows: usize) -> std::ops::Range<usize> {
    rows.saturating_sub(1) * 9..rows * 9
}
