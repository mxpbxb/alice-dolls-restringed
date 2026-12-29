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
/// The second Back slot: dolls go there and only there (Curios Horizon's `curios:back_2`).
const DOLL_BACK: usize = 10;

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
/// The doll whose own gifts a player in her form does without, by player.
static GIFTS_OFF: LazyLock<Mutex<HashMap<u128, &'static Doll>>> = LazyLock::new(Default::default);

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

pub(crate) fn beside_backpack(host: &mut dyn ServerHost, player: u128) -> bool {
    on_back(host, player).iter().any(|(_, item)| item == BACKPACK)
}

pub(crate) fn tend_on_back(host: &mut dyn ServerHost, player: u128) -> Option<DollStack> {
    on_back(host, player).into_iter().filter_map(|(slot, _)| worn_stack(host, player, slot)).find(crate::tend::is_hers)
}

/// Whether `player` wears `item` in any of their enabled Curios slots (the Closed 3rd Eye on a belt).
pub(crate) fn wears_item(host: &mut dyn ServerHost, player: u128, item: &str) -> bool {
    let holder = Holder::Player(player);
    let enabled = ENABLED.get_existing(host, holder).ok().flatten().unwrap_or(ALL_SLOTS);
    let Ok(Some(items)) = ACCESSORIES.get_existing(host, holder) else { return false };
    items.iter().enumerate().filter(|(slot, _)| *slot < 16 && enabled & (1 << slot) != 0).any(|(_, s)| {
        s.as_ref().is_some_and(|(i, _)| i.item().id(host) == item)
    })
}

fn free_back_slot(host: &mut dyn ServerHost, player: u128) -> Option<usize> {
    let holder = Holder::Player(player);
    let enabled = ENABLED.get_existing(host, holder).ok().flatten().unwrap_or(ALL_SLOTS);
    let items = ACCESSORIES.get_existing(host, holder).ok().flatten().unwrap_or_default();
    (enabled & (1 << DOLL_BACK) != 0 && items.get(DOLL_BACK).is_none_or(Option::is_none)).then_some(DOLL_BACK)
}

/// Where each of the two Back slots' things belongs, if one is in the wrong slot: a doll worn in
/// the first goes to the second, and anything else in the second to the first, swapping when both are.
fn sorted_back(first_is_doll: Option<bool>, second_is_doll: Option<bool>) -> bool {
    match (first_is_doll, second_is_doll) {
        (Some(true), None | Some(false)) => true,
        (None, Some(false)) => true,
        _ => false,
    }
}

/// Moves a doll out of the first Back slot into the second (and what was there into the first).
fn sort_back(host: &mut dyn ServerHost, player: u128) {
    let holder = Holder::Player(player);
    let Ok(Some(mut items)) = ACCESSORIES.get_existing(host, holder) else { return };
    let is_doll = |host: &dyn ServerHost, slot: usize| {
        items.get(slot).and_then(Option::as_ref).map(|(item, _)| crate::doll_for_item(&item.item().id(host)).is_some())
    };
    let (first, second) = (BACK[0], DOLL_BACK);
    if !sorted_back(is_doll(host, first), is_doll(host, second)) {
        return;
    }
    if items.len() <= second {
        items.resize(second + 1, None);
    }
    items.swap(first, second);
    let _ = ACCESSORIES.set(host, holder, items);
}

/// Takes whatever another doll is worn in the doll Back slot out of it, for `player`'s inventory.
pub(crate) fn clear_doll_back(host: &mut dyn ServerHost, player: u128) -> Option<DollStack> {
    let holder = Holder::Player(player);
    let enabled = ENABLED.get_existing(host, holder).ok().flatten().unwrap_or(ALL_SLOTS);
    if enabled & (1 << DOLL_BACK) == 0 {
        return None;
    }
    let mut items = ACCESSORIES.get_existing(host, holder).ok().flatten()?;
    let taken = worn_stack(host, player, DOLL_BACK)?;
    items[DOLL_BACK] = None;
    ACCESSORIES.set(host, holder, items).ok()?;
    Some(taken)
}

/// Every doll item worn in `player`'s accessory slots, by slot.
pub(crate) fn curio_dolls(host: &mut dyn ServerHost, player: u128) -> Vec<(usize, DollStack)> {
    let Ok(Some(items)) = ACCESSORIES.get_existing(host, Holder::Player(player)) else { return Vec::new() };
    let slots: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, s)| s.as_ref().is_some_and(|(i, _)| crate::doll_for_item(&i.item().id(host)).is_some()))
        .map(|(slot, _)| slot)
        .collect();
    slots.into_iter().filter_map(|slot| Some((slot, worn_stack(host, player, slot)?))).collect()
}

/// Takes the doll item out of `player`'s accessory slot `slot`.
pub(crate) fn take_curio(host: &mut dyn ServerHost, player: u128, slot: usize) -> Option<DollStack> {
    let holder = Holder::Player(player);
    let taken = worn_stack(host, player, slot)?;
    crate::doll_for_item(&taken.item)?;
    let mut items = ACCESSORIES.get_existing(host, holder).ok().flatten()?;
    *items.get_mut(slot)? = None;
    ACCESSORIES.set(host, holder, items).ok()?;
    Some(taken)
}

/// Takes her out of whichever Back slot she is worn in, for `player`'s inventory.
pub(crate) fn take_tend_off(host: &mut dyn ServerHost, player: u128) -> Option<DollStack> {
    let holder = Holder::Player(player);
    let slot = on_back(host, player).into_iter().map(|(slot, _)| slot).find(|slot| worn_stack(host, player, *slot).is_some_and(|s| crate::tend::is_hers(&s)))?;
    let taken = worn_stack(host, player, slot)?;
    let mut items = ACCESSORIES.get_existing(host, holder).ok().flatten()?;
    *items.get_mut(slot)? = None;
    ACCESSORIES.set(host, holder, items).ok()?;
    Some(taken)
}

/// Puts `stack` back in the doll Back slot (after a take that found no room for it).
pub(crate) fn put_tend_back(host: &mut dyn ServerHost, player: u128, stack: &DollStack) -> bool {
    put_on_back(host, player, stack)
}

pub(crate) fn back_free(host: &mut dyn ServerHost, player: u128) -> bool {
    free_back_slot(host, player).is_some()
}

/// `stack` put in `player`'s first free enabled Back slot: whether it went in.
pub(crate) fn put_on_back(host: &mut dyn ServerHost, player: u128, stack: &DollStack) -> bool {
    let Some(slot) = free_back_slot(host, player) else { return false };
    let Some(game) = stack.to_game(host) else { return false };
    let holder = Holder::Player(player);
    let mut items = ACCESSORIES.get_existing(host, holder).ok().flatten().unwrap_or_default();
    if items.len() <= slot {
        items.resize(slot + 1, None);
    }
    items[slot] = Some((ItemResource::of(&game), 1));
    ACCESSORIES.set(host, holder, items).is_ok()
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
        goals::NETHERITE_HORAI => ("minecraft:haste", 1),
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

/// On `player`'s back or riding their head.
pub(crate) fn with(player: u128, doll: &str) -> bool {
    wears(player, doll) || goals::riders().into_iter().any(|id| crate::known(id).is_some_and(|k| k.owner == player && k.doll.name == doll))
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
pub(crate) fn is_danmaku(damage_type: &str) -> bool {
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
        sort_back(host, p.uuid);
        let back = on_back(host, p.uuid);
        tag_wearer(host, p.uuid, &back);
        let dolls: Vec<&'static Doll> = back.iter().filter_map(|(_, item)| crate::doll_for_item(item)).collect();
        let gifts_off = crate::tend::worn_by(p.uuid)
            .then(|| tend_on_back(host, p.uuid))
            .flatten()
            .and_then(|s| crate::doll_for_item(&s.item));
        if let Some(amplifier) = effect_level(host, p.uuid, DANMAKU_POWER) {
            power.insert(p.uuid, amplifier);
        }
        GIFTS_OFF.lock().ok().map(|mut g| match gifts_off {
            Some(d) => g.insert(p.uuid, d),
            None => g.remove(&p.uuid),
        });
        if dolls.is_empty() {
            continue;
        }
        if p.game_mode != 3 && effect_level(host, p.uuid, "minecraft:invisibility").is_none() {
            // A backpack beside a doll shares the back with her: the Backpacks mod draws it.
            let shown = |item: &String| item == BACKPACK || crate::doll_for_item(item).is_some();
            let mut items = Vec::new();
            for (slot, item) in back.into_iter().filter(|(_, i)| shown(i)) {
                let pacified = crate::doll_for_item(&item).is_some_and(|d| {
                    crate::pacifier_drawn(d.name)
                        && worn_stack(host, p.uuid, slot).is_some_and(|s| crate::baubles_in(&s).iter().flatten().any(|b| b.item == crate::PACIFIER_ITEM))
                });
                items.push(if pacified { format!("{item}{}", crate::WORN_PACIFIED) } else { item });
            }
            drawn.push((p.name.clone(), items));
        }
        all.insert(p.uuid, dolls);
    }
    WORN.lock().ok().map(|mut w| *w = all.clone());
    let all: HashMap<u128, Vec<&'static Doll>> = all
        .into_iter()
        .map(|(player, mut dolls)| {
            if let Some(off) = GIFTS_OFF.lock().ok().and_then(|g| g.get(&player).copied())
                && let Some(i) = dolls.iter().position(|d| std::ptr::eq(*d, off))
            {
                dolls.remove(i);
            }
            (player, dolls)
        })
        .collect();
    POWER.lock().ok().map(|mut p| *p = power);
    if now % 20 == 0 {
        for (player, dolls) in all {
            give_effects(host, player, &dolls);
            if fireproof(host, player) {
                crate::add_riding_effect(host, player, "minecraft:fire_resistance", 0);
            }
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

/// Whether a doll on `player`'s back has both the Fire Protect Bauble and the Fire Chip: together
/// they guard her wearer.
fn fireproof(host: &mut dyn ServerHost, player: u128) -> bool {
    on_back(host, player).into_iter().any(|(slot, _)| {
        worn_stack(host, player, slot).is_some_and(|s| {
            crate::baubles_in(&s).iter().flatten().any(|b| b.item == crate::FIRE_BAUBLE)
                && crate::extensions_in(&s).iter().flatten().any(|c| c.item == crate::FIRE_CHIP)
        })
    })
}

fn effect_level(host: &dyn ServerHost, player: u128, effect: &str) -> Option<i32> {
    let living = host.living(host.player(player)?.entity())?;
    living.effect(host, host.effect_key(effect)?).map(|e| e.amplifier)
}

/// What worn dolls give: as on the head, with Eirin's Regeneration II and none of Patchouli's
/// slowness. (Aya's Speed II on the back is in `backs.rs`, with the rest.)
fn give_effects(host: &mut dyn ServerHost, player: u128, dolls: &[&'static Doll]) {
    for doll in dolls {
        if let Some((effect, amplifier)) = gift(doll.name) {
            crate::add_riding_effect(host, player, effect, amplifier);
        }
    }
    if dolls.iter().any(|d| d.name == goals::EIRIN) {
        crate::add_riding_effect(host, player, "minecraft:regeneration", 1);
    }
}

// ---- A storage doll's inventory, off your back ----

/// The other worn thing the same key opens: the Backpacks mod's, which opens its own.
const BACKPACK: &str = "horizon_backpacks:backpack";

/// The tag on a player with such a doll on their back: the Backpacks mod's key then leaves the plain
/// press to her, and opens the backpack beside her when they sneak.
const MENU_TAG: &str = "alice_dolls.back_menu";

/// Which of the worn dolls the key opens: the first with a menu. Sneaking, the backpack beside her
/// (which the Backpacks mod opens), or with none the last such doll; `doll_only`, never the backpack.
fn opened(worn: &[(usize, String)], sneaking: bool, doll_only: bool) -> Option<&(usize, String)> {
    let mut dolls = worn.iter().filter(|(_, item)| menu_doll(item).is_some());
    if !sneaking || doll_only {
        return dolls.next();
    }
    if worn.iter().any(|(_, item)| item == BACKPACK) { None } else { dolls.next_back() }
}

/// Whether doll `name` has a menu of her own to open off a back: her storage, or her own screen.
pub(crate) fn opens(name: &str) -> bool {
    [goals::RUSSIA, goals::MOSCOW, goals::YUKARI, goals::JOON, goals::SATORI].contains(&name)
}

fn menu_doll(item: &str) -> Option<&'static Doll> {
    crate::doll_for_item(item).filter(|d| opens(d.name))
}

fn tag_wearer(host: &mut dyn ServerHost, uuid: u128, worn: &[(usize, String)]) {
    let Some(entity) = host.player(uuid).map(|p| p.entity()) else { return };
    let tagged = entity.tags(host).is_some_and(|t| t.iter().any(|t| t == MENU_TAG));
    let wants = crate::tend::worn_by(uuid) || worn.iter().any(|(_, item)| menu_doll(item).is_some());
    if wants && !tagged {
        entity.add_tag(host, MENU_TAG);
    } else if tagged && !wants {
        entity.remove_tag(host, MENU_TAG);
    }
}

/// Ticks a carrier waits with no screen before it goes: Yukari's screen is another mod's, so hers is
/// given a minute.
fn patience(doll: &Doll) -> u32 {
    if doll.name == goals::YUKARI { 1200 } else { 20 }
}

/// Where a carrier's doll item is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Spot {
    /// A Back slot.
    Worn(usize),
    /// A slot of the player's inventory, by its own numbers (40 the off hand).
    Own(u32),
    /// A slot of their ender chest.
    Ender(u32),
    /// A slot of a block's inventory.
    Block { dimension: String, pos: [i32; 3], slot: usize },
}

struct Carried {
    player: u128,
    spot: Spot,
    /// What the item in an inventory slot may be: as last written, as it was before that (a write
    /// may be undone with the move it was part of), and as it was last tick. Anything else there is
    /// not hers any more, and nothing is written.
    held: Vec<DollStack>,
    doll: &'static Doll,
    /// Ticks it has had no screen.
    idle: u32,
}

/// The carriers, by entity id; and those done with, to be removed when their level is in place.
static CARRIED: LazyLock<Mutex<HashMap<u32, Carried>>> = LazyLock::new(Default::default);
static DONE: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);
/// Players who pressed the key, for the end of their level's tick.
static ASKED: Mutex<Vec<(u128, bool)>> = Mutex::new(Vec::new());
/// Joon's stock asked for from her screen off a back: her owner and her carrier.
static STOCK_ASKED: Mutex<Vec<(u128, u32)>> = Mutex::new(Vec::new());

pub(crate) fn ask_stock(player: u128, carrier: u32) {
    STOCK_ASKED.lock().ok().filter(|q| q.len() < 64).map(|mut q| q.push((player, carrier)));
}

/// Whose worn doll carrier `id` is, if it is one.
pub(crate) fn carried(id: u32) -> Option<u128> {
    CARRIED.lock().ok()?.get(&id).map(|c| c.player)
}

static PACK_ASKED: Mutex<Vec<u128>> = Mutex::new(Vec::new());

/// Her pack, opened off `player`'s back.
pub(crate) fn ask_pack(player: u128) {
    if let Ok(mut a) = PACK_ASKED.lock()
        && a.len() < 64
        && !a.contains(&player)
    {
        a.push(player);
    }
}

fn tend_pack(host: &mut dyn ServerHost, player: PlayerRef) -> Option<u32> {
    let uuid = player.uuid();
    let (slot, stack) = on_back(host, uuid).into_iter().find_map(|(slot, _)| worn_stack(host, uuid, slot).filter(crate::tend::is_hers).map(|s| (slot, s)))?;
    let doll = crate::doll_for_item(&stack.item)?;
    let mut data = data_in(doll, uuid, &stack);
    data.items = crate::items_in(&stack, crate::tend::PACK_SLOTS);
    data.phantom = true;
    if let Some(out) = crate::tend::seat_lance(&mut data.items) {
        host.give_doll_stack(uuid, out);
    }
    let old: Vec<u32> = CARRIED.lock().ok()?.iter().filter(|(_, c)| c.player == uuid).map(|(id, _)| *id).collect();
    for id in old {
        discard(host, id);
    }
    let dimension = player.level(host)?.dimension_id().to_owned();
    let at = player.entity().position(host)?;
    let mut nbt = doll_menu::stand_nbt();
    nbt.insert("CustomName".into(), Tag::String(doll.name.into()));
    let id = host.summon(&dimension, "minecraft:armor_stand", at, nbt)?;
    CARRIED.lock().ok()?.insert(id, Carried { player: uuid, spot: Spot::Worn(slot), held: Vec::new(), doll, idle: 0 });
    if !save(host, Holder::Entity(id), data) {
        discard(host, id);
        return None;
    }
    Some(id)
}

pub(crate) fn ask(player: u128, doll_only: bool) {
    if let Ok(mut asked) = ASKED.lock()
        && asked.len() < 64
        && asked.iter().all(|(p, _)| *p != player)
    {
        asked.push((player, doll_only));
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

pub(crate) fn waiting() -> Vec<u128> {
    let mut all = PACK_ASKED.lock().map(|q| q.clone()).unwrap_or_default();
    all.extend(ASKED.lock().iter().flat_map(|q| q.iter().map(|(p, _)| *p)));
    all.extend(STOCK_ASKED.lock().iter().flat_map(|q| q.iter().map(|(p, _)| *p)));
    all.extend(ITEM_ASKED.lock().iter().flat_map(|q| q.iter().map(|(p, _)| *p)));
    all
}

pub(crate) fn forget(player: u128) {
    PACK_ASKED.lock().ok().map(|mut q| q.retain(|p| *p != player));
    ASKED.lock().ok().map(|mut q| q.retain(|(p, _)| *p != player));
    STOCK_ASKED.lock().ok().map(|mut q| q.retain(|(p, _)| *p != player));
    ITEM_ASKED.lock().ok().map(|mut q| q.retain(|(p, _)| *p != player));
}

/// Doll items right-clicked in a slot of a player's open screen: who, and the menu's slot.
static ITEM_ASKED: Mutex<Vec<(u128, usize)>> = Mutex::new(Vec::new());

pub(crate) fn ask_item(player: u128, slot: usize) {
    if let Ok(mut q) = ITEM_ASKED.lock()
        && q.len() < 64
        && q.iter().all(|(p, _)| *p != player)
    {
        q.push((player, slot));
    }
}

/// What [`open_asked`] answers for a doll item whose menu is to open.
pub(crate) const MENU: &str = "menu";
/// How far from a chest its doll's menu stays open.
const BLOCK_REACH: f64 = 8.0;

/// Whether `stack`, a doll item, has a Shulk Chip in.
pub(crate) fn has_shulk_chip(stack: &DollStack) -> bool {
    crate::doll_for_item(&stack.item).is_some() && crate::extensions_in(stack).iter().flatten().any(|s| s.item == crate::SHULK_CHIP)
}

fn spot_place(host: &dyn ServerHost, player: u128, spot: &Spot) -> Option<mod_api::ItemPlace> {
    Some(match spot {
        Spot::Own(40) => mod_api::ItemPlace::PlayerSlot { player, slot: -106 },
        Spot::Own(slot) => mod_api::ItemPlace::PlayerSlot { player, slot: i32::try_from(*slot).ok()? },
        Spot::Block { dimension, pos, slot } => {
            mod_api::ItemPlace::BlockEntity { level: host.level(dimension)?, pos: *pos, side: None, slot: *slot }
        }
        Spot::Worn(_) | Spot::Ender(_) => return None,
    })
}

/// The one item at `spot` now.
fn at_spot(host: &mut dyn ServerHost, player: u128, spot: &Spot) -> Option<DollStack> {
    let stack = match spot {
        Spot::Worn(slot) => return worn_stack(host, player, *slot),
        Spot::Ender(slot) => host.player(player)?.ender_chest(host)?.into_iter().find(|(i, _)| i == slot)?.1,
        _ => spot_place(host, player, spot)?.stack(host)?,
    };
    DollStack::from_game(host, &stack).filter(|s| s.count == 1)
}

/// `new` in place of `was` at `spot` (None: nothing), or no change at all.
fn swap_spot(host: &mut dyn ServerHost, player: u128, spot: &Spot, was: &DollStack, new: Option<&DollStack>) -> Option<()> {
    use mod_api::HostTransaction;
    let new = match new {
        Some(n) => Some(n.to_game(host)?),
        None => None,
    };
    if let Spot::Ender(slot) = spot {
        return host.player(player)?.set_ender_chest_slot(host, *slot, new).ok();
    }
    if let Spot::Worn(slot) = spot {
        let holder = Holder::Player(player);
        let mut items = ACCESSORIES.get_existing(host, holder).ok()??;
        let place = items.get_mut(*slot)?;
        match new {
            Some(n) => place.as_mut()?.0 = ItemResource::of(&n),
            None => *place = None,
        }
        return ACCESSORIES.set(host, holder, items).ok();
    }
    let place = spot_place(host, player, spot)?;
    let old = ItemResource::of(&was.to_game(host)?);
    host.transaction(|host, tx| {
        if place.extract(host, tx, &old, 1) != 1 {
            return Err(());
        }
        match &new {
            Some(n) if place.insert(host, tx, &ItemResource::of(n), 1) != 1 => Err(()),
            _ => Ok(()),
        }
    })
    .ok()
}

/// Whether carrier `id`'s item is still where it was, as she left it. True for one that is no
/// carrier.
pub(crate) fn in_place(host: &mut dyn ServerHost, id: u32) -> bool {
    let Some((player, spot, held, doll)) =
        CARRIED.lock().ok().and_then(|c| c.get(&id).map(|c| (c.player, c.spot.clone(), c.held.clone(), c.doll)))
    else {
        return true;
    };
    match spot {
        Spot::Worn(slot) => on_back(host, player).iter().any(|(s, item)| *s == slot && item == doll.item),
        _ => at_spot(host, player, &spot).is_some_and(|now| held.contains(&now)),
    }
}

/// Whether `stack` is the very item carrier `id` stands for: she can't go in herself.
pub(crate) fn is_herself(id: u32, stack: &DollStack) -> bool {
    CARRIED.lock().is_ok_and(|c| {
        c.get(&id).is_some_and(|c| {
            c.held.iter().any(|h| {
                h.item == stack.item && (h.extra == stack.extra || crate::tag_in(h).is_some_and(|t| crate::tag_in(stack) == Some(t)))
            })
        })
    })
}

/// The doll item `player` right-clicked in their open screen, its carrier: hers to open with a
/// Shulk Chip in, and any doll's for one who [`crate::tend::worn_by`] answers for.
fn open_item(host: &mut dyn ServerHost, player: PlayerRef, index: usize) -> Option<u32> {
    use mod_api::MenuSlotBacking as Backing;
    let uuid = player.uuid();
    let menu = player.container_menu(host)?;
    let stack = DollStack::from_game(host, &menu.slot(host, index)??)?;
    let doll = crate::doll_for_item(&stack.item)?;
    if crate::tend::is_hers(&stack) || !(has_shulk_chip(&stack) || crate::tend::worn_by(uuid)) {
        return None;
    }
    let spot = match menu.slot_backing(host, index)? {
        Backing::Player(slot) if slot < 36 || slot == 40 => Spot::Own(slot as u32),
        Backing::Ender(slot) => Spot::Ender(slot as u32),
        Backing::BlockEntity { level, pos, slot } => Spot::Block { dimension: level.dimension_id().to_owned(), pos, slot },
        _ => {
            host.action_bar(uuid, mod_api::Text::literal(format!("{} : take me out of there first", doll.name)));
            return None;
        }
    };
    let now = at_spot(host, uuid, &spot).filter(|s| s.item == stack.item)?;
    let data = data_in(doll, uuid, &now);
    let old: Vec<u32> = CARRIED.lock().ok()?.iter().filter(|(_, c)| c.player == uuid).map(|(id, _)| *id).collect();
    for id in old {
        discard(host, id);
    }
    let dimension = player.level(host)?.dimension_id().to_owned();
    let at = player.entity().position(host)?;
    let mut nbt = doll_menu::stand_nbt();
    nbt.insert("CustomName".into(), Tag::String(doll.name.into()));
    let id = host.summon(&dimension, "minecraft:armor_stand", at, nbt)?;
    CARRIED.lock().ok()?.insert(id, Carried { player: uuid, spot, held: vec![now], doll, idle: 0 });
    if !save(host, Holder::Entity(id), data) {
        discard(host, id);
        return None;
    }
    if doll.name == goals::YUKARI
        && let Some(entity) = host.entity(id)
    {
        entity.add_tag(host, &crate::owner_tag(uuid));
    }
    Some(id)
}

/// Carrier `id`'s item, taken from where it is to be put down: with all her menu changed in it.
/// The carrier is gone then. None, and nothing changed, when the item is no longer there.
pub(crate) fn take_out(host: &mut dyn ServerHost, id: u32) -> Option<DollStack> {
    if !in_place(host, id) {
        return None;
    }
    let (player, spot) = CARRIED.lock().ok()?.get(&id).map(|c| (c.player, c.spot.clone()))?;
    let stack = at_spot(host, player, &spot)?;
    swap_spot(host, player, &spot, &stack, None)?;
    discard(host, id);
    Some(stack)
}

/// What `player` asked to open off their back: its carrier, and whose menu it is (her storage for a
/// name with no screen of her own).
pub(crate) fn open_asked(host: &mut dyn ServerHost, player: PlayerRef) -> Option<(u32, &'static str)> {
    let uuid = player.uuid();
    let item = ITEM_ASKED.lock().ok().and_then(|mut a| a.iter().position(|(p, _)| *p == uuid).map(|at| a.remove(at)));
    if let Some((_, slot)) = item {
        return open_item(host, player, slot).map(|id| (id, MENU));
    }
    let pack = PACK_ASKED.lock().ok().and_then(|mut a| a.iter().position(|p| *p == uuid).map(|at| a.remove(at)));
    if pack.is_some() {
        return tend_pack(host, player).map(|id| (id, ""));
    }
    let stock = STOCK_ASKED.lock().ok().and_then(|mut a| a.iter().position(|(p, _)| *p == uuid).map(|at| a.remove(at)));
    if let Some((_, id)) = stock {
        return (carried(id) == Some(uuid)).then_some((id, ""));
    }
    let doll_only = {
        let mut asked = ASKED.lock().ok()?;
        let at = asked.iter().position(|(p, _)| *p == uuid)?;
        asked.remove(at).1
    };
    if crate::OPEN.lock().is_ok_and(|o| o.contains_key(&uuid)) && host.menu_contents(uuid).is_some() {
        return None;
    }
    let sneaking = player.is_secondary_use_active(host) == Some(true);
    let worn = on_back(host, uuid);
    let Some((slot, item)) = opened(&worn, sneaking, doll_only).cloned() else {
        // Satori on their head, with nothing of theirs on the back that this press opens.
        if doll_only || !worn.iter().any(|(_, item)| item == BACKPACK) {
            crate::satori::asked(uuid);
        }
        return None;
    };
    let doll = menu_doll(&item)?;
    let own_screen = [goals::YUKARI, goals::JOON, goals::SATORI].contains(&doll.name);
    if own_screen && host.menu_contents(uuid).is_some() {
        host.close_menu(uuid);
    }
    if doll.name == goals::SATORI {
        crate::satori::asked(uuid);
        return None;
    }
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
    CARRIED.lock().ok()?.insert(id, Carried { player: uuid, spot: Spot::Worn(slot), held: Vec::new(), doll, idle: 0 });
    if DOLL.set(host, Holder::Entity(id), data).is_err() {
        discard(host, id);
        return None;
    }
    if doll.name == goals::YUKARI
        && let Some(entity) = host.entity(id)
    {
        entity.add_tag(host, &crate::owner_tag(uuid));
    }
    Some((id, if own_screen { doll.name } else { "" }))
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
        nickname: crate::name_in(doll, stack),
        tag: crate::tag_in(stack).unwrap_or(0),
        trades: crate::joon::trades_from_item(stack.container()),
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
        trades: data.trades.clone(),
        filter: data.filter.clone(),
        whitelist: data.whitelist,
        nickname: data.nickname.clone(),
        tag: data.tag,
    };
    let mut container =
        crate::belongings(&known).into_iter().next().and_then(|s| s.extra).map(|e| e.container).unwrap_or_default();
    // A name it takes from its own (anvil) name needs no marker beside it.
    if !stack.container().iter().any(|(i, _)| *i == crate::NAME_IN_ITEM) && crate::name_in(doll, stack) == data.nickname {
        container.retain(|(i, _)| *i != crate::NAME_IN_ITEM);
    }
    // Her mark stays, and the post she was picked up from.
    container.extend(stack.container().iter().filter(|(i, _)| [crate::tend::MARK_IN_ITEM, crate::posts::POST_IN_ITEM].contains(i)).cloned());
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
        let carried = CARRIED.lock().ok().and_then(|c| c.get(&id).map(|c| (c.player, c.spot.clone(), c.doll)));
        if let Some((player, spot, doll)) = carried {
            let wrote = match spot {
                Spot::Worn(slot) => write(host, player, slot, doll, &data),
                spot => write_spot(host, id, player, &spot, doll, &data),
            };
            if wrote.is_none() {
                return false;
            }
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

fn write_spot(host: &mut dyn ServerHost, id: u32, player: u128, spot: &Spot, doll: &'static Doll, data: &DollData) -> Option<()> {
    let held = CARRIED.lock().ok()?.get(&id)?.held.clone();
    let was = at_spot(host, player, spot).filter(|s| held.contains(s))?;
    let new = stack_with(&was, doll, data);
    if new == was {
        return Some(());
    }
    swap_spot(host, player, spot, &was, Some(&new))?;
    // As it reads back, which is what it is compared with.
    let now = at_spot(host, player, spot)?;
    if let Some(c) = CARRIED.lock().ok()?.get_mut(&id) {
        let first = c.held.first().cloned();
        c.held = first.into_iter().chain([was, now]).collect();
        c.held.dedup();
    }
    Some(())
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
    let carriers: Vec<(u32, u128, Spot, &'static Doll)> = match CARRIED.lock() {
        Ok(c) if !c.is_empty() => c.iter().map(|(id, c)| (*id, c.player, c.spot.clone(), c.doll)).collect(),
        _ => return,
    };
    for (id, player, spot, doll) in carriers {
        let selling = doll.name == goals::JOON && crate::joon_play::shows(id);
        let backs = crate::OPEN.lock().is_ok_and(|o| o.get(&player).is_some_and(|(d, _)| *d == id)) || doll_menu::backs(id);
        let shown = backs && host.menu_contents(player).is_some();
        // Taken off (a death, a command) while open: the screen goes with it.
        let near = match &spot {
            Spot::Block { dimension, pos, .. } => host.player(player).is_some_and(|p| {
                p.level(host).is_some_and(|l| l.dimension_id() == dimension.as_str())
                    && p.entity().position(host).is_some_and(|at| {
                        (0..3).map(|i| (f64::from(pos[i]) + 0.5 - at[i]).powi(2)).sum::<f64>() <= BLOCK_REACH * BLOCK_REACH
                    })
            }),
            _ => true,
        };
        if near
            && !matches!(spot, Spot::Worn(_))
            && let Some(now) = at_spot(host, player, &spot)
            && let Some(c) = CARRIED.lock().ok().as_mut().and_then(|c| c.get_mut(&id))
            && c.held.contains(&now)
        {
            c.held = vec![now];
        }
        if !near || !in_place(host, id) {
            if shown {
                host.close_menu(player);
            } else {
                discard(host, id);
                continue;
            }
        }
        let idle = match CARRIED.lock().ok().as_mut().and_then(|c| c.get_mut(&id)) {
            Some(c) => {
                c.idle = if shown || selling { 0 } else { c.idle + 1 };
                c.idle
            }
            None => continue,
        };
        if idle > patience(doll) {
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
    let ours = carried(id).is_some();
    // Yukari's, taken along through a gap to another level: a new entity there, and no one's.
    if !ours
        && TICKS.load(std::sync::atomic::Ordering::Relaxed) % 20 == 0
        && let Some(entity) = host.entity(id)
        && entity.tags(host).is_some_and(|t| t.iter().any(|t| t == doll_menu::STAND_TAG) && t.iter().any(|t| t.starts_with("alice_dolls.owner.")))
    {
        entity.remove(host, mod_api::RemovalReason::Discarded);
    }
    ours
}

pub(crate) fn put_back(host: &mut dyn ServerHost, player: u128, stack: &DollStack) -> bool {
    let holder = Holder::Player(player);
    let Ok(Some(mut items)) = ACCESSORIES.get_existing(host, holder) else { return false };
    let Some(game) = stack.to_game(host) else { return false };
    for slot in BACK {
        let Some(Some(place)) = items.get(slot) else { continue };
        let theirs = place.0.to_stack(1).and_then(|g| DollStack::from_game(host, &g)).is_some_and(|s| crate::tend::is_hers(&s));
        if theirs {
            if let Some(Some(place)) = items.get_mut(slot) {
                place.0 = ItemResource::of(&game);
            }
            return ACCESSORIES.set(host, holder, items).is_ok();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dolls_sort_into_the_second_back_slot() {
        assert!(sorted_back(Some(true), None), "a doll in the first moves over");
        assert!(sorted_back(Some(true), Some(false)), "swapping with a backpack");
        assert!(sorted_back(None, Some(false)), "a backpack in the second moves back");
        assert!(!sorted_back(Some(false), Some(true)), "already right");
        assert!(!sorted_back(Some(true), Some(true)), "two dolls: left as they are");
        assert!(!sorted_back(None, Some(true)));
    }

    fn worn(items: &[&str]) -> Vec<(usize, String)> {
        BACK.into_iter().zip(items).map(|(slot, item)| (slot, (*item).to_owned())).collect()
    }

    #[test]
    fn the_key_opens_the_first_worn_storage_and_sneaking_the_other() {
        let russia = crate::doll_named(goals::RUSSIA).unwrap().item;
        let shanghai = crate::doll_named(goals::SHANGHAI).unwrap().item;
        let both = worn(&[russia, BACKPACK]);
        assert_eq!(opened(&both, false, false).unwrap().0, BACK[0]);
        assert!(opened(&both, true, false).is_none(), "sneaking: the backpack, which its own mod opens");
        assert_eq!(opened(&both, true, true).unwrap().0, BACK[0]);
        // The doll comes first wherever the backpack is.
        assert_eq!(opened(&worn(&[BACKPACK, russia]), false, false).unwrap().0, BACK[1]);
        for name in [goals::MOSCOW, goals::YUKARI, goals::JOON, goals::SATORI] {
            let item = crate::doll_named(name).unwrap().item;
            assert_eq!(opened(&worn(&[BACKPACK, item]), false, false).unwrap().1, item);
            let two = worn(&[item, russia]);
            assert_eq!(opened(&two, true, false).unwrap().1, russia);
        }
        // A doll with no storage to open is passed over.
        let second = worn(&[shanghai, russia]);
        assert_eq!(opened(&second, false, false).unwrap().0, BACK[1]);
        assert!(opened(&worn(&[shanghai, "minecraft:elytra"]), false, false).is_none());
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
        assert_eq!([goals::HORAI, goals::DIAMOND_HORAI, goals::NETHERITE_HORAI].map(haste), [Some(1), Some(2), Some(2)]);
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
