//! Dolls worn in Curios Horizon's Back slots: their effects, what each client is told to draw on
//! whose back, and a storage doll's inventory opened off it.
//!
//! An opened storage doll is backed by a carrier, an invisible marker armour stand named as the doll
//! is and holding its doll data, so that the doll screens (scrolling, Moscow's stacks and ender chest
//! tab) work on it as on a doll that stands there. Every change goes into the worn item in the same
//! transaction, so the item is never behind what the screen shows.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use mod_api::{
    AttachmentCodec, AttachmentError, AttachmentType, Compound, Holder, HostSide, ITEM_STACKS, ItemResource, PlayerRef,
    ServerHost, StackList, Tag,
};

use crate::players::{DollPlayerAccess, PlayerView};
use crate::stacks::{DollStack, StackData};
use crate::{DOLL, Doll, DollData, Known, doll_menu, goals, net};

// ---- Curios Horizon's slots (its `api.rs`, whose attachments these are) ----

const ALL_SLOTS: u16 = (1 << 11) - 1;
const FIRST_SLOTS: u32 = 9;
/// `Slot::Back` and `Slot::Back2`.
const BACK: [usize; 2] = [3, 10];

fn encode_mask(mask: &u16) -> Result<Compound, AttachmentError> {
    Ok([
        ("enabled".into(), Tag::Int(i32::from(mask & ((1 << FIRST_SLOTS) - 1)))),
        ("enabled_more".into(), Tag::Int(i32::from(mask >> FIRST_SLOTS))),
    ]
    .into())
}

fn decode_mask(data: &Compound) -> Result<u16, AttachmentError> {
    let first = match data.get(&"enabled".into()) {
        Some(Tag::Int(mask)) if (0..1 << FIRST_SLOTS).contains(mask) => *mask as u16,
        _ => return Err(AttachmentError::Decode),
    };
    let all = ALL_SLOTS >> FIRST_SLOTS;
    let more = match data.get(&"enabled_more".into()) {
        Some(Tag::Int(mask)) if (0..=i32::from(all)).contains(mask) => *mask as u16,
        None => all,
        _ => return Err(AttachmentError::Decode),
    };
    Ok(first | more << FIRST_SLOTS)
}

static ENABLED: AttachmentType<u16> = AttachmentType {
    namespace: "curios_horizon",
    name: "enabled",
    default: || ALL_SLOTS,
    codec: Some(AttachmentCodec { encode: encode_mask, decode: decode_mask }),
    copy_on_death: true,
    sync: true,
};

static ACCESSORIES: AttachmentType<StackList<ItemResource>> = AttachmentType {
    namespace: "curios_horizon",
    name: "accessories",
    default: Vec::new,
    codec: Some(ITEM_STACKS),
    copy_on_death: true,
    sync: true,
};

/// What `player` wears on their back: each enabled Back slot with something in it, and its item.
fn on_back(host: &mut dyn ServerHost, player: u128) -> Vec<(usize, String)> {
    let holder = Holder::Player(player);
    let Ok(Some(enabled)) = ENABLED.get_existing(host, holder) else { return Vec::new() };
    // Read in place; only a list that hasn't been decoded yet is cloned out.
    let read = |items: &StackList<ItemResource>| -> Vec<(usize, ItemResource)> {
        BACK.into_iter()
            .filter(|slot| enabled & (1 << slot) != 0)
            .filter_map(|slot| Some((slot, items.get(slot)?.as_ref()?.0.clone())))
            .collect()
    };
    let worn = match ACCESSORIES.with_decoded(host, holder, |items| items.map(read)) {
        Ok(Some(worn)) => worn,
        _ => match ACCESSORIES.get_existing(host, holder) {
            Ok(Some(items)) => read(&items),
            _ => return Vec::new(),
        },
    };
    worn.into_iter().map(|(slot, item)| (slot, item.item().id(host))).collect()
}

fn worn_stack(host: &mut dyn ServerHost, player: u128, slot: usize) -> Option<DollStack> {
    let items = ACCESSORIES.get_existing(host, Holder::Player(player)).ok()??;
    let (item, _) = items.get(slot)?.as_ref()?;
    let stack = item.to_stack(1)?;
    DollStack::from_game(host, &stack)
}

// ---- Effects ----

/// The wood-only Haste a Germany Doll gives.
pub(crate) const LUMBERJACK: &str = "alice_dolls_native:lumberjack";
/// More harm from danmaku, magic and characters' skills.
pub(crate) const DANMAKU_POWER: &str = "alice_dolls_native:danmaku_power";

/// What a doll gives its owner on their head or back, and its amplifier. (Aya's Speed, Eirin's
/// Regeneration and Patchouli's slowness have rules of their own.)
pub(crate) fn gift(doll: &str) -> Option<(&'static str, i32)> {
    Some(match doll {
        goals::HORAI => ("minecraft:haste", 0),
        goals::DIAMOND_HORAI => ("minecraft:haste", 1),
        goals::NETHERITE_HORAI => ("minecraft:haste", 2),
        goals::SHANGHAI | goals::GOLIATH | goals::NETHERITE_GOLIATH => ("minecraft:strength", 0),
        goals::GERMANY => (LUMBERJACK, 2),
        goals::MARISA | goals::REIMU | goals::PATCHOULI => (DANMAKU_POWER, 0),
        _ => return None,
    })
}

/// What each player wears, as of the last look.
static WORN: LazyLock<Mutex<HashMap<u128, Vec<&'static Doll>>>> = LazyLock::new(Default::default);
/// Each player's Danmaku Power amplifier.
static POWER: LazyLock<Mutex<HashMap<u128, i32>>> = LazyLock::new(Default::default);
/// What each client was last told, so it is told only of changes.
static SENT: LazyLock<Mutex<HashMap<u128, Vec<u8>>>> = LazyLock::new(Default::default);
pub(crate) static TICKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub(crate) fn wears(player: u128, doll: &str) -> bool {
    WORN.lock().is_ok_and(|w| w.get(&player).is_some_and(|w| w.iter().any(|d| d.name == doll)))
}

/// How much more a hit of `damage_type` by `player` does: 3 a level, as Strength adds to a blow.
pub(crate) fn danmaku_bonus(player: u128, damage_type: &str) -> f32 {
    if !is_danmaku(damage_type) {
        return 0.0;
    }
    POWER.lock().ok().and_then(|p| p.get(&player).copied()).map_or(0.0, power_of)
}

fn power_of(amplifier: i32) -> f32 {
    3.0 * (amplifier.max(0) + 1) as f32
}

/// Danmaku, magic and the skills that hurt by them: thrown shots (Touhou Items', Lunatic's), mob
/// projectiles (Touhou Mobs' spells cast by a player), magic, and the types mods name for them.
fn is_danmaku(damage_type: &str) -> bool {
    let ty = damage_type.strip_prefix("minecraft:").unwrap_or(damage_type);
    matches!(ty, "indirect_magic" | "thrown" | "mob_projectile")
        || ["danmaku", "spell", "magic"].iter().any(|word| ty.contains(word))
}

/// How much faster wood breaks with Lumberjack at `lumber` for a player whose Haste is at `haste`
/// (amplifiers): as Haste at that level would, and no more for having both.
fn wood_factor(lumber: i32, haste: Option<i32>) -> f32 {
    let speed = |amplifier: i32| 1.0 + 0.2 * (amplifier + 1) as f32;
    (speed(lumber) / haste.map_or(1.0, speed)).max(1.0)
}

const WOOD: [&str; 11] = [
    "minecraft:logs",
    "minecraft:planks",
    "minecraft:wooden_stairs",
    "minecraft:wooden_slabs",
    "minecraft:wooden_fences",
    "minecraft:fence_gates",
    "minecraft:wooden_doors",
    "minecraft:wooden_trapdoors",
    "minecraft:wooden_pressure_plates",
    "minecraft:wooden_buttons",
    "minecraft:all_signs",
];

/// Lumberjack: a player who has it breaks wood faster. Read off the effect, which both sides know.
pub(crate) fn break_speed(host: HostSide<'_>, event: &mut mod_api::PlayerBreakSpeedEvent) {
    match host {
        HostSide::Server(host) => wood_speed(host, event),
        HostSide::Client(host) => wood_speed(host, event),
    }
}

fn wood_speed(host: &dyn mod_api::Host, event: &mut mod_api::PlayerBreakSpeedEvent) {
    let Some(player) = host.entity(event.player) else { return };
    let Some(living) = host.living(player) else { return };
    let level_of = |effect: &str| living.effect(host, host.effect_key(effect)?).map(|e| e.amplifier);
    let Some(lumber) = level_of(LUMBERJACK) else { return };
    let Some(block) = player.level(host).and_then(|level| level.block(host, event.pos)) else { return };
    if WOOD.iter().any(|tag| host.block_in_tag(block, tag) == Some(true)) {
        event.new_speed *= wood_factor(lumber, level_of("minecraft:haste"));
    }
}

/// Each server tick: what players wear, its effects (once a second), and what clients draw.
pub(crate) fn tick(host: &mut dyn ServerHost, players: &[PlayerView]) {
    let now = TICKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    tick_carriers(host);
    crate::backs::eyes_tick(host, players, now);
    if now % 10 != 0 {
        return;
    }
    let mut drawn: Vec<(String, Vec<String>)> = Vec::new();
    let mut power = HashMap::new();
    let mut all: HashMap<u128, Vec<&'static Doll>> = HashMap::new();
    for p in players {
        let back = on_back(host, p.uuid);
        let dolls: Vec<&'static Doll> = back.iter().filter_map(|(_, item)| crate::doll_for_item(item)).collect();
        if let Some(amplifier) = effect_level(host, p.uuid, DANMAKU_POWER) {
            power.insert(p.uuid, amplifier);
        }
        if dolls.is_empty() {
            continue;
        }
        if p.game_mode != 3 && effect_level(host, p.uuid, "minecraft:invisibility").is_none() {
            // A backpack beside a doll shares the back with her: the Backpacks mod draws it.
            let shown = |item: &String| item == BACKPACK || crate::doll_for_item(item).is_some();
            drawn.push((p.name.clone(), back.into_iter().map(|(_, item)| item).filter(shown).collect()));
        }
        all.insert(p.uuid, dolls);
    }
    WORN.lock().ok().map(|mut w| *w = all.clone());
    POWER.lock().ok().map(|mut p| *p = power);
    if now % 20 == 0 {
        for (player, dolls) in all {
            give_effects(host, player, &dolls);
            if let Some(p) = players.iter().find(|p| p.uuid == player) {
                crate::backs::give(host, p, &dolls, now / 20);
            }
        }
    }
    drawn.sort();
    let bytes = net::encode_worn(&drawn);
    let stale: Vec<u128> = match SENT.lock() {
        Ok(mut sent) => {
            sent.retain(|uuid, _| players.iter().any(|p| p.uuid == *uuid));
            players.iter().map(|p| p.uuid).filter(|uuid| sent.get(uuid) != Some(&bytes)).collect()
        }
        Err(_) => return,
    };
    for uuid in stale {
        crate::send_doll_packet(host, uuid, net::WORN, &bytes);
        SENT.lock().ok().map(|mut s| s.insert(uuid, bytes.clone()));
    }
}

fn effect_level(host: &dyn ServerHost, player: u128, effect: &str) -> Option<i32> {
    let living = host.living(host.player(player)?.entity())?;
    living.effect(host, host.effect_key(effect)?).map(|e| e.amplifier)
}

/// What worn dolls give: as on the head, but Eirin's Regeneration doubled and none of Patchouli's
/// slowness. (Aya's Speed on the back is less than on the head: `backs.rs`, with the rest.)
fn give_effects(host: &mut dyn ServerHost, player: u128, dolls: &[&'static Doll]) {
    for doll in dolls {
        if let Some((effect, amplifier)) = gift(doll.name) {
            crate::add_riding_effect(host, player, effect, amplifier);
        }
    }
    if dolls.iter().any(|d| d.name == goals::EIRIN) {
        crate::add_riding_effect(host, player, "minecraft:regeneration", 3);
    }
}

// ---- A storage doll's inventory, off your back ----

/// The other worn thing the same key opens: the Backpacks mod's, which opens its own.
const BACKPACK: &str = "horizon_backpacks:backpack";

/// Which of the worn items the key opens: the first that opens, or the last when sneaking.
fn opened(worn: &[(usize, String)], sneaking: bool) -> Option<&(usize, String)> {
    let mut opens = worn.iter().filter(|(_, item)| item == BACKPACK || storage_doll(item).is_some());
    if sneaking { opens.next_back() } else { opens.next() }
}

fn storage_doll(item: &str) -> Option<&'static Doll> {
    crate::doll_for_item(item).filter(|d| d.name == goals::RUSSIA || d.name == goals::MOSCOW)
}

struct Carried {
    player: u128,
    slot: usize,
    doll: &'static Doll,
    /// Ticks it has had no screen.
    idle: u32,
}

/// The carriers, by entity id; and those done with, to be removed when their level is in place.
static CARRIED: LazyLock<Mutex<HashMap<u32, Carried>>> = LazyLock::new(Default::default);
static DONE: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);
/// Players who pressed the key, for their own next tick, when their level is in place.
static ASKED: Mutex<Vec<u128>> = Mutex::new(Vec::new());

/// Whose worn doll carrier `id` is, if it is one.
pub(crate) fn carried(id: u32) -> Option<u128> {
    CARRIED.lock().ok()?.get(&id).map(|c| c.player)
}

pub(crate) fn ask(player: u128) {
    if let Ok(mut asked) = ASKED.lock()
        && asked.len() < 64
        && !asked.contains(&player)
    {
        asked.push(player);
    }
}

/// In `player`'s own tick: the storage doll on their back to open, if they asked: its carrier.
/// The London Dolls on `player`'s back turned into Shanghais, all they carry kept.
pub(crate) fn londons_to_shanghais(host: &mut dyn ServerHost, player: u128) {
    let holder = Holder::Player(player);
    let Ok(Some(mut items)) = ACCESSORIES.get_existing(host, holder) else { return };
    let mut changed = false;
    for place in items.iter_mut().flatten() {
        let Some(was) = place.0.to_stack(1) else { continue };
        let Some(new) = DollStack::from_game(host, &was).as_ref().and_then(crate::as_shanghai) else { continue };
        if let Some(game) = new.to_game(host) {
            place.0 = ItemResource::of(&game);
            changed = true;
        }
    }
    if changed {
        let _ = ACCESSORIES.set(host, holder, items);
    }
}

pub(crate) fn player_tick(host: &mut dyn ServerHost, player: PlayerRef) -> Option<u32> {
    let uuid = player.uuid();
    {
        let mut asked = ASKED.lock().ok()?;
        let at = asked.iter().position(|p| *p == uuid)?;
        asked.remove(at);
    }
    if crate::OPEN.lock().is_ok_and(|o| o.contains_key(&uuid)) && host.menu_contents(uuid).is_some() {
        return None;
    }
    let sneaking = player.is_secondary_use_active(host) == Some(true);
    let worn = on_back(host, uuid);
    let (slot, item) = opened(&worn, sneaking)?.clone();
    let doll = storage_doll(&item)?;
    let stack = worn_stack(host, uuid, slot)?;
    let data = data_in(doll, uuid, &stack);
    // One from before, whose screen is gone.
    let old: Vec<u32> = CARRIED.lock().ok()?.iter().filter(|(_, c)| c.player == uuid).map(|(id, _)| *id).collect();
    for id in old {
        discard(host, id);
    }
    let dimension = player.level(host)?.dimension_id().to_owned();
    let at = player.entity().position(host)?;
    let mut nbt = doll_menu::stand_nbt();
    nbt.insert("CustomName".into(), Tag::String(doll.name.into()));
    let id = host.summon(&dimension, "minecraft:armor_stand", at, nbt)?;
    CARRIED.lock().ok()?.insert(id, Carried { player: uuid, slot, doll, idle: 0 });
    if DOLL.set(host, Holder::Entity(id), data).is_err() {
        discard(host, id);
        return None;
    }
    Some(id)
}

/// The doll a doll item is, as its data.
fn data_in(doll: &Doll, owner: u128, stack: &DollStack) -> DollData {
    let (favour, form_level) = crate::favour_in(stack);
    DollData {
        owner,
        items: crate::items_in(stack, crate::slots_at(doll, favour, form_level)),
        baubles: crate::baubles_in(stack),
        extensions: crate::extensions_in(stack),
        favour,
        form_level,
        filter: crate::filter_in(stack).0,
        whitelist: crate::filter_in(stack).1,
        ..DollData::default()
    }
}

/// `stack`, a doll item, holding `data` now: its own name and anything else it has stay.
fn stack_with(stack: &DollStack, doll: &'static Doll, data: &DollData) -> DollStack {
    let known = Known {
        doll,
        owner: data.owner,
        items: data.items.clone(),
        baubles: data.baubles.clone(),
        extensions: data.extensions.clone(),
        favour: data.favour,
        form_level: data.form_level,
        trades: Vec::new(),
        filter: data.filter.clone(),
        whitelist: data.whitelist,
    };
    let container =
        crate::belongings(&known).into_iter().next().and_then(|s| s.extra).map(|e| e.container).unwrap_or_default();
    let mut out = stack.clone();
    let mut extra = out.extra.take().unwrap_or_default();
    extra.container = container;
    if *extra != StackData::default() {
        out.extra = Some(extra);
    }
    out
}

/// Keeps `data` for the doll `holder`: for a carrier, in the worn item too, or not at all.
pub(crate) fn save(host: &mut dyn ServerHost, holder: Holder, data: DollData) -> bool {
    if let Holder::Entity(id) = holder {
        if DONE.lock().is_ok_and(|d| d.contains(&id)) {
            return false;
        }
        let carried = CARRIED.lock().ok().and_then(|c| c.get(&id).map(|c| (c.player, c.slot, c.doll)));
        if let Some((player, slot, doll)) = carried
            && write(host, player, slot, doll, &data).is_none()
        {
            return false;
        }
    }
    DOLL.set(host, holder, data).is_ok()
}

fn write(host: &mut dyn ServerHost, player: u128, slot: usize, doll: &'static Doll, data: &DollData) -> Option<()> {
    let holder = Holder::Player(player);
    let mut items = ACCESSORIES.get_existing(host, holder).ok()??;
    let place = items.get_mut(slot)?.as_mut()?;
    let was = place.0.to_stack(1)?;
    let was = DollStack::from_game(host, &was).filter(|s| s.item == doll.item)?;
    place.0 = ItemResource::of(&stack_with(&was, doll, data).to_game(host)?);
    ACCESSORIES.set(host, holder, items).ok()
}

/// Carrier `id` done with. Its level may not be in place: then it goes in its own next tick.
fn discard(host: &mut dyn ServerHost, id: u32) {
    CARRIED.lock().ok().map(|mut c| c.remove(&id));
    match host.entity(id) {
        Some(entity) => {
            entity.remove(host, mod_api::RemovalReason::Discarded);
        }
        None => {
            DONE.lock().ok().map(|mut d| d.insert(id));
        }
    }
}

fn tick_carriers(host: &mut dyn ServerHost) {
    let carriers: Vec<(u32, u128, usize, &'static Doll)> = match CARRIED.lock() {
        Ok(c) if !c.is_empty() => c.iter().map(|(id, c)| (*id, c.player, c.slot, c.doll)).collect(),
        _ => return,
    };
    for (id, player, slot, doll) in carriers {
        let backs = crate::OPEN.lock().is_ok_and(|o| o.get(&player).is_some_and(|(d, _)| *d == id)) || doll_menu::backs(id);
        let shown = backs && host.menu_contents(player).is_some();
        // Taken off (a death, a command) while open: the screen goes with it.
        if shown && !on_back(host, player).iter().any(|(s, item)| *s == slot && item == doll.item) {
            host.close_menu(player);
        }
        let idle = match CARRIED.lock().ok().as_mut().and_then(|c| c.get_mut(&id)) {
            Some(c) => {
                c.idle = if shown { 0 } else { c.idle + 1 };
                c.idle
            }
            None => continue,
        };
        if idle > 20 {
            discard(host, id);
        }
    }
}

/// In an armour stand's tick: whether it is a carrier; one done with is removed.
pub(crate) fn stand_tick(host: &mut dyn ServerHost, id: u32) -> bool {
    if DONE.lock().is_ok_and(|mut d| d.remove(&id)) {
        if let Some(entity) = host.entity(id) {
            entity.remove(host, mod_api::RemovalReason::Discarded);
        }
        return false;
    }
    carried(id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worn(items: &[&str]) -> Vec<(usize, String)> {
        BACK.into_iter().zip(items).map(|(slot, item)| (slot, (*item).to_owned())).collect()
    }

    #[test]
    fn the_key_opens_the_first_worn_storage_and_sneaking_the_other() {
        let russia = crate::doll_named(goals::RUSSIA).unwrap().item;
        let shanghai = crate::doll_named(goals::SHANGHAI).unwrap().item;
        let both = worn(&[russia, BACKPACK]);
        assert_eq!(opened(&both, false).unwrap().0, BACK[0]);
        assert_eq!(opened(&both, true).unwrap().0, BACK[1]);
        // A doll with no storage to open is passed over.
        let second = worn(&[shanghai, russia]);
        assert_eq!(opened(&second, false).unwrap().0, BACK[1]);
        assert!(opened(&worn(&[shanghai, "minecraft:elytra"]), false).is_none());
    }

    #[test]
    fn a_worn_dolls_item_keeps_everything_it_held() {
        for name in [goals::RUSSIA, goals::MOSCOW] {
            let doll = crate::doll_named(name).unwrap();
            let mut data = DollData { owner: 7, favour: 900, form_level: 1, ..DollData::default() };
            data.items = vec![None; crate::slots_for(doll, &data)];
            data.items[0] = Some(DollStack::new("minecraft:stone", if name == goals::MOSCOW { 130 } else { 64 }));
            data.items[20] = Some(DollStack::new("minecraft:dirt", 3));
            data.baubles = vec![None; goals::BAUBLE_SLOTS];
            data.baubles[2] = Some(DollStack::new("alice_dolls:fire_protect_bauble", 1));
            let mut stack = DollStack::new(doll.item, 1);
            stack.extra =
                Some(Box::new(StackData { custom_name: Some(Tag::String("Bag".into())), ..StackData::default() }));
            let full = stack_with(&stack, doll, &data);
            assert_eq!(full.extra.as_ref().unwrap().custom_name, Some(Tag::String("Bag".into())));
            let back = data_in(doll, 7, &full);
            assert_eq!((&back.items, &back.baubles), (&data.items, &data.baubles));
            assert_eq!((back.favour, back.form_level), (900, 1));
            // Written again it is the same item: opening and closing changes nothing.
            assert_eq!(stack_with(&full, doll, &back), full);
            // And emptied, it holds nothing it held.
            let none = DollData {
                owner: 7,
                items: vec![None; data.items.len()],
                baubles: vec![None; goals::BAUBLE_SLOTS],
                ..DollData::default()
            };
            assert!(stack_with(&full, doll, &none).container().is_empty());
        }
    }

    #[test]
    fn what_each_doll_gives() {
        let haste = |name| gift(name).filter(|g| g.0 == "minecraft:haste").map(|g| g.1 + 1);
        assert_eq!([goals::HORAI, goals::DIAMOND_HORAI, goals::NETHERITE_HORAI].map(haste), [Some(1), Some(2), Some(3)]);
        assert_eq!(gift(goals::SHANGHAI), Some(("minecraft:strength", 0)));
        assert_eq!(gift(goals::GERMANY), Some((LUMBERJACK, 2)));
        assert_eq!(gift(goals::REIMU), Some((DANMAKU_POWER, 0)));
        // No slowness comes of Patchouli here, and Aya and Eirin are doubled elsewhere.
        assert_eq!(gift(goals::PATCHOULI), Some((DANMAKU_POWER, 0)));
        assert_eq!((gift(goals::AYA), gift(goals::EIRIN), gift(goals::RUSSIA)), (None, None, None));
    }

    #[test]
    fn danmaku_power_is_strengths_on_danmaku_only() {
        assert_eq!((power_of(0), power_of(1)), (3.0, 6.0));
        for ty in ["minecraft:thrown", "minecraft:indirect_magic", "minecraft:magic", "arcadiandream:danmaku_sharp"] {
            assert!(is_danmaku(ty), "{ty}");
        }
        for ty in ["minecraft:player_attack", "minecraft:arrow", "minecraft:trident", "minecraft:thorns"] {
            assert!(!is_danmaku(ty), "{ty}");
        }
    }

    #[test]
    fn wood_breaks_as_at_haste_three_and_no_faster_with_both() {
        assert!((wood_factor(2, None) - 1.6).abs() < 1e-6);
        assert!((wood_factor(2, Some(0)) * 1.2 - 1.6).abs() < 1e-6);
        assert_eq!(wood_factor(2, Some(2)), 1.0);
        assert_eq!(wood_factor(2, Some(4)), 1.0);
    }

    #[test]
    fn the_slot_mask_reads_as_curios_writes_it() {
        for mask in [0, 0b1000, 511, 512, ALL_SLOTS] {
            assert_eq!(decode_mask(&encode_mask(&mask).unwrap()).unwrap(), mask);
        }
    }
}
