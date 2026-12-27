//! Becoming Nitori with the Remote Controller: her owner steps into her, as into a worn doll. The
//! player is moved to where she stood, made her size and drawn as her, and plays her with their own
//! body, so nothing lags behind a screen's guess. Their own hotbar and off hand go into free slots of
//! their inventory and her row's blocks take the hotbar: she builds only, so the inventory screen,
//! attack, drop, swap and pick block do nothing. She flies on her FE (her PE first). A mannequin of
//! the player stands where they left: hits on it reach the player. Tab, the Controller let go, her
//! power or her body lost, or leaving the game, puts everything back.
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use mod_api::{ClientHost, Compound, ServerHost, Tag, Text};

use crate::stacks::DollStack;
use crate::players::DollPlayerAccess;
use crate::{goals, net, remote};

/// A doll's size, as the player in her.
const SCALE: f64 = 0.5;
/// Inventory slots: the hotbar, the main rows, the off hand.
const HOTBAR: u32 = 9;
const MAIN: std::ops::Range<u32> = 9..36;
const OFF_HAND: u32 = 40;
/// FE a point of harm costs her, when the player in her is hit.
const HIT_FE: f32 = 40.0;
/// How often her row and the clients' view are brought up to date, in ticks.
const SYNC: u64 = 5;
const BODY_TAG: &str = "alice_dolls_native.body";

struct Session {
    doll: u32,
    body: Option<u32>,
    dimension: String,
    home: [f64; 3],
    look: [f32; 2],
    /// Where each of the player's own stacks went: (moved to, came from).
    moved: Vec<(u32, u32)>,
    /// Hotbar slots filled from her row: (hotbar slot, row slot).
    #[allow(dead_code)]
    from_row: Vec<(u32, usize)>,
    flying: bool,
}

static SESSIONS: LazyLock<Mutex<HashMap<u128, Session>>> = LazyLock::new(Default::default);
/// For the damage hook, which has no server host: entity ids of players in her, bodies, hidden dolls.
static IN_HER: LazyLock<Mutex<HashMap<u32, u128>>> = LazyLock::new(Default::default);
static BODIES: LazyLock<Mutex<HashMap<u32, u128>>> = LazyLock::new(Default::default);
static HIDDEN: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);
/// Harm a body took, passed on to its player in the server tick: (player, kind, amount, causing).
static OWED: LazyLock<Mutex<Vec<(u128, String, f32, i32)>>> = LazyLock::new(Default::default);
/// Harm the player in her took, paid from her FE.
static TAKEN: LazyLock<Mutex<Vec<(u128, f32)>>> = LazyLock::new(Default::default);
static TICKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn bar(host: &mut dyn ServerHost, player: u128, line: impl Into<String>) {
    if let Some(p) = host.player(player) {
        let _ = p.action_bar(host, Text::literal(line.into()));
    }
}

pub(crate) fn active(player: u128) -> bool {
    SESSIONS.lock().is_ok_and(|s| s.contains_key(&player))
}

pub(crate) fn hidden_doll(id: u32) -> bool {
    HIDDEN.lock().is_ok_and(|h| h.contains(&id))
}

fn plain_block(host: &dyn ServerHost, s: &DollStack) -> bool {
    s.count > 0 && crate::same_kind(s, &DollStack::new(s.item.clone(), 1)) && host.block_state_id(&s.item).is_some()
}

/// The player's body: their profile, which the game dresses as their Lunatic character (the
/// `corpse` tag is how it knows to), named as that character when Lunatic says who they are.
fn body_nbt(name: &str, uuid: u128, shown: &str) -> Compound {
    let id: Vec<i32> = (0..4).map(|i| (uuid >> (96 - 32 * i)) as u32 as i32).collect();
    let profile: Compound = [("name".into(), Tag::String(name.into())), ("id".into(), Tag::IntArray(id))].into();
    [
        ("profile".into(), Tag::Compound(profile)),
        ("immovable".into(), Tag::Byte(1)),
        ("hide_description".into(), Tag::Byte(1)),
        ("CustomName".into(), Tag::String(shown.into())),
        ("CustomNameVisible".into(), Tag::Byte(1)),
        ("PersistenceRequired".into(), Tag::Byte(1)),
        ("Tags".into(), Tag::List(vec![Tag::String(BODY_TAG.into()), Tag::String("corpse".into())])),
    ]
    .into()
}

/// The Lunatic character a player is, by the tag Lunatic gives them: its name, spaces as `_`.
const CHARACTER_TAG: &str = "lunatic.character.";

fn character_name(tags: &[String]) -> Option<String> {
    tags.iter().find_map(|t| t.strip_prefix(CHARACTER_TAG)).map(|n| n.replace('_', " ")).filter(|n| !n.is_empty())
}

/// How far below the player in her Nitori is kept, out of the way of their clicks.
const UNDER: f64 = 3.0;

/// Where a mob going for `target` goes instead: the body of the player in Nitori, if `target` is
/// that player or Nitori herself.
pub(crate) fn body_instead(target: u32) -> Option<u32> {
    let player = IN_HER.lock().ok().and_then(|m| m.get(&target).copied());
    let sessions = SESSIONS.lock().ok()?;
    match player {
        Some(p) => sessions.get(&p).and_then(|s| s.body),
        None => sessions.values().find(|s| s.doll == target).and_then(|s| s.body),
    }
}

/// The inventory key, from the player in her: her menu opens.
pub(crate) fn menu_asked(player: u128) -> bool {
    let Some(doll) = SESSIONS.lock().ok().and_then(|s| s.get(&player).map(|s| s.doll)) else { return false };
    crate::panel::ask(player, doll);
    true
}

/// `player` steps into `doll` (checked by the remote: Nitori, theirs, a Receiver, near).
pub(crate) fn start(host: &mut dyn ServerHost, player: u128, doll: u32) {
    if active(player) {
        return;
    }
    if crate::tend::worn_by(player) {
        return bar(host, player, "Take off the doll on your back first");
    }
    let Some(p) = host.player(player) else { return };
    let entity = p.entity();
    let (Some(level), Some(home), Some(look)) = (entity.level(host), entity.position(host), entity.rotation(host)) else { return };
    let dimension = level.dimension_id().to_owned();
    let (Some(her), Some(row)) = (host.entity(doll), goals::inventory(doll)) else { return bar(host, player, "Out of signal") };
    let (Some(at), her_look) = (her.position(host), her.rotation(host)) else { return };
    let slots = p.inventory_slots(host).unwrap_or_default();
    let filled = |n: u32| slots.iter().any(|(k, s)| *k == n && s.count() > 0);
    let mine: Vec<u32> = (0..HOTBAR).chain([OFF_HAND]).filter(|n| filled(*n)).collect();
    let free: Vec<u32> = MAIN.filter(|n| !filled(*n)).collect();
    if free.len() < mine.len() {
        return bar(host, player, format!("Make room: {} free inventory slots needed", mine.len()));
    }
    // The player's own stacks out of the way, into free rows.
    let mut moved = Vec::new();
    for (from, to) in mine.iter().zip(free.iter()) {
        let Some(stack) = slots.iter().find(|(k, _)| k == from).map(|(_, s)| s.clone()) else { continue };
        if p.set_inventory_slot(host, *to, Some(stack)).is_ok() {
            let _ = p.set_inventory_slot(host, *from, None);
            moved.push((*to, *from));
        }
    }
    // Her row's blocks into the hotbar; what isn't a plain block stays with her.
    let mut from_row = Vec::new();
    for (i, s) in row.iter().enumerate().take(HOTBAR as usize) {
        let Some(s) = s.as_ref().filter(|s| plain_block(host, s)) else { continue };
        let Some(game) = s.to_game(host) else { continue };
        if p.set_inventory_slot(host, i as u32, Some(game)).is_ok() {
            from_row.push((i as u32, i));
        }
    }
    goals::edit_inventory(doll, |r| {
        for (_, i) in &from_row {
            if let Some(s) = r.get_mut(*i) {
                *s = None;
            }
        }
    });
    let name = p.name(host).unwrap_or_default();
    let shown = character_name(&entity.tags(host).unwrap_or_default()).unwrap_or_else(|| name.clone());
    let worn: Vec<(mod_api::EquipmentSlot, mod_api::ItemStack)> = host
        .living(entity)
        .map(|l| {
            [mod_api::EquipmentSlot::Head, mod_api::EquipmentSlot::Chest, mod_api::EquipmentSlot::Legs, mod_api::EquipmentSlot::Feet]
                .into_iter()
                .filter_map(|slot| l.equipment(host, slot).filter(|s| s.count() > 0).map(|s| (slot, s)))
                .collect()
        })
        .unwrap_or_default();
    let body = host.summon(&dimension, "minecraft:mannequin", home, body_nbt(&name, player, &shown));
    // Their armour, worn by the body too, to be seen: the player keeps their own.
    if let Some(b) = body.and_then(|b| host.entity(b)).and_then(|e| host.living(e)) {
        for (slot, stack) in worn {
            let _ = b.set_equipment(host, slot, Some(stack));
        }
    }
    goals::set_drive(doll, Some(goals::Drive::default()));
    HIDDEN.lock().ok().map(|mut h| h.insert(doll));
    IN_HER.lock().ok().map(|mut m| m.insert(entity.id(), player));
    if let Some(b) = body {
        BODIES.lock().ok().map(|mut m| m.insert(b, player));
    }
    if let Some(l) = host.living(entity) {
        let _ = l.set_attribute_base(host, "minecraft:scale", SCALE);
    }
    let _ = entity.teleport_to_level(host, &dimension, at, her_look.or(Some(look)));
    SESSIONS.lock().ok().map(|mut s| s.insert(player, Session { doll, body, dimension, home, look, moved, from_row, flying: false }));
    bar(host, player, "You are Nitori: build from her blocks, jump twice to fly, Tab to step out");
}

/// From the client: Tab.
pub(crate) fn leave_asked(host: &mut dyn ServerHost, player: u128) -> bool {
    if !active(player) {
        return false;
    }
    end(host, player, "Stepped out of Nitori");
    true
}

/// Everything put back.
pub(crate) fn end(host: &mut dyn ServerHost, player: u128, why: &str) {
    let Some(s) = SESSIONS.lock().ok().and_then(|mut all| all.remove(&player)) else { return };
    HIDDEN.lock().ok().map(|mut h| h.remove(&s.doll));
    if let Some(b) = s.body {
        BODIES.lock().ok().map(|mut m| m.remove(&b));
    }
    let Some(p) = host.player(player) else { return };
    let entity = p.entity();
    IN_HER.lock().ok().map(|mut m| m.remove(&entity.id()));
    let here = entity.position(host);
    let slots = p.inventory_slots(host).unwrap_or_default();
    // The hotbar goes back to her row; what doesn't fit her, to the player's inventory.
    let mut leftovers = Vec::new();
    let mut back: Vec<(usize, DollStack)> = Vec::new();
    for n in 0..HOTBAR {
        let Some(stack) = slots.iter().find(|(k, s)| *k == n && s.count() > 0).map(|(_, s)| s.clone()) else { continue };
        let _ = p.set_inventory_slot(host, n, None);
        match DollStack::from_game(host, &stack) {
            Some(d) => back.push((n as usize, d)),
            None => leftovers.push(stack),
        }
    }
    let kept = goals::edit_inventory(s.doll, |r| {
        let mut over = Vec::new();
        for (i, d) in back.drain(..) {
            match r.get_mut(i) {
                Some(slot) if slot.is_none() => *slot = Some(d),
                Some(Some(had)) if crate::same_kind(had, &d) => had.count += d.count,
                _ => match r.iter_mut().find(|x| x.is_none()) {
                    Some(empty) => *empty = Some(d),
                    None => over.push(d),
                },
            }
        }
        over
    });
    let over: Vec<DollStack> = match kept {
        Some(over) => over,
        None => back.into_iter().map(|(_, d)| d).collect(),
    };
    leftovers.extend(over.iter().filter_map(|d| d.to_game(host)));
    // The player's own stacks home again.
    let slots = p.inventory_slots(host).unwrap_or_default();
    for (to, from) in &s.moved {
        let Some(stack) = slots.iter().find(|(k, _)| k == to).map(|(_, st)| st.clone()) else { continue };
        if p.set_inventory_slot(host, *from, Some(stack)).is_ok() {
            let _ = p.set_inventory_slot(host, *to, None);
        }
    }
    for stack in leftovers {
        let slots = p.inventory_slots(host).unwrap_or_default();
        let free = MAIN.chain(0..HOTBAR).find(|n| !slots.iter().any(|(k, st)| k == n && st.count() > 0));
        match free {
            Some(n) => {
                let _ = p.set_inventory_slot(host, n, Some(stack));
            }
            None => {
                if let Some(at) = here {
                    let _ = host.summon(&s.dimension, "minecraft:item", at, [("Item".into(), Tag::Compound(stack.to_nbt(host).unwrap_or_default()))].into());
                }
            }
        }
    }
    if let Some(l) = host.living(entity) {
        let _ = l.set_attribute_base(host, "minecraft:scale", 1.0);
    }
    if s.flying || p.abilities(host).is_some_and(|a| a.flying) {
        let creative = matches!(p.game_mode(host), Some(mod_api::GameMode::Creative | mod_api::GameMode::Spectator));
        if let Some(mut a) = p.abilities(host) {
            a.flying = creative && a.flying;
            a.may_fly = creative;
            let _ = p.set_abilities(host, a);
        }
    }
    // She stays where the player let her go; the player goes home, to their body.
    if let (Some(her), Some(at)) = (host.entity(s.doll), here) {
        let look = entity.rotation(host);
        let _ = her.teleport_to_level(host, &s.dimension, at, look);
    }
    goals::set_drive(s.doll, None);
    let home = s.body.and_then(|b| host.entity(b)).and_then(|b| b.position(host)).unwrap_or(s.home);
    let _ = entity.teleport_to_level(host, &s.dimension, home, Some(s.look));
    if let Some(b) = s.body.and_then(|b| host.entity(b)) {
        b.remove(host, mod_api::RemovalReason::Discarded);
    }
    bar(host, player, why);
}

/// From the damage hook: whether the hit is to be dropped (the body's goes to its player, the
/// player in her pays hers from her FE, the hidden doll takes none).
pub(crate) fn damage(entity: i32, kind: &str, amount: f32, causing: i32) -> bool {
    let Ok(id) = u32::try_from(entity) else { return false };
    if hidden_doll(id) {
        return true;
    }
    if let Some(player) = BODIES.lock().ok().and_then(|b| b.get(&id).copied()) {
        OWED.lock().ok().map(|mut o| if o.len() < 64 { o.push((player, kind.to_owned(), amount, causing)) });
        return true;
    }
    if PASSING.lock().is_ok_and(|p| *p) || kind.ends_with("out_of_world") || kind.ends_with("generic_kill") {
        return false;
    }
    if let Some(player) = IN_HER.lock().ok().and_then(|m| m.get(&id).copied()) {
        TAKEN.lock().ok().map(|mut t| if t.len() < 64 { t.push((player, amount)) });
        return true;
    }
    false
}

static PASSING: Mutex<bool> = Mutex::new(false);

/// Each server tick: her place kept by the player, her flight paid, her row and the view sent,
/// harm passed on; sessions that can't go on end.
pub(crate) fn server_tick(host: &mut dyn ServerHost) {
    let tick = TICKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let owed: Vec<_> = OWED.lock().map(|mut o| std::mem::take(&mut *o)).unwrap_or_default();
    for (player, kind, amount, causing) in owed {
        let Some(p) = host.player(player) else { continue };
        let health = host.living(p.entity()).and_then(|l| l.health(host)).unwrap_or(20.0);
        if amount >= health {
            end(host, player, "Your body is dying");
        }
        let Some(p) = host.player(player) else { continue };
        let attacker = u32::try_from(causing).ok().filter(|c| *c != 0).and_then(|c| host.entity(c));
        *PASSING.lock().unwrap_or_else(|e| e.into_inner()) = true;
        let _ = p.entity().hurt(host, &kind, amount, None, attacker);
        *PASSING.lock().unwrap_or_else(|e| e.into_inner()) = false;
        bar(host, player, "Your body is being hurt!");
    }
    let taken: Vec<_> = TAKEN.lock().map(|mut t| std::mem::take(&mut *t)).unwrap_or_default();
    for (player, amount) in taken {
        let Some(doll) = SESSIONS.lock().ok().and_then(|s| s.get(&player).map(|s| s.doll)) else { continue };
        if !goals::spend_energy(doll, (amount * HIT_FE).ceil() as u32) {
            end(host, player, "Nitori is out of power");
        }
    }
    let players: Vec<u128> = SESSIONS.lock().map(|s| s.keys().copied().collect()).unwrap_or_default();
    let mut shown = Vec::new();
    for player in players {
        let Some((doll, body)) = SESSIONS.lock().ok().and_then(|s| s.get(&player).map(|s| (s.doll, s.body))) else { continue };
        let Some(p) = host.player(player) else {
            SESSIONS.lock().ok().map(|mut s| s.remove(&player));
            continue;
        };
        let entity = p.entity();
        let alive = host.living(entity).and_then(|l| l.alive(host)) == Some(true);
        let Some(her) = host.entity(doll) else {
            end(host, player, "Nitori is gone");
            continue;
        };
        if !alive {
            end(host, player, "Stepped out of Nitori");
            continue;
        }
        if body.is_some_and(|b| host.entity(b).is_none()) || body.is_none() {
            end(host, player, "Your body is gone");
            continue;
        }
        if tick % 20 == 0 && !holds(host, player) {
            end(host, player, "Let go of the Controller");
            continue;
        }
        // She keeps up with the player in her, out of sight, and a little under them, so their
        // clicks go to the blocks and not to her.
        if let (Some(at), Some(level)) = (entity.position(host), entity.level(host)) {
            let dimension = level.dimension_id().to_owned();
            let _ = her.teleport_to_level(host, &dimension, [at[0], at[1] - UNDER, at[2]], None);
        }
        // Flight on her power: may fly while she has any, paid each tick she flies.
        if let Some(mut a) = p.abilities(host) {
            let has = crate::pe::of(doll).is_some_and(|e| e.pe > 0) || goals::energy(doll).unwrap_or(0) >= goals::NITORI_FLY_FE;
            let paid = !a.flying || crate::pe::fly(doll) || goals::spend_energy(doll, goals::NITORI_FLY_FE);
            let want_may = has && paid;
            if a.may_fly != want_may || (a.flying && !want_may) {
                a.may_fly = want_may;
                a.flying = a.flying && want_may;
                let _ = p.set_abilities(host, a);
            }
            SESSIONS.lock().ok().map(|mut s| s.get_mut(&player).map(|s| s.flying = a.flying));
        }
        shown.push((entity.id(), doll));
        if tick % SYNC == 0 {
            let pe = crate::pe::of(doll).map(|e| (e.pe.min(255) as u8, e.max.min(255) as u8));
            let mut out = vec![1u8];
            out.extend(goals::energy(doll).unwrap_or(0).to_le_bytes());
            out.extend(goals::energy_cap(doll).to_le_bytes());
            out.extend(pe.map_or([0, 0], |(a, b)| [a, b]));
            crate::send_doll_packet(host, player, net::POSSESS, &out);
        }
    }
    if tick % SYNC == 0 {
        let mut all = vec![0u8];
        all.extend((shown.len() as u16).to_le_bytes());
        for (player, doll) in &shown {
            all.extend(player.to_le_bytes());
            all.extend(doll.to_le_bytes());
        }
        for p in host.server_players() {
            crate::send_doll_packet(host, p.uuid, net::POSSESS, &all);
        }
    }
}

fn holds(host: &mut dyn ServerHost, player: u128) -> bool {
    let slots = host.player(player).and_then(|p| p.inventory_slots(host)).unwrap_or_default();
    slots.iter().any(|(_, s)| s.item().id(host) == remote::CONTROLLER)
}

/// Whether `player` may break `_` blocks: not while in her.
pub(crate) fn may_break(player: u128) -> bool {
    !active(player)
}

// ---------------------------------------------------------------- client

#[derive(Default)]
struct Client {
    mine: bool,
    fe: u32,
    fe_max: u32,
    pe: (u8, u8),
    /// Player entity id -> the doll drawn for them.
    shown: HashMap<u32, u32>,
    quiet: u32,
    tab_was: bool,
}

static CLIENT: LazyLock<Mutex<Client>> = LazyLock::new(Default::default);

pub(crate) fn receive(data: &[u8]) {
    let Ok(mut c) = CLIENT.lock() else { return };
    match data.first() {
        Some(1) if data.len() >= 11 => {
            c.mine = true;
            c.quiet = 0;
            c.fe = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
            c.fe_max = u32::from_le_bytes([data[5], data[6], data[7], data[8]]);
            c.pe = (data[9], data[10]);
        }
        Some(0) if data.len() >= 3 => {
            let n = u16::from_le_bytes([data[1], data[2]]) as usize;
            c.shown = data[3..]
                .chunks_exact(8)
                .take(n)
                .map(|ch| (u32::from_le_bytes([ch[0], ch[1], ch[2], ch[3]]), u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]])))
                .collect();
        }
        _ => {}
    }
}

fn mine() -> bool {
    CLIENT.lock().is_ok_and(|c| c.mine)
}

/// Whether player entity `id` is drawn as Nitori.
pub(crate) fn shown(id: u32) -> bool {
    CLIENT.lock().is_ok_and(|c| c.shown.contains_key(&id))
}

/// Whether doll `id` is hidden, a player in her.
pub(crate) fn hidden_on_client(id: u32) -> bool {
    CLIENT.lock().is_ok_and(|c| c.shown.values().any(|d| *d == id))
}

pub(crate) fn client_tick(host: &mut dyn ClientHost) {
    let tab = host.playing() && host.is_key_down("key.keyboard.tab");
    let Ok(mut c) = CLIENT.lock() else { return };
    if !c.mine {
        return;
    }
    c.quiet += 1;
    if c.quiet > 40 {
        c.mine = false;
        return;
    }
    let pressed = tab && !c.tab_was;
    c.tab_was = tab;
    drop(c);
    if pressed {
        let input = net::RemoteInput { leave: true, ..net::RemoteInput::default() };
        let _ = host.send_payload_to_server(&mod_api::PayloadId(net::REMOTE_INPUT.into()), mod_api::PayloadBytes(net::encode_remote_input(&input)));
    }
}

/// The inventory key, in her: her menu, asked of the server.
pub(crate) fn menu_key(host: &mut dyn ClientHost, mapping: &str, pressed: bool) {
    if pressed && mine() && mapping == "key.inventory" {
        let input = net::RemoteInput { menu: true, ..net::RemoteInput::default() };
        let _ = host.send_payload_to_server(&mod_api::PayloadId(net::REMOTE_INPUT.into()), mod_api::PayloadBytes(net::encode_remote_input(&input)));
    }
}

/// Keys the player in her doesn't get: she builds only.
pub(crate) fn key(mapping: &str, pressed: bool) -> bool {
    pressed && mine() && matches!(mapping, "key.inventory" | "key.attack" | "key.drop" | "key.swapOffhand" | "key.pickItem")
}

pub(crate) fn hides_layer(layer: &str) -> bool {
    mine() && matches!(layer, "minecraft:player_health" | "minecraft:contextual_info_bar" | "minecraft:player_list")
}

/// Her power where health is, her points where food is, as the remote drew them.
pub(crate) fn draw_hud(draw: &mut dyn mod_api::DrawContext) {
    let Some((fe, fe_max, (pe, pe_max))) = CLIENT.lock().ok().filter(|c| c.mine).map(|c| (c.fe, c.fe_max, c.pe)) else { return };
    let [w, h] = draw.size();
    let x = (w / 2.0 - 91.0).round();
    let by = h - 31.0;
    let full = (f64::from(fe) / f64::from(fe_max.max(1))).clamp(0.0, 1.0) as f32;
    draw.fill([x, by, 81.0, 5.0], 0xFF20_1010);
    draw.fill([x + 1.0, by + 1.0, 79.0 * full, 3.0], 0xFFE0_3030);
    draw.text(&format!("{fe} FE"), [x, by - 10.0], 0xFFFF_7070, true);
    if pe_max > 0 {
        let (pe, max) = (usize::from(pe), usize::from(pe_max).min(16));
        let right = x + 182.0;
        for k in 0..max {
            let px = right - 5.0 * (k + 1) as f32;
            draw.fill([px, by, 4.0, 5.0], 0xFF10_1830);
            if k < pe {
                draw.fill([px + 0.5, by + 0.5, 3.0, 4.0], 0xFF55_C8FF);
            }
        }
        let label = format!("{pe} / {max} PE");
        draw.text(&label, [right - draw.text_width(&label), by - 10.0], 0xFF7F_D8FF, true);
    }
    let line = "Nitori  ·  jump twice to fly  ·  Tab: step out";
    let tw = draw.text_width(line);
    draw.text(line, [(w - tw) / 2.0, 6.0], 0xFF7F_F5B8, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_is_named_as_the_character() {
        assert_eq!(character_name(&["x".into(), "lunatic.character.Reimu_Hakurei".into()]).as_deref(), Some("Reimu Hakurei"));
        assert_eq!(character_name(&["lunatic.character.".into()]), None);
        assert_eq!(character_name(&[]), None);
    }

    #[test]
    fn the_body_wears_its_player() {
        let n = body_nbt("Someone", 0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10, "Cirno");
        let Some(Tag::Compound(profile)) = n.get(&"profile".into()) else { panic!("no profile") };
        assert!(matches!(profile.get(&"id".into()), Some(Tag::IntArray(id)) if id.len() == 4 && id[0] == 0x0102_0304));
        assert!(matches!(n.get(&"CustomName".into()), Some(Tag::String(s)) if s.to_string_lossy() == "Cirno"));
        assert!(matches!(n.get(&"immovable".into()), Some(Tag::Byte(1))));
    }

    #[test]
    fn hits_on_bodies_and_hidden_dolls_are_dropped() {
        BODIES.lock().unwrap().insert(77, 5);
        HIDDEN.lock().unwrap().insert(78);
        assert!(damage(77, "minecraft:player", 1.0, 0) && damage(78, "minecraft:doll", 1.0, 0));
        assert!(!damage(79, "minecraft:zombie", 1.0, 0));
        assert_eq!(OWED.lock().unwrap().len(), 1);
    }
}
