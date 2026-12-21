//! A doll's own menu, after Touhou Little Maid's: right-click her with an empty hand. One row of
//! buttons: her mode (click for the next), her anchor (the nearest of yours in range, or none),
//! her inventory, her baubles, her work AI, her experience, her chat level, her love (Alice: your
//! other dolls), and picking her up. Under them: whether she empties into the chest by her anchor,
//! and (a Diamond or Netherite Horai) whether she voids the stone and earth she digs.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use mod_api::{Holder, ServerHost, Tag, Text};

use crate::players::{DollPlayerAccess, PlayerView};
use crate::stacks::{DollStack as ItemStack, StackData};
use crate::{DOLL, DollData, Mod, goals};

const MODE: usize = 0;
const ANCHOR: usize = 1;
const INVENTORY: usize = 2;
const BAUBLES: usize = 3;
const WORK: usize = 4;
const XP: usize = 5;
const CHAT: usize = 6;
const LOVE: usize = 7;
const PICK_UP: usize = 8;
const DEPOSIT: usize = 11;
const VOID: usize = 15;

/// Who has which doll's menu open, and its window.
static OPEN: LazyLock<Mutex<HashMap<u128, (i32, u32)>>> = LazyLock::new(Default::default);
/// Menus asked for by a click, opened next tick: (player, doll).
pub(crate) static PENDING: Mutex<Vec<(u128, u32)>> = Mutex::new(Vec::new());

pub(crate) fn ask(player: u128, doll: u32) {
    PENDING.lock().ok().map(|mut p| p.push((player, doll)));
}

pub(crate) fn take_pending() -> Vec<(u128, u32)> {
    PENDING.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default()
}

/// The doll whose menu `player` has open in `window`.
pub(crate) fn open_in(player: u128, window: i32) -> Option<u32> {
    OPEN.lock().ok()?.get(&player).filter(|(w, _)| *w == window).map(|(_, id)| *id)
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

fn items(host: &dyn ServerHost, id: u32, data: &DollData) -> Vec<Option<ItemStack>> {
    let doll = crate::doll_of(host, id);
    let name = doll.map_or("Doll", |d| d.name);
    let mut row = vec![None; 18];
    let mode = if name == goals::YUKARI { "Follow mode (her only one)" } else { crate::mode_name(data.mode) };
    row[MODE] = named(mode_icon(data.mode), &format!("Mode: {mode} (click: next)"));
    let nearest = where_is(host, id).and_then(|(dim, at)| crate::nearest_anchor(&dim, data.owner, at));
    let anchor = match (data.anchor, nearest) {
        (Some(now), Some(near)) if now == near => format!("Anchored at {}", place(now)),
        (_, Some(near)) => format!("Anchor: click to anchor her at {}", place(near)),
        (Some(now), None) => format!("Anchored at {}; no anchor of yours in range now", place(now)),
        (None, None) => "Anchor: no doll anchor of yours in range".to_owned(),
    };
    row[ANCHOR] = named(if nearest.is_some() { crate::ANCHOR } else { "minecraft:barrier" }, &anchor);
    row[INVENTORY] = named("minecraft:chest", "Inventory");
    row[BAUBLES] = named("alice_dolls:item_magnet_bauble", "Baubles");
    row[WORK] = named(
        if data.enabled { "minecraft:redstone_torch" } else { "minecraft:lever" },
        if data.enabled { "Work AI: ON (click to turn off)" } else { "Work AI: OFF (click to turn on)" },
    );
    row[XP] = named(
        "minecraft:experience_bottle",
        &if data.xp > 0 { format!("Experience: {} points (click to take)", data.xp) } else { "Experience: none".to_owned() },
    );
    row[CHAT] = named("minecraft:book", &format!("Chat level: {} (click: next)", data.chat_level));
    let (level, into, need) = crate::favour_level(data.favour);
    row[LOVE] = if name == goals::ALICE {
        named("minecraft:string", "Your other dolls")
    } else {
        named("minecraft:poppy", &format!("Love level {level} ({into}/{need})"))
    };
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
        let row = items(host, id, &data);
        let Some(window) = host.open_doll_view(player, 2, Text::literal(name), row) else { return };
        OPEN.lock().ok().map(|mut o| o.insert(player, (window, id)));
    }

    pub(crate) fn panel_clicked(&self, host: &mut dyn ServerHost, player: u128, id: u32, slot: i32) {
        let Ok(slot) = usize::try_from(slot) else { return };
        if slot >= 18 {
            return;
        }
        let holder = Holder::Entity(id);
        if host.entity(id).is_none() || !DOLL.has(host, holder).unwrap_or(false) {
            OPEN.lock().ok().map(|mut o| o.remove(&player));
            host.close_menu(player);
            return;
        }
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        if data.owner != player {
            return;
        }
        let Some(p) = view(host, player) else { return };
        let name = crate::doll_of(host, id).map_or("Doll", |d| d.name);
        let close = |host: &mut dyn ServerHost| {
            OPEN.lock().ok().map(|mut o| o.remove(&player));
            host.close_menu(player);
        };
        match slot {
            MODE if name != goals::YUKARI => {
                data.mode = crate::next_mode_of(name, data.mode);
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
            ANCHOR => {
                let nearest = where_is(host, id).and_then(|(dim, at)| crate::nearest_anchor(&dim, player, at));
                match nearest {
                    Some(at) => {
                        data.anchor = Some(at);
                        crate::say(host, id, &data, 1, &format!("Anchored at {}", place(at)));
                        crate::click(host, id);
                    }
                    None => host.action_bar(player, Text::literal(format!("{name} : there is no doll anchor of yours in range"))),
                }
            }
            INVENTORY => {
                close(host);
                crate::PENDING.lock().ok().map(|mut q| q.push((player, id)));
                return;
            }
            BAUBLES => {
                close(host);
                crate::PENDING_BAUBLES.lock().ok().map(|mut q| q.push((player, id)));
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
            CHAT => {
                data.chat_level = (data.chat_level + 1) % 4;
                crate::click(host, id);
            }
            LOVE if name == goals::ALICE => {
                close(host);
                crate::PENDING_ALICE.lock().ok().map(|mut q| q.push(player));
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
            VOID if crate::has_rock_switch(name) => {
                data.keep_rock = !data.keep_rock;
                goals::set_keep_rock(id, data.keep_rock);
                crate::say(host, id, &data, 1, if data.keep_rock { "Keeping stone and earth" } else { "Voiding stone and earth" });
                crate::click(host, id);
            }
            _ => return,
        }
        crate::tell_state(id, &data);
        let row = items(host, id, &data);
        let _ = DOLL.set(host, holder, data);
        host.update_doll_view(player, row);
        crate::player_sound(host, &p.dimension, "minecraft:ui.button.click", p.position, 0.4, 1.2);
    }
}
