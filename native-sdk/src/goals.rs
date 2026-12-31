//! State and rules shared by the doll interaction hooks and the engine goals.
use crate::stacks::DollStack as ItemStack;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

/// The doll mob's entity type, from the assets mod.
pub const DOLL_TYPE: &str = "alice_dolls:doll";

/// The names that make a doll mob which doll. The api crate uses these too.
pub const SHANGHAI: &str = "Shanghai Doll";
pub const HORAI: &str = "Horai Doll";
pub const DIAMOND_HORAI: &str = "Diamond Horai Doll";
pub const NETHERITE_HORAI: &str = "Netherite Horai Doll";
pub const OOEDO: &str = "Ooedo Doll";
pub const GERMANY: &str = "Germany Doll";
pub const LONDON: &str = "London Doll";
pub const RUSSIA: &str = "Russia Doll";
pub const GRAND_GUIGNOL: &str = "Grand Guignol Doll";
pub const MARISA: &str = "Marisa Doll";
pub const REIMU: &str = "Reimu Doll";
pub const AYA: &str = "Aya Doll";
pub const WAKASAGI: &str = "Wakasagi Doll";
pub const GOLIATH: &str = "Goliath Doll";
pub const NETHERITE_GOLIATH: &str = "Netherite Goliath Doll";
pub const YUUKA: &str = "Yuuka Doll";
pub const MOSCOW: &str = "Moscow Doll";
pub const YUKARI: &str = "Yukari Doll";
pub const PATCHOULI: &str = "Patchouli Doll";
pub const ALICE: &str = "Alice Doll";
pub const JOON: &str = "Joon Doll";
pub const EIRIN: &str = "Eirin Doll";
pub const NITORI: &str = "Nitori Doll";
pub const SATORI: &str = "Satori Doll";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Joon trades: she follows, keeps her stock untouched, and does nothing else.
    Joon,
    Shanghai,
    Horai,
    Ooedo,
    Germany,
    London,
    Russia,
    GrandGuignol,
    Marisa,
    Reimu,
    Aya,
    Wakasagi,
    Goliath,
    NetheriteGoliath,
    Yuuka,
    Yukari,
    Patchouli,
    Alice,
    /// Eirin heals: her owner, and the other dolls of her owner's.
    Eirin,
    /// Nitori builds her owner's Horizonmatica placements, on power from her battery.
    Nitori,
}

/// Each doll's `getSpeed` next to the base doll's 0.28: Aya is quicker, Yuuka and Wakasagi slower.
pub fn speed_factor(kind: Kind) -> f64 {
    match kind {
        Kind::Aya => 0.32 / 0.28,
        Kind::Yuuka => 0.24 / 0.28,
        Kind::Wakasagi => 0.22 / 0.28,
        // The Netherite Goliath is a quarter quicker on its feet.
        Kind::NetheriteGoliath => 1.25,
        // Patchouli is slow on her feet: two thirds of a doll's pace.
        Kind::Patchouli => 2.0 / 3.0,
        // Russia and Moscow (one kind) run twice as fast to wherever they are going.
        Kind::Russia => 2.0,
        _ => 1.0,
    }
}

pub const STANDBY: u8 = 0;
pub const PATROL: u8 = 1;
pub const FOLLOW: u8 = 2;
pub const RIDE: u8 = 3;
/// The Diamond and Netherite Horai's ore hunt: off to the nearest diamonds and ancient debris.
pub const SECRET: u8 = 4;
/// Its second step: every ore, not only diamonds and ancient debris.
pub const SECRET_ALL: u8 = 5;

/// Reimu's other mode: patrol, at twice the damage and twice the sight.
pub const STRONG_PATROL: u8 = 9;
/// Marisa's other mode: on the head, at twice the damage and twice the range and sight.
pub const STRONG_RIDE: u8 = 10;

/// The everyday mode that `mode` works as: the strong ones are patrol and riding, and more.
pub fn base_mode(mode: u8) -> u8 {
    match mode {
        STRONG_PATROL => PATROL,
        STRONG_RIDE => RIDE,
        _ => mode,
    }
}

/// How many times its usual damage, range and sight doll `id` has: two in a strong mode.
pub fn strength(id: u32) -> f64 {
    if state(id).is_some_and(|s| s.enabled && s.strong) { 2.0 } else { 1.0 }
}

pub const FOLLOW_START: f64 = 3.0;
pub const FOLLOW_STOP: f64 = 1.5;
pub const TELEPORT_FROM: f64 = 12.0;
/// `searchRange` and `searchHeight`: how far a doll notices anything.
pub const SEARCH_RANGE: f64 = 16.0;
pub const SEARCH_HEIGHT: f64 = 8.0;
/// A stone sword's hit (the original's `attackStrength` was 2), and the 9.0 its squared reach is
/// compared with.
pub const ATTACK_STRENGTH: f32 = 5.0;
/// The punch of a doll with nothing to strike with.
pub const PUNCH: f32 = 2.0;

/// What a doll of `kind` strikes with when it stands up for someone: a tool's blow, or a punch.
pub fn blow_of(kind: Option<Kind>) -> f32 {
    if matches!(
        kind,
        Some(Kind::Ooedo | Kind::London | Kind::Russia | Kind::Wakasagi | Kind::GrandGuignol | Kind::Eirin | Kind::Nitori)
    ) {
        PUNCH
    } else {
        ATTACK_STRENGTH
    }
}
pub const REACH_SQR: f64 = 6.25;
/// How far a fighting doll strikes: seven blocks across.
pub const ATTACK_REACH_SQR: f64 = 49.0;
/// How often a doll looks for a target, re-paths to it, and can strike it, in ticks.
pub const SCAN_EVERY: i64 = 10;
pub const PATH_EVERY: i64 = 5;
pub const HIT_EVERY: i64 = 12;
/// How far from its owner a following doll defends.
pub const OWNER_GUARD: f64 = 12.0;
/// Ticks without seeing its target before a doll gives up.
pub const LOST_AFTER: i32 = 60;
/// A doll moves 35% faster than its type's base speed (a chicken's, 0.25).
pub const SPEED_SCALE: f64 = 1.35;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DollState {
    /// Its everyday mode (`base_mode`), and whether it is the strong kind of it.
    pub mode: u8,
    pub strong: bool,
    pub enabled: bool,
    /// The owner's UUID.
    pub owner: u128,
}

/// A doll's item (`alice_dolls:*_doll`): the item hooks keep these from being destroyed.
pub fn is_doll_item(item: &str) -> bool {
    item.starts_with("alice_dolls:") && item.ends_with("_doll")
}

pub static STATES: LazyLock<Mutex<HashMap<u32, DollState>>> = LazyLock::new(Default::default);
pub static MESSAGES: Mutex<Vec<(u32, u8, String)>> = Mutex::new(Vec::new());
/// Sheep a doll can still shear: nothing another mob's goal can read says so.
pub static SHEARABLE: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);
/// Sheep a doll has just sheared: a goal cannot change another mob, so the sheep does it itself.
pub static SHEARED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// The api crate's word on a doll. A mob is only a doll once this has named it.
pub fn set_state(id: u32, mode: u8, enabled: bool, owner: u128) {
    if let Ok(mut states) = STATES.lock() {
        states.insert(id, DollState { mode: base_mode(mode), strong: base_mode(mode) != mode, enabled, owner });
    }
}

/// What dolls have said since the last call: the doll, the chat level it needs, and the text.
pub fn take_messages() -> Vec<(u32, u8, String)> {
    MESSAGES.lock().map(|mut m| std::mem::take(&mut *m)).unwrap_or_default()
}

pub fn say(id: u32, level: u8, text: impl Into<String>) {
    if let Ok(mut messages) = MESSAGES.lock() {
        messages.push((id, level, text.into()));
    }
}

/// Each doll's inventory while the game runs. The api crate saves it and puts it here; the goals
/// that use it (Russia's torches and pickings, Yuuka's seeds) change it here and mark it changed.
pub static INVENTORIES: LazyLock<Mutex<HashMap<u32, Vec<Option<ItemStack>>>>> = LazyLock::new(Default::default);
pub static CHANGED: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

/// The api crate's copy of doll `id`'s inventory.
/// Whether doll `id` is riding on its owner's head.
pub fn riding(id: u32) -> bool {
    state(id).is_some_and(|s| s.mode == RIDE && s.enabled)
}

pub fn put_inventory(id: u32, items: Vec<Option<ItemStack>>) {
    if let Ok(mut all) = INVENTORIES.lock() {
        all.insert(id, items);
    }
}

pub fn inventory(id: u32) -> Option<Vec<Option<ItemStack>>> {
    INVENTORIES.lock().ok()?.get(&id).cloned()
}

/// The inventories the goals changed since the last call, for the api crate to save.
pub fn take_inventory_changes() -> Vec<(u32, Vec<Option<ItemStack>>)> {
    let ids: Vec<u32> = CHANGED.lock().map(|mut c| c.drain().collect()).unwrap_or_default();
    ids.into_iter().filter_map(|id| Some((id, inventory(id)?))).collect()
}

/// Changes doll `id`'s inventory, unless its owner has it open in a chest screen.
pub fn edit_inventory<R>(id: u32, f: impl FnOnce(&mut Vec<Option<ItemStack>>) -> R) -> Option<R> {
    if chest_open() == Some(id) {
        return None;
    }
    let mut all = INVENTORIES.lock().ok()?;
    let items = all.get_mut(&id)?;
    let r = f(items);
    drop(all);
    if let Ok(mut changed) = CHANGED.lock() {
        changed.insert(id);
    }
    Some(r)
}

/// Whether doll `id` holds an item `wanted` accepts, and which.
pub fn holds(id: u32, wanted: impl Fn(&str) -> bool) -> Option<Arc<str>> {
    inventory(id)?.into_iter().flatten().find(|s| s.count > 0 && wanted(&s.item)).map(|s| Arc::from(s.item))
}

/// How many `item` doll `id` carries.
pub fn count_of(id: u32, item: &str) -> u32 {
    inventory(id).map_or(0, |items| items.iter().flatten().filter(|s| &*s.item == item).map(|s| s.count.max(0) as u32).sum())
}

/// Takes one `item` out of doll `id`'s inventory: false when it had none.
pub fn take_one(id: u32, item: &str) -> bool {
    edit_inventory(id, |items| {
        for slot in items.iter_mut() {
            if let Some(s) = slot
                && &*s.item == item
                && s.count > 0
            {
                s.count -= 1;
                if s.count == 0 {
                    *slot = None;
                }
                return true;
            }
        }
        false
    })
    .unwrap_or(false)
}

// ---- Favour ----

/// Each doll's favour level, as the api crate works it out from its points.
pub static LEVELS: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);

pub fn set_level(id: u32, level: u32) {
    if let Ok(mut l) = LEVELS.lock() {
        if level == 0 {
            l.remove(&id);
        } else {
            l.insert(id, level);
        }
    }
}

pub fn level_of(id: u32) -> u32 {
    LEVELS.lock().ok().and_then(|l| l.get(&id).copied()).unwrap_or(0)
}

/// How many jobs done earn a doll its love for work: every 20 blocks dug or chopped, crops tended,
/// fish caught, torches placed or blows landed.
pub const JOBS_PER_LOVE: u32 = 20;

/// Each doll's jobs done towards its next love for work.
pub static JOBS: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);
/// The dolls that have just done another twenty, for the api crate to give love to.
pub static WORKED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Doll `id` did one job.
pub fn worked(id: u32) {
    let Ok(mut jobs) = JOBS.lock() else { return };
    let n = jobs.entry(id).or_default();
    *n += 1;
    if *n >= JOBS_PER_LOVE {
        *n = 0;
        if let Ok(mut w) = WORKED.lock() {
            w.push(id);
        }
    }
}

/// The dolls that did another twenty jobs since the last call, once for each twenty.
pub fn take_worked() -> Vec<u32> {
    WORKED.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default()
}

/// The dolls that have just dug a quarry down to bedrock, for the api crate to give love to, and
/// whether it was a giga quarry.
pub static QUARRIED: Mutex<Vec<(u32, bool)>> = Mutex::new(Vec::new());

pub fn quarried(id: u32, giga: bool) {
    if let Ok(mut q) = QUARRIED.lock() {
        q.push((id, giga));
    }
}

/// The dolls that finished a quarry since the last call, once for each, and whether it was a giga one.
pub fn take_quarried() -> Vec<(u32, bool)> {
    QUARRIED.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

/// The dolls that have just dug out a prize: a diamond in a Netherite Horai's quarry, or a diamond
/// or ancient debris on the ore hunt. Once for each.
pub static PRIZES: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub fn prize(id: u32) {
    if let Ok(mut p) = PRIZES.lock() {
        p.push(id);
    }
}

/// The prizes dug since the last call, one entry for each.
pub fn take_prizes() -> Vec<u32> {
    PRIZES.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default()
}

pub fn is_diamond(name: &str) -> bool {
    matches!(short(name), "diamond_ore" | "deepslate_diamond_ore")
}

/// The dolls that do nothing yet (Alice): never a rescuer either.
pub static IDLE: LazyLock<Mutex<std::collections::HashSet<u32>>> = LazyLock::new(Default::default);

pub fn idle(id: u32) -> bool {
    IDLE.lock().is_ok_and(|i| i.contains(&id))
}

/// An attack at `level`: each level adds 3, then 7% more of all of it.
pub fn levelled_attack(base: f32, level: u32) -> f32 {
    (0..level).fold(base, |d, _| (d + 3.0) * 1.07)
}

/// Health at `level`: each level adds 5, then 5% more of all of it.
pub fn levelled_health(base: f32, level: u32) -> f32 {
    (0..level).fold(base, |h, _| (h + 5.0) * 1.05)
}

/// How much better a doll at `level` does its work: a tenth more a level, compounded.
pub fn level_boost(level: u32) -> f64 {
    1.1f64.powi(level.min(60) as i32)
}

pub fn attack(id: u32, base: f32) -> f32 {
    if base <= 0.0 { base } else { levelled_attack(base, level_of(id)) * owner_harm(id) }
}

/// How much harder each owner's dolls hit now (Alice's Grimoire in hand, `summons`).
static OWNER_HARM: LazyLock<Mutex<HashMap<u128, f32>>> = LazyLock::new(Default::default);

pub fn set_owner_harm(by: HashMap<u128, f32>) {
    if let Ok(mut h) = OWNER_HARM.lock() {
        *h = by;
    }
}

fn owner_harm(id: u32) -> f32 {
    let Some(owner) = state(id).map(|s| s.owner) else { return 1.0 };
    OWNER_HARM.lock().ok().and_then(|h| h.get(&owner).copied()).unwrap_or(1.0)
}

/// The phantom dolls Alice's Grimoire has out (`summons`).
static SUMMONED: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

pub fn set_summoned(id: u32, on: bool) {
    if let Ok(mut s) = SUMMONED.lock() {
        if on {
            s.insert(id);
        } else {
            s.remove(&id);
        }
    }
}

pub fn summoned(id: u32) -> bool {
    SUMMONED.lock().is_ok_and(|s| s.contains(&id))
}

pub fn boost(id: u32) -> f64 {
    level_boost(level_of(id))
}

/// A blast's power, which sets both its damage and its reach: a tenth more a level, and half a
/// point more, up to a wither's charged blast and a bit (12).
pub fn blast(id: u32, base: f32) -> f32 {
    let level = level_of(id);
    ((base + 0.5 * level as f32) * level_boost(level) as f32).min(12.0)
}

/// `ticks`, done `boost` times as fast.
pub fn quicker(ticks: i32, boost: f64) -> i32 {
    (f64::from(ticks) / boost.max(1.0)).round() as i32
}

// ---- Eating ----

/// What a doll eats, and the health it gives back: the food's nutrition, as vanilla fills hunger.
/// Rotten flesh too, which can't make a doll sick. Food that hurts or misleads (spider eyes,
/// pufferfish, poisonous potatoes, chorus fruit, suspicious stew) a doll won't touch.
pub const FOODS: [(&str, f32); 34] = [
    ("minecraft:apple", 4.0),
    ("minecraft:baked_potato", 5.0),
    ("minecraft:beetroot", 1.0),
    ("minecraft:beetroot_soup", 6.0),
    ("minecraft:bread", 5.0),
    ("minecraft:carrot", 3.0),
    ("minecraft:cooked_beef", 8.0),
    ("minecraft:cooked_chicken", 6.0),
    ("minecraft:cooked_cod", 5.0),
    ("minecraft:cooked_mutton", 6.0),
    ("minecraft:cooked_porkchop", 8.0),
    ("minecraft:cooked_rabbit", 5.0),
    ("minecraft:cooked_salmon", 6.0),
    ("minecraft:cookie", 2.0),
    ("minecraft:dried_kelp", 1.0),
    ("minecraft:enchanted_golden_apple", 20.0),
    ("minecraft:golden_apple", 10.0),
    ("minecraft:golden_carrot", 6.0),
    ("minecraft:glow_berries", 2.0),
    ("minecraft:honey_bottle", 6.0),
    ("minecraft:melon_slice", 2.0),
    ("minecraft:mushroom_stew", 6.0),
    ("minecraft:potato", 1.0),
    ("minecraft:pumpkin_pie", 8.0),
    ("minecraft:rabbit_stew", 10.0),
    ("minecraft:sweet_berries", 2.0),
    ("minecraft:beef", 3.0),
    ("minecraft:chicken", 2.0),
    ("minecraft:porkchop", 3.0),
    ("minecraft:mutton", 2.0),
    ("minecraft:rabbit", 3.0),
    ("minecraft:cod", 2.0),
    ("minecraft:salmon", 2.0),
    ("minecraft:rotten_flesh", 4.0),
];

pub fn food_heal(item: &str) -> Option<f32> {
    FOODS.iter().find(|(f, _)| *f == item).map(|(_, h)| *h)
}

/// The harm of `kind` is a blow by hand: the only harm of its own owner's a doll takes.
pub fn by_hand(kind: &str) -> bool {
    matches!(kind.strip_prefix("minecraft:").unwrap_or(kind), "player_attack" | "mace_smash" | "spear")
}

/// Dolls that ate since the last call, where, how much the food heals, and whether it earns love,
/// for the api crate to play the sound and add the love.
pub static ATE: Mutex<Vec<(u32, [f64; 3], f32, bool)>> = Mutex::new(Vec::new());

pub fn take_eaten() -> Vec<(u32, [f64; 3], f32, bool)> {
    ATE.lock().map(|mut a| std::mem::take(&mut *a)).unwrap_or_default()
}

/// Dolls their own owner has hit and that aren't whole again: food eaten to heal that earns no love.
pub static OWNER_HURT: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

/// Doll `id` was hit by its owner.
pub fn owner_hurt(id: u32) {
    if let Ok(mut h) = OWNER_HURT.lock() {
        h.insert(id);
    }
}

pub fn hurt_by_owner(id: u32) -> bool {
    OWNER_HURT.lock().is_ok_and(|h| h.contains(&id))
}

/// The doll whose inventory its owner has open in a chest menu: while it is open its items are the
/// menu's, and nothing else may change them.
pub static CHEST_CLOSED: Mutex<Vec<(u32, Vec<Option<ItemStack>>)>> = Mutex::new(Vec::new());
pub static CHEST_OPEN: Mutex<Option<u32>> = Mutex::new(None);

pub fn set_chest_open(id: Option<u32>) {
    if let Ok(mut open) = CHEST_OPEN.lock() {
        *open = id;
    }
}

/// The doll inventory menu closed, holding `items`, for the api crate to save on its next tick.
pub fn chest_closed(id: u32, items: Vec<Option<ItemStack>>) {
    if let Ok(mut open) = CHEST_OPEN.lock()
        && *open == Some(id)
    {
        *open = None;
    }
    if let Ok(mut closed) = CHEST_CLOSED.lock() {
        closed.push((id, items));
    }
}

/// The doll inventories closed since the last call, for the api crate to save.
pub fn take_chest_closed() -> Vec<(u32, Vec<Option<ItemStack>>)> {
    CHEST_CLOSED.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default()
}

pub fn chest_open() -> Option<u32> {
    *CHEST_OPEN.lock().ok()?
}

/// The dropped item each Russia doll is after, found by the api crate (which can see item
/// entities; a mob's goals cannot).
pub static ITEM_TARGETS: LazyLock<Mutex<HashMap<u32, [f64; 3]>>> = LazyLock::new(Default::default);

pub fn set_item_target(id: u32, at: Option<[f64; 3]>) {
    if let Ok(mut targets) = ITEM_TARGETS.lock() {
        match at {
            Some(at) => targets.insert(id, at),
            None => targets.remove(&id),
        };
    }
}

pub fn item_target(id: u32) -> Option<[f64; 3]> {
    ITEM_TARGETS.lock().ok()?.get(&id).copied()
}

pub fn state(id: u32) -> Option<DollState> {
    STATES.lock().ok()?.get(&id).copied()
}

/// Mounts players ride that the mob world can't tell from other mobs (a Magic Brooms broom is a
/// wandering trader underneath): the api crate names them.
pub static MOUNTS: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

pub fn spare_mount(id: u32) {
    if let Ok(mut m) = MOUNTS.lock() {
        m.insert(id);
    }
}

/// Who rides each of [`MOUNTS`] now.
static RIDERS: LazyLock<Mutex<HashMap<u32, u128>>> = LazyLock::new(Default::default);

pub fn set_rider(mount: u32, rider: Option<u128>) {
    if let Ok(mut r) = RIDERS.lock() {
        match rider {
            Some(rider) => r.insert(mount, rider),
            None => r.remove(&mount),
        };
    }
}

/// Brooms an orb struck: they take no harm, so their riders are thrown off in the broom's tick.
static STRUCK: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

pub fn strike_mount(mount: u32) {
    if let Ok(mut s) = STRUCK.lock() {
        s.insert(mount);
    }
}

pub fn take_struck(mount: u32) -> bool {
    STRUCK.lock().is_ok_and(|mut s| s.remove(&mount))
}

/// Players the dolls in their other mode never attack.
static LEFT_ALONE: LazyLock<Mutex<HashSet<u128>>> = LazyLock::new(Default::default);

pub fn leave_alone(player: u128, on: bool) {
    if let Ok(mut l) = LEFT_ALONE.lock() {
        if on {
            l.insert(player);
        } else {
            l.remove(&player);
        }
    }
}

fn left_alone(player: u128) -> bool {
    LEFT_ALONE.lock().is_ok_and(|l| l.contains(&player))
}

/// Whether doll `id`, in the mode she is in, never attacks `player`, whatever they did.
pub fn leaves_alone(id: u32, player: u128) -> bool {
    left_alone(player) && state(id).is_some_and(|s| s.strong || s.mode == SNIPE)
}

/// Whether `mount` is ridden by a player other than `owner`. A parked one is nobody's to say.
pub fn ridden_by_other(mount: u32, owner: u128) -> bool {
    RIDERS.lock().is_ok_and(|r| r.get(&mount).is_some_and(|rider| *rider != owner && !left_alone(*rider)))
}

pub fn is_doll(id: u32) -> bool {
    state(id).is_some()
}

// ---- Owners ----

/// A doll's owner as the api crate saw them on the server this tick. On a server the mob world shows
/// each mob only the player nearest it, who need not be its owner: a doll follows, rides and quarries
/// by its owner, wherever they stand, never by whoever is closest.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OwnerSeen {
    pub position: [f64; 3],
    pub eye: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    /// Where they look, a unit vector.
    pub look: [f64; 3],
    pub sneaking: bool,
    pub spectator: bool,
    /// [`dimension_code`] of the level they are in.
    pub dimension: u8,
}

pub static OWNERS: LazyLock<Mutex<HashMap<u128, OwnerSeen>>> = LazyLock::new(Default::default);

/// Every player on the server, by UUID, as they are this tick: the api crate's word.
pub fn set_owners(owners: Vec<(u128, OwnerSeen)>) {
    if let Ok(mut o) = OWNERS.lock() {
        o.clear();
        o.extend(owners);
    }
}

/// The players in the air under their Gensokyo Flight heart, whose followers fly after them.
static HEART_FLYERS: LazyLock<Mutex<HashSet<u128>>> = LazyLock::new(Default::default);

pub fn set_heart_flyers(all: HashSet<u128>) {
    if let Ok(mut f) = HEART_FLYERS.lock() {
        *f = all;
    }
}

pub fn heart_flying(owner: u128) -> bool {
    HEART_FLYERS.lock().is_ok_and(|f| f.contains(&owner))
}

/// The dolls that fly behind each owner, and the age of the level when each was last there.
static FLOCKS: LazyLock<Mutex<HashMap<u128, std::collections::BTreeMap<u32, i64>>>> = LazyLock::new(Default::default);
/// Ticks after which a doll no longer heard of leaves its place to the next.
const FLOCK_FORGETS: i64 = 40;

/// Doll `id` flies behind `owner` now: its place among them, from 0.
pub fn flock_place(owner: u128, id: u32, now: i64) -> usize {
    let Ok(mut f) = FLOCKS.lock() else { return 0 };
    let flock = f.entry(owner).or_default();
    flock.insert(id, now);
    flock.retain(|_, t| (now - *t).abs() <= FLOCK_FORGETS);
    flock.keys().position(|i| *i == id).unwrap_or(0)
}

/// Whether doll `id` flies behind its owner now.
pub fn escorting(id: u32) -> bool {
    ESCORTS.lock().is_ok_and(|e| e.contains(&id))
}

static ESCORTS: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

pub fn set_escorting(id: u32, on: bool) {
    if let Ok(mut e) = ESCORTS.lock() {
        if on {
            e.insert(id);
        } else {
            e.remove(&id);
        }
    }
}

/// How many fly side by side, how far apart, how far the first row is behind, and each next one.
const ROW: usize = 5;
const APART: f64 = 1.4;
const BEHIND: f64 = 2.6;
const ROWS_APART: f64 = 1.5;
/// How far a doll may fall back before it is put in its place.
pub const FLOCK_LOST: f64 = 16.0;

/// Where the `place`th doll flies: in rows behind an owner who goes (or, hanging still, looks)
/// that way, the middle first and the outer ones farther back.
pub fn flock_spot(owner: &OwnerSeen, place: usize) -> [f64; 3] {
    let [vx, _, vz] = owner.velocity;
    let speed = vx.hypot(vz);
    let (dx, dz) = if speed > 0.15 {
        (vx / speed, vz / speed)
    } else {
        let (sin, cos) = f64::from(owner.yaw).to_radians().sin_cos();
        (-sin, cos)
    };
    let (row, n) = (place / ROW, place % ROW);
    let out = n.div_ceil(2) as f64;
    let side = if n % 2 == 1 { -out } else { out } * APART;
    let back = BEHIND + row as f64 * ROWS_APART + out * 0.5;
    [owner.position[0] - dx * back - dz * side, owner.position[1] + 0.3, owner.position[2] - dz * back + dx * side]
}

/// How a doll at `at` moves this tick to keep to `spot`: along with its owner, and closing the gap.
pub fn flock_step(at: [f64; 3], spot: [f64; 3], owner_velocity: [f64; 3]) -> [f64; 3] {
    let gap = [0, 1, 2].map(|i| spot[i] - at[i]);
    let v = [0, 1, 2].map(|i| owner_velocity[i] + gap[i] * 0.2);
    let len = |v: [f64; 3]| v.iter().map(|c| c * c).sum::<f64>().sqrt();
    let most = len(owner_velocity) + 0.7;
    let l = len(v);
    if l > most { v.map(|c| c * most / l) } else { v }
}

/// 0 the overworld, 1 the nether, 2 the end, 3 any other level (which a mob world can't tell apart).
pub fn dimension_code(name: &str) -> u8 {
    match name {
        "minecraft:overworld" => 0,
        "minecraft:the_nether" => 1,
        "minecraft:the_end" => 2,
        _ => 3,
    }
}

/// A player's UUID from its four ints, most significant first (`UUIDUtil.uuidFromIntArray`).
pub fn uuid_of(ints: [i32; 4]) -> u128 {
    ints.iter().fold(0u128, |acc, &i| (acc << 32) | u128::from(i as u32))
}

/// Where a player looks, from their yaw and pitch in degrees (`Entity.calculateViewVector`).
pub fn look_of(yaw: f32, pitch: f32) -> [f64; 3] {
    let (y, p) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    [-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()]
}


pub static GUARDED: LazyLock<Mutex<HashMap<u32, u128>>> = LazyLock::new(Default::default);
/// Where each of those owners is, as the api crate last saw them.
pub static OWNER_AT: LazyLock<Mutex<HashMap<u128, [f64; 3]>>> = LazyLock::new(Default::default);

pub fn guard(skeleton: u32, owner: u128) {
    if let Ok(mut g) = GUARDED.lock() {
        g.insert(skeleton, owner);
    }
}

/// The owners whose skeletons are about, for the api crate to say where they are.
pub fn guarded_owners() -> Vec<u128> {
    let mut v: Vec<u128> = GUARDED.lock().map(|g| g.values().copied().collect()).unwrap_or_default();
    v.sort_unstable();
    v.dedup();
    v
}

pub fn set_owner_at(owner: u128, at: Option<[f64; 3]>) {
    if let Ok(mut o) = OWNER_AT.lock() {
        match at {
            Some(at) => o.insert(owner, at),
            None => o.remove(&owner),
        };
    }
}

/// The Goliath dolls about: hostile mobs may go for them.
pub static GOLIATHS: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);
/// The form (its name) each doll's jobs were last set for.
pub static GOALS_FORM: LazyLock<Mutex<HashMap<u32, String>>> = LazyLock::new(Default::default);

/// The mobs a Goliath struck: which Goliath, and when it last did.
pub static GOLIATH_STRUCK: LazyLock<Mutex<HashMap<u32, (u32, std::time::Instant)>>> = LazyLock::new(Default::default);

/// The mobs a Goliath struck that let it be (two in three): no second roll for half a minute.
pub static GOLIATH_SPARED: LazyLock<Mutex<HashMap<u32, std::time::Instant>>> = LazyLock::new(Default::default);

/// Goliath `goliath` struck mob `mob`: one time in three the mob turns on it.
pub fn goliath_struck(mob: u32, goliath: u32) {
    let roll = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos()) % 3 == 0;
    goliath_struck_rolled(mob, goliath, roll);
}

pub fn goliath_struck_rolled(mob: u32, goliath: u32, turns: bool) {
    let known = GOLIATH_STRUCK.lock().is_ok_and(|s| s.get(&mob).is_some_and(|(_, at)| at.elapsed() < GRUDGE));
    let spared = GOLIATH_SPARED.lock().is_ok_and(|s| s.get(&mob).is_some_and(|at| at.elapsed() < GRUDGE));
    if !known && spared {
        return;
    }
    if !known && !turns {
        if let Ok(mut s) = GOLIATH_SPARED.lock() {
            s.retain(|_, at| at.elapsed() < GRUDGE);
            s.insert(mob, std::time::Instant::now());
        }
        return;
    }
    if let Ok(mut s) = GOLIATH_STRUCK.lock() {
        s.retain(|_, (_, at)| at.elapsed() < GRUDGE);
        s.insert(mob, (goliath, std::time::Instant::now()));
    }
}

/// The Goliath that struck mob `mob` in the last half minute, if the mob turned on it.
pub fn goliath_foe(mob: u32) -> Option<u32> {
    GOLIATH_STRUCK.lock().ok()?.get(&mob).filter(|(_, at)| at.elapsed() < GRUDGE).map(|(g, _)| *g)
}

/// The dolls about with a fight of their own.
pub static FIGHTER_IDS: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

/// A Goliath below half its health hits twice as hard.
pub fn goliath_fury(health: f32, max: f32) -> f32 {
    if max > 0.0 && health < max * 0.5 { 2.0 } else { 1.0 }
}

/// Five minutes: how often a doll at work eats.
pub const MEAL_TICKS: u32 = 6000;

/// A player has 20 health: every doll has half as much again.
/// The character dolls (Marisa, Reimu, Alice and the rest).
pub const DOLL_HEALTH: f32 = 24.0;
/// The small dolls: Shanghai, the Horai, Ooedo, Germany, London, Russia and Moscow.
pub const SMALL_DOLL_HEALTH: f32 = 14.0;
pub const GOLIATH_HEALTH: f32 = 60.0;
pub const NETHERITE_GOLIATH_HEALTH: f32 = 63.0;

pub fn max_health(kind: Kind) -> f32 {
    match kind {
        Kind::Goliath => GOLIATH_HEALTH,
        Kind::NetheriteGoliath => NETHERITE_GOLIATH_HEALTH,
        Kind::Shanghai | Kind::Horai | Kind::Ooedo | Kind::Germany | Kind::London | Kind::Russia | Kind::GrandGuignol => SMALL_DOLL_HEALTH,
        _ => DOLL_HEALTH,
    }
}

/// A doll's health at level 0, by its name.
pub fn base_health(name: &str) -> f32 {
    match name {
        GOLIATH => GOLIATH_HEALTH,
        NETHERITE_GOLIATH => NETHERITE_GOLIATH_HEALTH,
        SHANGHAI | HORAI | DIAMOND_HORAI | NETHERITE_HORAI | OOEDO | GERMANY | LONDON | RUSSIA | MOSCOW | GRAND_GUIGNOL => SMALL_DOLL_HEALTH,
        _ => DOLL_HEALTH,
    }
}

pub static SNEAKING: AtomicBool = AtomicBool::new(false);

/// Whether the player was sneaking at the last doll's tick.
pub fn player_sneaking() -> bool {
    SNEAKING.load(Ordering::Relaxed)
}

/// How fast Wakasagi swims: a dolphin's pace, a third of a block a tick.
pub const SWIM_SPEED: f64 = 0.35;

/// How many of a doll's slots, the last, hold what it wears.
pub const ARMOUR_SLOTS: usize = 4;

/// Where an armour piece is worn: 0 the head, 1 the chest, 2 the legs, 3 the feet.
pub fn armour_part(item: &str) -> Option<usize> {
    let path = item.rsplit(':').next()?;
    if path.ends_with("_helmet") || path.ends_with("_head") || path.ends_with("_skull") || path == "carved_pumpkin" {
        Some(0)
    } else if path.ends_with("_chestplate") || path == "elytra" {
        Some(1)
    } else if path.ends_with("_leggings") {
        Some(2)
    } else if path.ends_with("_boots") {
        Some(3)
    } else {
        None
    }
}

pub const SHIELD: &str = "minecraft:shield";

/// The inventory slot, of `n`, where armour part `part` (0 the helmet, 3 the boots) is worn.
pub fn armour_slot(n: usize, part: usize) -> usize {
    n - 1 - part
}

/// Whether doll `id` carries a shield: the api crate's damage hook blocks most blows with it.
pub fn has_shield(id: u32) -> bool {
    holds(id, |item| item == SHIELD).is_some()
}

// ---- Grudges: who hurt a doll or its owner, for the dolls to fight back ----

/// Who hurt a doll or its owner: a player, by UUID, or a mob, by entity id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Foe {
    Player(u128),
    Mob(u32),
}

/// How long a doll remembers who hurt it or its owner.
pub const GRUDGE: std::time::Duration = std::time::Duration::from_secs(30);

/// Who last hurt each doll, and who last hurt each player, and when: the api crate's damage hook says.
pub static DOLL_GRUDGES: LazyLock<Mutex<HashMap<u32, (Foe, std::time::Instant)>>> = LazyLock::new(Default::default);
pub static OWNER_GRUDGES: LazyLock<Mutex<HashMap<u128, (Foe, std::time::Instant)>>> = LazyLock::new(Default::default);

/// Doll `doll` was hurt by `foe` (never its own owner: the api crate leaves those out).
/// The dolls set to fight everything about them, wherever they are.
pub static HOSTILE: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

pub fn set_hostile(doll: u32, on: bool) {
    if let Ok(mut h) = HOSTILE.lock() {
        if on {
            h.insert(doll);
        } else {
            h.remove(&doll);
        }
    }
}

pub fn is_hostile(doll: u32) -> bool {
    HOSTILE.lock().is_ok_and(|h| h.contains(&doll))
}

pub fn doll_hurt_by(doll: u32, foe: Foe) {
    if let Ok(mut g) = DOLL_GRUDGES.lock() {
        g.insert(doll, (foe, std::time::Instant::now()));
    }
}

/// The player `owner` was hurt by `foe`: their dolls go after it.
pub fn owner_hurt_by(owner: u128, foe: Foe) {
    if let Ok(mut g) = OWNER_GRUDGES.lock() {
        g.insert(owner, (foe, std::time::Instant::now()));
    }
}

/// Below this share of its health a doll is badly hurt: the dolls about fight whoever hurt it.
pub const RESCUE_SHARE: f32 = 0.3;
/// How far off a doll stands up for a badly hurt one.
pub const DEFEND_RANGE: f64 = 16.0;
/// How far off a doll picks up a badly hurt doll of its owner's, with the owner away.
pub const RESCUE_RANGE: f64 = 8.0;
/// How near its owner must be for a badly hurt doll to be left to them.
pub const OWNER_NEAR: f64 = 24.0;

/// The badly hurt dolls: who hurt each, where it was, and when.
pub static DISTRESS: LazyLock<Mutex<HashMap<u32, (Foe, [f64; 3], std::time::Instant)>>> = LazyLock::new(Default::default);
/// Badly hurt dolls to be picked up, and by which doll: the api crate does it.
pub static RESCUES: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

/// The badly hurt dolls to pick up since the last call, and who picks each up.
pub fn take_rescues() -> Vec<(u32, u32)> {
    RESCUES.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

/// The dolls with a fight of their own: the rest still defend a badly hurt doll.
pub fn fights(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Shanghai | Kind::Marisa | Kind::Reimu | Kind::Aya | Kind::Goliath | Kind::NetheriteGoliath | Kind::Patchouli
    )
}

/// [`grudge`] for doll `id` owned by `owner`.
pub fn same_owner(first: u32, second: u32) -> bool {
    match (state(first), state(second)) {
        (Some(first), Some(second)) => first.owner == second.owner,
        _ => false,
    }
}

pub fn grudges_of(id: u32, owner: u128) -> Vec<Foe> {
    let fresh = |(f, at): &(Foe, std::time::Instant)| (at.elapsed() < GRUDGE).then_some(*f);
    let mut out = Vec::new();
    if owner != 0
        && let Some(f) = OWNER_GRUDGES.lock().ok().and_then(|g| g.get(&owner).and_then(fresh))
    {
        out.push(f);
    }
    if let Some(f) = DOLL_GRUDGES.lock().ok().and_then(|g| g.get(&id).and_then(fresh)) {
        out.push(f);
    }
    out.retain(|f| match *f {
        Foe::Player(p) => p != owner && !leaves_alone(id, p),
        Foe::Mob(other) => other != id && !same_owner(id, other),
    });
    out
}

/// Blows dolls struck at players since the api crate's last look: doll, player, damage.
pub static PLAYER_HITS: Mutex<Vec<(u32, u128, f32)>> = Mutex::new(Vec::new());

/// What one of Eirin's stars heals, a player or a doll.
pub const EIRIN_HEAL: f32 = 5.0;
/// How often Eirin heals her owner while they are hurt: every thirty seconds.
pub const EIRIN_OWNER_EVERY: i64 = 600;
/// The Regeneration her arrow brings, in ticks (II heals a point every 25: four hearts in ten
/// seconds) and level, and the gold heart on top of any others; how often she looses one at her owner, how much they must be
/// missing for it, and ticks to draw it.
pub const EIRIN_ARROW_REGEN: (i32, i32) = (200, 1);
pub const EIRIN_ARROW_GOLD: f32 = 2.0;
pub const EIRIN_ARROW_EVERY: i64 = 1200;
pub const EIRIN_ARROW_FROM: f32 = 6.0;
pub const EIRIN_ARROW_DRAW: i32 = 20;
/// How often she heals one of her owner's other dolls.
pub const EIRIN_DOLL_EVERY: i64 = 100;

/// Each player's health and maximum, as the server last saw them: Eirin heals her owner when hurt.
pub static OWNER_HEALTH: LazyLock<Mutex<HashMap<u128, (f32, f32)>>> = LazyLock::new(Default::default);

pub fn set_owner_health(health: Vec<(u128, (f32, f32))>) {
    if let Ok(mut h) = OWNER_HEALTH.lock() {
        h.clear();
        h.extend(health);
    }
}

pub fn owner_health(player: u128) -> Option<(f32, f32)> {
    OWNER_HEALTH.lock().ok()?.get(&player).copied()
}

/// Each doll's health and maximum, as of its last tick: Eirin looks among them for the hurt.
pub static DOLL_HP: LazyLock<Mutex<HashMap<u32, (f32, f32)>>> = LazyLock::new(Default::default);

/// Healing Eirin's stars have brought a doll: its own next tick takes it.
pub static DOLL_HEALS: LazyLock<Mutex<HashMap<u32, f32>>> = LazyLock::new(Default::default);

pub fn heal_doll(id: u32, amount: f32) {
    if let Ok(mut h) = DOLL_HEALS.lock() {
        *h.entry(id).or_default() += amount;
    }
}

pub fn take_doll_heal(id: u32) -> f32 {
    DOLL_HEALS.lock().ok().and_then(|mut h| h.remove(&id)).unwrap_or(0.0)
}

/// Healing for players: Eirin's stars, and the blows of a player wearing her. The api crate gives it.
pub static PLAYER_HEALS: Mutex<Vec<(u128, f32)>> = Mutex::new(Vec::new());

pub fn heal_player(player: u128, amount: f32) {
    if let Ok(mut h) = PLAYER_HEALS.lock() {
        h.push((player, amount));
    }
}

/// Players one of Eirin's arrows has reached.
static PLAYER_ARROWS: Mutex<Vec<u128>> = Mutex::new(Vec::new());

pub fn arrow_player(player: u128) {
    if let Ok(mut a) = PLAYER_ARROWS.lock() {
        a.push(player);
    }
}

pub fn take_player_arrows() -> Vec<u128> {
    PLAYER_ARROWS.lock().map(|mut a| std::mem::take(&mut *a)).unwrap_or_default()
}

pub fn take_player_heals() -> Vec<(u128, f32)> {
    PLAYER_HEALS.lock().map(|mut h| std::mem::take(&mut *h)).unwrap_or_default()
}

pub fn take_player_hits() -> Vec<(u32, u128, f32)> {
    PLAYER_HITS.lock().map(|mut h| std::mem::take(&mut *h)).unwrap_or_default()
}

pub fn hit_player(doll: u32, player: u128, amount: f32) {
    if leaves_alone(doll, player) {
        return;
    }
    if let Ok(mut h) = PLAYER_HITS.lock() {
        h.push((doll, player, amount));
    }
}

/// A fox's health: a doll's blow takes nine tenths of it.
pub const FOX_HEALTH: f32 = 10.0;
/// How hard a doll sends a fox up: about a hundred blocks before it falls.
pub const FOX_LAUNCH: f64 = 6.0;
/// How far a doll on standby, or riding its owner's head, strikes a fox from without moving.
pub const FOX_RANGE: f64 = 35.0;

/// Foxes some doll has already sent up: no other doll goes after them in the air.
pub static LAUNCHED: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

pub fn launched(id: u32) -> bool {
    LAUNCHED.lock().is_ok_and(|l| l.contains(&id))
}

/// The foxes the dolls can see: their blows don't hurt a doll (the api crate's damage hook asks).
pub static FOXES: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

/// Whether the mob `id` is a fox some doll can see.
pub fn is_fox(id: u32) -> bool {
    FOXES.lock().is_ok_and(|f| f.contains(&id))
}

/// When each doll last swung, for its model: the renderer is told nothing of a mob's swing.
pub static SWINGS: LazyLock<Mutex<HashMap<u32, std::time::Instant>>> = LazyLock::new(Default::default);
/// A swing's length: six ticks.
pub const SWING_SECONDS: f32 = 0.3;

pub fn mark_swing(id: u32) {
    if let Ok(mut swings) = SWINGS.lock() {
        swings.insert(id, std::time::Instant::now());
    }
}

/// Every doll swinging now, and how far through: the api crate sends these to the other players.
pub fn swings() -> Vec<(u32, f32)> {
    let pulls: Vec<u32> = PULLS.lock().map(|p| p.keys().copied().collect()).unwrap_or_default();
    let pulls: Vec<(u32, f32)> = pulls.into_iter().filter_map(|id| Some((id, PULL_MARK + pull_of(id)?))).collect();
    let Ok(swings) = SWINGS.lock() else { return pulls };
    swings
        .iter()
        .map(|(&id, start)| (id, start.elapsed().as_secs_f32() / SWING_SECONDS))
        .filter(|&(_, t)| t < 1.0)
        .chain(pulls)
        .collect()
}

/// How far through its swing a doll is, 0 to 1, or 0 when it is not swinging.
pub fn swing_progress(id: u32) -> f32 {
    let Ok(swings) = SWINGS.lock() else { return 0.0 };
    let Some(start) = swings.get(&id) else { return 0.0 };
    let t = start.elapsed().as_secs_f32() / SWING_SECONDS;
    if t < 1.0 { t } else { 0.0 }
}

pub const WOOL: [&str; 16] = [
    "minecraft:white_wool",
    "minecraft:orange_wool",
    "minecraft:magenta_wool",
    "minecraft:light_blue_wool",
    "minecraft:yellow_wool",
    "minecraft:lime_wool",
    "minecraft:pink_wool",
    "minecraft:gray_wool",
    "minecraft:light_gray_wool",
    "minecraft:cyan_wool",
    "minecraft:purple_wool",
    "minecraft:blue_wool",
    "minecraft:brown_wool",
    "minecraft:green_wool",
    "minecraft:red_wool",
    "minecraft:black_wool",
];

pub fn shearable(id: u32) -> bool {
    SHEARABLE.lock().is_ok_and(|s| s.contains(&id))
}

// ---- Horai: EntityDollAIReportBlock and EntityDollAIMineBlock ----

/// `mineRange`: how far, in steps along the axes, Horai looks for ore and digs.
pub const MINE_RANGE: i32 = 3;
/// `mineSpeed`: a block takes 20 * hardness / mineSpeed ticks to dig.
pub const MINE_SPEED: f32 = 2.5;
/// Obsidian's hardness: nothing harder is dug.
pub const HARDEST: f32 = 50.0;
/// Below this a dug block would open onto the void.
pub const WORLD_BOTTOM: i32 = -64;

pub fn is_air(name: &str) -> bool {
    matches!(name, "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
}

/// `targetBlockRegex` (`ore.+|netherquartz`): every ore, deepslate and nether ones included.
/// An ore, to report and mine: anything named one, and ancient debris.
pub fn is_ore(name: &str) -> bool {
    name.ends_with("_ore") || short(name) == "ancient_debris"
}

pub fn short(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// Every offset within `MINE_RANGE` steps.
pub fn around() -> impl Iterator<Item = [i32; 3]> {
    let r = MINE_RANGE;
    (-r..=r).flat_map(move |dy| {
        (-r..=r).flat_map(move |dx| {
            (-r..=r).filter_map(move |dz| {
                (dx.abs() + dy.abs() + dz.abs() <= r).then_some([dx, dy, dz])
            })
        })
    })
}

pub fn add(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn steps(a: [i32; 3], b: [i32; 3]) -> i32 {
    (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs()
}

// ---- Ooedo: EntityDollAIExplosion ----

/// `explodeStrength`: a creeper's blast.
pub const EXPLODE_STRENGTH: f32 = 3.0;
/// Ticks of fuse once close: half a creeper's.
pub const FUSE: i32 = 15;

/// Ticks Ooedo rests after a blast before it looks for the next mob.
pub const BLAST_REST: i64 = 100;

// ---- Germany: EntityDollAICutTree ----

/// `cutRange` and `cutSpeed`: how far Germany looks for a tree, and how fast it chops (twice the
/// original's 2.5).
pub const CUT_RANGE: i32 = 5;
pub const CUT_SPEED: f32 = 5.0;
/// How far below and above its eyes it looks for a trunk.
pub const TRUNK_BELOW: i32 = 2;
pub const TRUNK_ABOVE: i32 = 4;

/// `logBlockRegex` (`log|mushroom`): logs, nether stems, and giant mushrooms.
pub fn is_log(name: &str) -> bool {
    name.ends_with("_log") || name.ends_with("_stem") || name.contains("mushroom")
}

/// What a sapling (or fungus, or propagule) can be planted on: dirt and grass of any kind for a
/// sapling, nylium for a fungus, and mud as well for a propagule.
pub fn plants_on(sapling: &str, ground: &str) -> bool {
    let g = short(ground);
    if sapling.ends_with("_fungus") {
        return g.ends_with("nylium") || matches!(g, "soul_soil" | "mycelium" | "podzol" | "dirt" | "grass_block");
    }
    matches!(
        g,
        "dirt" | "grass_block" | "coarse_dirt" | "podzol" | "rooted_dirt" | "mycelium" | "moss_block" | "farmland"
    ) || (sapling.ends_with("_propagule") && matches!(g, "mud" | "muddy_mangrove_roots" | "clay"))
}

/// Where the saplings go once a tree is felled, given the trunk's bottom blocks just cut (the
/// trunk's own last block first) and whether each has ground a sapling takes: the trunk's spot,
/// and, for a 2×2 trunk (dark oak, a big spruce or jungle tree), the other three of its square.
/// Only spots beside the trunk's own count, so a low branch cut on the same layer gets none.
pub fn replant_spots(trunk: [i32; 3], bottom: &[([i32; 3], bool)]) -> Vec<[i32; 3]> {
    let mut spots: Vec<[i32; 3]> = Vec::new();
    for &(at, ground) in bottom {
        let beside = at[1] == trunk[1] && (at[0] - trunk[0]).abs() <= 1 && (at[2] - trunk[2]).abs() <= 1;
        if ground && beside && !spots.contains(&at) {
            spots.push(at);
        }
    }
    // The trunk's spot first; past it, the three that make a square with it, if there are three.
    spots.sort_by_key(|&at| at != trunk);
    if spots.len() > 1 {
        let others: Vec<[i32; 3]> = spots[1..].to_vec();
        let square = (others.len() == 3).then(|| {
            let xs: std::collections::BTreeSet<i32> = spots.iter().map(|a| a[0]).collect();
            let zs: std::collections::BTreeSet<i32> = spots.iter().map(|a| a[2]).collect();
            xs.len() == 2 && zs.len() == 2
        });
        if square != Some(true) {
            spots.truncate(1);
        }
    }
    spots
}

/// `leavesBlockRegex` (`leaves|mushroom|vine`).
pub fn is_leafy(name: &str) -> bool {
    name.contains("leaves") || name.contains("mushroom") || name.contains("vine") || name.ends_with("_wart_block")
}

/// `lightThreshold`: a spot this dark or darker gets a torch.
pub const LIGHT_THRESHOLD: i32 = 5;

// ---- Marisa and Reimu: EntityDollAIAttackWithBullet and EntityDollAIAttackWithAmulet ----

/// Marisa's beam, Reimu's amulets, or a phantom Satori's few faint stars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shot {
    Beam,
    Amulet,
    Star,
}

/// A phantom Satori's stars: how many a volley, ticks between volleys, and what each does.
pub const FAINT_STARS: i32 = 3;
pub const FAINT_EVERY: i32 = 80;
pub const FAINT_DAMAGE: f32 = 1.0;
/// A phantom Aya's gust: how far, ticks between gusts, its harm, and how hard it throws.
pub const GUST_REACH: f64 = 6.0;
pub const GUST_EVERY: i32 = 60;
pub const GUST_DAMAGE: f32 = 5.0;
pub const GUST_THROW: f64 = 1.3;
/// The danmaku her gust carries: how many a wave, waves, ticks between them, how fast and how long
/// they fly. They are only seen: the gust itself does the harm.
pub const GUST_SHOTS: i32 = 7;
pub const GUST_WAVES: i32 = 3;
pub const GUST_WAVE_EVERY: i32 = 4;
pub const GUST_SHOT_SPEED: f64 = 0.55;
pub const GUST_SHOT_LIFE: i32 = 22;

/// Which way each of a wave's shots flies from one facing `ahead`: a fan as wide as the gust, every
/// other wave between the last one's.
pub fn gust_fan(ahead: [f64; 2], wave: i32) -> Vec<[f64; 2]> {
    let step = std::f64::consts::FRAC_PI_2 / f64::from(GUST_SHOTS);
    (0..GUST_SHOTS)
        .map(|i| {
            let a = (f64::from(i - GUST_SHOTS / 2) + if wave % 2 == 1 { 0.5 } else { 0.0 }) * step;
            let (s, c) = a.sin_cos();
            [ahead[0] * c - ahead[1] * s, ahead[1] * c + ahead[0] * s]
        })
        .collect()
}

/// A phantom Eirin's bow, a skeleton's: how near she comes, ticks to draw it, ticks before the next,
/// its arrow's harm for each block a tick it flies, and how fast that is.
pub const BOW_RANGE: f64 = 15.0;
pub const BOW_DRAW: i32 = 20;
pub const BOW_REST: i32 = 20;
pub const BOW_DAMAGE: f32 = 2.5;
pub const BOW_SPEED: f32 = 1.6;

/// Whether an arrow from `from` to `to` would pass by `who`, between the two.
pub fn in_the_way(from: [f64; 3], to: [f64; 3], who: [f64; 3]) -> bool {
    let way = [0, 1, 2].map(|i| to[i] - from[i]);
    let off = [0, 1, 2].map(|i| who[i] - from[i]);
    let long = way.iter().map(|c| c * c).sum::<f64>().max(1e-6);
    let t = (0..3).map(|i| way[i] * off[i]).sum::<f64>() / long;
    (0.0..1.0).contains(&t) && (0..3).map(|i| (off[i] - way[i] * t).powi(2)).sum::<f64>() < 1.2
}

/// Since when each doll that draws a bow has drawn it.
static PULLS: LazyLock<Mutex<HashMap<u32, std::time::Instant>>> = LazyLock::new(Default::default);

pub fn set_pull(id: u32, on: bool) {
    if let Ok(mut p) = PULLS.lock() {
        if on {
            p.entry(id).or_insert_with(std::time::Instant::now);
        } else {
            p.remove(&id);
        }
    }
}

/// How far doll `id` has drawn her bow, 0 to 1.
pub fn pull_of(id: u32) -> Option<f32> {
    let p = PULLS.lock().ok()?;
    Some((p.get(&id)?.elapsed().as_secs_f32() / (BOW_DRAW as f32 / 20.0)).min(1.0))
}

/// A bow being drawn goes to the clients among the swings, as this and how far it is drawn.
pub const PULL_MARK: f32 = 2.0;

/// Whether a gust from `me` toward `ahead` (x, z; one long) reaches `at`: a cone 45 degrees to a side.
pub fn gust_catches(me: [f64; 3], ahead: [f64; 2], at: [f64; 3]) -> bool {
    let (x, z) = (at[0] - me[0], at[2] - me[2]);
    let far = (x * x + z * z).sqrt();
    far <= GUST_REACH && (at[1] - me[1]).abs() <= 3.0 && (far < 0.5 || (x * ahead[0] + z * ahead[1]) / far >= 0.7)
}

/// Marisa's beam: a hit every half second (as often as a mob can be hurt) for three times her stars'
/// damage (twice, then half as much again).
pub const BEAM_EVERY: i32 = 10;
pub const BEAM_DAMAGE: f32 = 4.5;
/// How far her beam reaches.
pub const BEAM_RANGE: f64 = 16.0;

/// Each Marisa's beam this tick: from her, to her target, and when it was last aimed.
pub static BEAMS: LazyLock<Mutex<HashMap<u32, ([f64; 3], [f64; 3], std::time::Instant)>>> = LazyLock::new(Default::default);

pub fn set_beam(id: u32, beam: Option<([f64; 3], [f64; 3])>) {
    if let Ok(mut b) = BEAMS.lock() {
        match beam {
            Some((from, to)) => b.insert(id, (from, to, std::time::Instant::now())),
            None => b.remove(&id),
        };
    }
}

/// The Marisa dolls' beams firing now, for the api crate to draw: from, to.
/// Marisa's beams now, by the doll holding each.
pub fn beams_by_doll() -> Vec<(u32, [f64; 3], [f64; 3])> {
    let Ok(b) = BEAMS.lock() else { return Vec::new() };
    b.iter().filter(|(_, (_, _, t))| t.elapsed().as_millis() < 200).map(|(&id, (a, b, _))| (id, *a, *b)).collect()
}

pub fn doll_beams() -> Vec<([f64; 3], [f64; 3])> {
    let Ok(b) = BEAMS.lock() else { return Vec::new() };
    b.values().filter(|(_, _, t)| t.elapsed().as_millis() < 200).map(|(a, b, _)| (*a, *b)).collect()
}

/// One shot in flight: it homes in on its target and hits nothing else, so a doll's danmaku never
/// hurts its owner, another doll, or anything that just gets in the way.
#[derive(Clone, Debug)]
pub struct Bullet {
    pub at: [f64; 3],
    pub target: u32,
    /// Ticks in flight; at zero or below it has not left yet.
    pub age: i32,
}

/// Ticks a shot flies before it fades.
pub const BULLET_LIFE: i32 = 80;

/// Every doll's shots in flight, by doll: which kind (0 a star, 1 an amulet, 2 Patchouli's orb, 3 Eirin's red star, 4 Aya's green ones, 5 Eirin's healing arrow), and where each is now
/// and was a tick ago. The api crate draws them each frame; the particles alone didn't show.
pub static FLYING: LazyLock<Mutex<HashMap<u32, (u8, Vec<([f64; 3], [f64; 3])>)>>> = LazyLock::new(Default::default);

/// The dolls' shots in flight, by the doll that fired them: the api crate sends each player those in
/// their level.
pub fn shots_by_doll() -> Vec<(u32, u8, [f64; 3], [f64; 3])> {
    let Ok(f) = FLYING.lock() else { return Vec::new() };
    f.iter().flat_map(|(&id, (k, v))| v.iter().map(move |(at, was)| (id, *k, *at, *was))).collect()
}

/// The dolls' shots in flight: kind (0 a star, 1 an amulet), where it is, where it was.
pub fn flying_shots() -> Vec<(u8, [f64; 3], [f64; 3])> {
    let Ok(f) = FLYING.lock() else { return Vec::new() };
    f.values().flat_map(|(k, v)| v.iter().map(move |(at, was)| (*k, *at, *was))).collect()
}

impl Shot {
    /// Blocks a tick, damage, colour and the sparkle it trails.
    pub fn look(self) -> (f64, f32, [f32; 3], &'static str) {
        match self {
            Shot::Beam => (0.0, BEAM_DAMAGE, [1.0, 0.9, 0.3], "end_rod"),
            Shot::Amulet => (0.7, 24.0, [0.9, 0.1, 0.15], "crit"),
            Shot::Star => (0.6, FAINT_DAMAGE, [1.0, 0.55, 0.8], "end_rod"),
        }
    }
}

// ---- Patchouli: a sniper's orb ----

/// Patchouli's other mode: she stands where she was put.
pub const SNIPE: u8 = 8;
/// How far Patchouli shoots, in each of her modes.
pub const SNIPE_RANGE: f64 = 64.0;
pub const SNIPE_SECRET_RANGE: f64 = 128.0;
/// Ticks between her orbs: one every four seconds, the last one landed first.
pub const SNIPE_EVERY: i32 = 80;
/// Outside that mode she takes twice as long between orbs.
pub const SNIPE_EVERY_PATROL: i32 = SNIPE_EVERY * 2;
/// An orb's damage before her level adds to it.
pub const SNIPE_DAMAGE: f32 = 20.0;
/// Blocks an orb flies a tick, and the ticks it flies before it fades.
pub const ORB_SPEED: f64 = 2.0;
pub const ORB_LIFE: i32 = 100;
/// How many of the nearest she looks along for a clear shot, at each look round.
pub const SNIPE_LOOKS: usize = 8;

/// Whether `a` is within `range` of `b`.
pub fn snipe_reach(a: [f64; 3], b: [f64; 3], range: f64) -> bool {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>() <= range * range
}

// ---- Aya: EntityDollAIAyaShot ----

/// `shotInterval`: Aya's photos are thirty seconds apart.
pub const AYA_INTERVAL: i32 = 30 * 20;

/// How often Aya keeps a photo as a screenshot while she's out: every five minutes.
pub const AYA_FILM: i32 = 5 * 60 * 20;

// ---- Goliath: EntityDollAIAttackWithGoliath ----

/// `attackStrengthGoliath`, and seven blocks of reach.
pub const GOLIATH_STRENGTH: f32 = 7.0;
pub const GOLIATH_REACH_SQR: f64 = 49.0;

// ---- Yuuka: EntityDollAIFarmer ----

/// Ticks between Yuuka's rounds in her other mode.
pub const BLOOM_GAP: i32 = 4;
/// Crops she tends each round in her other mode.
pub const BLOOM_PER_ROUND: usize = 3;
/// Wheat to a loaf, as at a crafting table.
pub const BREAD_WHEAT: u32 = 3;
pub const STACK: u32 = 64;

/// A crop's age after bonemeal: two to five more, as in the game, at most `max`.
pub fn bloom_age(age: u32, max: u32, roll: i32) -> u32 {
    (age + 2 + roll.clamp(0, 3) as u32).min(max)
}

/// Bakes the wheat in `items` into bread, three to a loaf, where there is room for it: the loaves baked.
pub fn bake_bread(items: &mut [Option<ItemStack>]) -> u32 {
    let wheat: u32 = items.iter().flatten().filter(|s| &*s.item == "minecraft:wheat").map(|s| s.count).sum();
    let mut loaves = wheat / BREAD_WHEAT;
    if loaves == 0 {
        return 0;
    }
    // Take the wheat out, then put the bread in; whatever bread finds no room goes back as wheat.
    let mut take = loaves * BREAD_WHEAT;
    for slot in items.iter_mut() {
        if take == 0 {
            break;
        }
        if let Some(s) = slot
            && &*s.item == "minecraft:wheat"
        {
            let n = s.count.min(take);
            s.count -= n;
            take -= n;
            if s.count == 0 {
                *slot = None;
            }
        }
    }
    let mut left = loaves;
    for slot in items.iter_mut() {
        if left == 0 {
            break;
        }
        if let Some(s) = slot
            && &*s.item == "minecraft:bread"
            && s.count < STACK
        {
            let n = (STACK - s.count).min(left);
            s.count += n;
            left -= n;
        }
    }
    for slot in items.iter_mut() {
        if left == 0 {
            break;
        }
        if slot.is_none() {
            let n = left.min(STACK);
            *slot = Some(ItemStack { item: "minecraft:bread".into(), count: n, damage: 0, extra: None });
            left -= n;
        }
    }
    if left > 0 {
        loaves -= left;
        let mut back = left * BREAD_WHEAT;
        for slot in items.iter_mut() {
            if back == 0 {
                break;
            }
            match slot {
                Some(s) if &*s.item == "minecraft:wheat" && s.count < STACK => {
                    let n = (STACK - s.count).min(back);
                    s.count += n;
                    back -= n;
                }
                None => {
                    let n = back.min(STACK);
                    *slot = Some(ItemStack { item: "minecraft:wheat".into(), count: n, damage: 0, extra: None });
                    back -= n;
                }
                _ => {}
            }
        }
    }
    loaves
}

/// `farmRange`: how far, in steps along the axes, Yuuka farms.
pub const FARM_RANGE: i32 = 5;

/// How far across, in blocks, Yuuka sees something ripe to walk over and harvest when there is
/// nothing within `FARM_RANGE` (within `FARM_RANGE` above or below her).
pub const SIGHT_RANGE: i32 = 30;

/// Ticks between her looks that far: a wide look costs more than her round close by.
pub const SIGHT_GAP: i64 = 100;

/// Ticks she spends getting to and harvesting one thing before she gives it up.
pub const HARVEST_GIVE_UP: i32 = 600;

/// The crops Yuuka plants: the crop, the seed it grows from, and the age it is ripe at.
pub const CROPS: [(&str, &str, &str); 4] = [
    ("minecraft:wheat", "minecraft:wheat_seeds", "7"),
    ("minecraft:carrots", "minecraft:carrot", "7"),
    ("minecraft:potatoes", "minecraft:potato", "7"),
    ("minecraft:beetroots", "minecraft:beetroot_seeds", "3"),
];
/// Seeds that grow a stem: planted, but the stem itself is never harvested.
pub const STEMS: [(&str, &str); 2] = [
    ("minecraft:melon_stem", "minecraft:melon_seeds"),
    ("minecraft:pumpkin_stem", "minecraft:pumpkin_seeds"),
];

pub fn plant_for(seed: &str) -> Option<&'static str> {
    CROPS
        .iter()
        .find(|c| c.1 == seed)
        .map(|c| c.0)
        .or_else(|| STEMS.iter().find(|s| s.1 == seed).map(|s| s.0))
}

pub fn is_stem(name: &str) -> bool {
    name.ends_with("melon_stem") || name.ends_with("pumpkin_stem")
}

/// How long a trampled patch of farmland stays on Yuuka's list to be tilled again.
pub const TRAMPLE_MEMORY: std::time::Duration = std::time::Duration::from_secs(300);
/// Most trampled patches remembered at once.
pub const TRAMPLE_MAX: usize = 1024;

/// Farmland trampled to dirt lately: where, in which level ([`dimension_code`]), and when.
pub static TRAMPLED: LazyLock<Mutex<HashMap<[i32; 3], (u8, std::time::Instant)>>> = LazyLock::new(Default::default);

/// The farmland at `pos` in level `dimension` is being trampled (by a player or a mob jumping on it):
/// a Yuuka near it tills it again.
pub fn trampled(pos: [i32; 3], dimension: u8) {
    let Ok(mut t) = TRAMPLED.lock() else { return };
    t.retain(|_, (_, at)| at.elapsed() < TRAMPLE_MEMORY);
    if t.len() < TRAMPLE_MAX {
        t.insert(pos, (dimension, std::time::Instant::now()));
    }
}

/// The trampled patches in level `dimension` within `reach` steps of `from`, nearest first.
pub fn trampled_near(from: [i32; 3], dimension: u8, reach: i32) -> Vec<[i32; 3]> {
    let Ok(t) = TRAMPLED.lock() else { return Vec::new() };
    let mut near: Vec<[i32; 3]> = t
        .iter()
        .filter(|(p, (d, at))| *d == dimension && at.elapsed() < TRAMPLE_MEMORY && steps(**p, from) <= reach)
        .map(|(p, _)| *p)
        .collect();
    near.sort_by_key(|p| (steps(*p, from), *p));
    near
}

pub fn forget_trampled(pos: [i32; 3]) {
    if let Ok(mut t) = TRAMPLED.lock() {
        t.remove(&pos);
    }
}

/// What each Yuuka last planted or harvested: what she fills empty farmland with.
pub static LAST_CROP: LazyLock<Mutex<HashMap<u32, &'static str>>> = LazyLock::new(Default::default);

/// Ticks to dig a block of `hardness`, less one (at 0 it comes out on the next tick). The Horai doll
/// keeps the original's pace; the others dig as a pickaxe with Efficiency V does (a diamond one's 8
/// and 26 more; the netherite one's 9 and 26, and she is a quarter quicker on top).
pub fn dig_ticks(tier: u8, hardness: f32) -> i32 {
    match tier {
        0 => ((20.0 * hardness / MINE_SPEED).floor() as i32).max(0),
        t => {
            let speed = if t >= 2 { 35.0 * 1.25 } else { 34.0 };
            ((30.0 * hardness / speed).ceil() as i32 - 1).max(0)
        }
    }
}

/// Which ores the ore hunt digs out first: 0 ancient debris, diamonds, gold and emeralds; 2 coal,
/// last of all; 1 every other ore.
pub fn ore_rank(name: &str) -> u8 {
    let s = short(name);
    let s = s.strip_prefix("deepslate_").or_else(|| s.strip_prefix("nether_")).unwrap_or(s);
    match s {
        "ancient_debris" | "diamond_ore" | "gold_ore" | "emerald_ore" => 0,
        "coal_ore" => 2,
        _ => 1,
    }
}

/// Diamonds and ancient debris: what the ore hunt is after.
pub fn is_treasure(name: &str) -> bool {
    matches!(short(name), "diamond_ore" | "deepslate_diamond_ore" | "ancient_debris")
}

/// Structure Add-on's rocks, and the cobble they break into. Not its bricks (made, not dug) or
/// lignite (it drops coal).
const STRUCTURE_ADDON_ROCKS: [&str; 39] = [
    "andesite", "andesite_cobble", "basalt", "basalt_cobble", "black_granite", "black_granite_cobble",
    "blueschist", "blueschist_cobble", "chalk", "chert", "dacite", "dacite_cobble", "dolomite",
    "eclogite", "eclogite_cobble", "gabbro", "gabbro_cobble", "gneiss", "gneiss_cobble", "greenschist",
    "greenschist_cobble", "greywacke", "komatiite", "komatiite_cobble", "limestone",
    "marble", "marble_cobble", "migmatite", "migmatite_cobble", "quartzite", "quartzite_cobble",
    "red_granite", "red_granite_cobble", "rhyolite", "rhyolite_cobble", "shale", "siltstone",
    "soapstone", "soapstone_cobble",
];

/// Rock and earth a quarry leaves behind rather than drop by the hundred: the game's, and
/// Structure Add-on's.
pub fn is_filler(name: &str) -> bool {
    if let Some(rock) = name.strip_prefix("structure_addon:") {
        return STRUCTURE_ADDON_ROCKS.contains(&rock);
    }
    matches!(
        short(name),
        "stone" | "cobblestone" | "deepslate" | "cobbled_deepslate" | "dirt" | "coarse_dirt" | "rooted_dirt"
            | "grass_block" | "podzol" | "mycelium" | "gravel" | "sand" | "red_sand" | "sandstone"
            | "red_sandstone" | "tuff" | "granite" | "diorite" | "andesite" | "calcite" | "netherrack"
            | "basalt" | "smooth_basalt" | "blackstone" | "dripstone_block" | "clay" | "mud" | "terracotta"
    )
}

/// Whether a quarry voids `name` (with keep-rock off).
pub fn voided(name: &str) -> bool {
    is_filler(name)
}

/// What Patchouli's orb does to `target`: nothing to any doll, whoever's.
pub fn orb_damage(target: u32, damage: f32) -> f32 {
    if is_doll(target) { 0.0 } else { damage }
}

pub fn centre(p: [i32; 3]) -> [f64; 3] {
    p.map(|c| f64::from(c) + 0.5)
}

/// What coal and iron ore drop to a pickaxe with Fortune III, which the dolls dig them with: coal
/// and raw iron. Every other ore keeps Silk Touch.
pub fn fortune_drop(name: &str) -> Option<&'static str> {
    match short(name) {
        "coal_ore" | "deepslate_coal_ore" => Some("minecraft:coal"),
        "iron_ore" | "deepslate_iron_ore" => Some("minecraft:raw_iron"),
        _ => None,
    }
}

/// Fortune's `ore_drops` bonus (`ApplyBonusCount.OreDrops`): one drop times one more than
/// `max(0, nextInt(level + 2) - 1)`; `roll` is that `nextInt`. At level III: 1, 1, 2, 3 or 4.
pub fn fortune_count(roll: i32) -> u32 {
    (roll - 1).max(0) as u32 + 1
}

pub const FORTUNE: i32 = 3;

pub fn is_liquid(name: &str) -> bool {
    matches!(name, "minecraft:water" | "minecraft:lava")
}

pub const SIDES: [[i32; 3]; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

/// The mod's own blocks, which no doll ever digs: its anchors and its scaffolding.
pub fn is_doll_block(name: &str) -> bool {
    matches!(name, "alice_dolls:doll_anchor" | "alice_dolls:phantom_doll_scaffolding")
}

/// The quarry's scaffolding: climbable, walked through, and it drops nothing.
pub const PHANTOM_SCAFFOLDING: &str = "alice_dolls:phantom_doll_scaffolding";

/// How far from lava the quarry and the ore hunt keep: seven blocks up or down, three across,
/// never close enough to fall or step in, not so far that they pass ore by.
pub const LAVA_UP: i32 = 7;
pub const LAVA_ACROSS: i32 = 3;

// ---- Strip-mining from the head ----

/// The last block each player broke, and how many they have broken: the api crate's loot hook says.
/// By player, so a Horai on her owner's head digs on after her owner, not after someone else nearby.
pub static PLAYER_DUG: LazyLock<Mutex<HashMap<u128, (u64, [i32; 3])>>> = LazyLock::new(Default::default);

/// The player `player` broke the block at `pos`.
pub fn player_dug(player: u128, pos: [i32; 3]) {
    if let Ok(mut d) = PLAYER_DUG.lock() {
        let e = d.entry(player).or_default();
        e.0 += 1;
        e.1 = pos;
    }
}

/// How many blocks doll `id`'s owner has broken, and the last.
pub fn owner_dug(id: u32) -> (u64, [i32; 3]) {
    let owner = state(id).map_or(0, |s| s.owner);
    PLAYER_DUG.lock().ok().and_then(|d| d.get(&owner).copied()).unwrap_or_default()
}

// ---- The Netherite Horai's quarry ----

/// The 3x3 of a quarry's layer: the middle first, so that, taken from the end, it is dug last.
pub fn layer_cells(site: [i32; 3], y: i32) -> Vec<[i32; 3]> {
    let mut v = vec![[site[0], y, site[2]]];
    for dx in -1..=1 {
        for dz in -1..=1 {
            if dx != 0 || dz != 0 {
                v.push([site[0] + dx, y, site[2] + dz]);
            }
        }
    }
    v
}

/// On patrol, the Netherite Horai digs a 3x3 shaft straight down, a few blocks behind her owner, to
/// bedrock. Any ore she uncovers on the way she follows through its vein, then goes back to the
/// shaft. She keeps seven blocks above or below lava and three beside it: a shaft that would come
/// closer she leaves for another spot. A finished (or left) shaft gets a column of phantom doll scaffolding up one corner, to
/// climb out by; it drops nothing when broken. Then she teleports back to her owner and starts again behind them.
/// The ores drop where they were, for the dolls to pick up; the rock and earth she leaves.
/// Ticks a Netherite Horai waits, once put on patrol, before she teleports off to quarry: four seconds.
pub const QUARRY_DELAY: i32 = 80;

// ---- The giga quarry ----

/// Sneak and right-click a Horai with a golden pickaxe: the giga quarry. She digs out a 20x20
/// pit, layer by layer, from where she stood down to bedrock, at her own pace (and the netherite
/// one twice over, as in her quarry). She never digs a block beside lava or water, so the pit
/// doesn't flood: those stay as walls. Again, or any other order, ends it. Finished or ended, she
/// leaves a line of ladders down the pit's wall from the block she dug first.
pub const GIGA: u8 = 6;
/// Yuuka's other mode.
pub const BLOOM: u8 = 7;
/// Its width and length.
pub const GIGA_SIZE: i32 = 20;

/// Each giga quarry's corner (its least x and z, and the top layer's y), as the api crate saves it.
pub static GIGA_SITES: LazyLock<Mutex<HashMap<u32, [i32; 3]>>> = LazyLock::new(Default::default);

pub fn set_giga_site(id: u32, site: Option<[i32; 3]>) {
    if let Ok(mut g) = GIGA_SITES.lock() {
        match site {
            Some(s) => g.insert(id, s),
            None => g.remove(&id),
        };
    }
}

pub fn giga_site(id: u32) -> Option<[i32; 3]> {
    GIGA_SITES.lock().ok()?.get(&id).copied()
}

/// The corner of a giga quarry centred on `feet`, its top layer the block under them.
pub fn giga_corner(feet: [i32; 3]) -> [i32; 3] {
    [feet[0] - GIGA_SIZE / 2, feet[1] - 1, feet[2] - GIGA_SIZE / 2]
}

/// The cells of layer `y` of the giga quarry at `site`, in the order they are taken from the end:
/// row by row, each row back and forth, so she works across the pit without long jumps.
pub fn giga_cells(site: [i32; 3], y: i32) -> Vec<[i32; 3]> {
    let mut v = Vec::with_capacity((GIGA_SIZE * GIGA_SIZE) as usize);
    for row in 0..GIGA_SIZE {
        for k in 0..GIGA_SIZE {
            let col = if row % 2 == 0 { k } else { GIGA_SIZE - 1 - k };
            v.push([site[0] + col, y, site[2] + row]);
        }
    }
    v.reverse();
    v
}

// ---- The ore hunt ----

/// How far around her the ore hunt looks, across and up or down, and how far from her owner it
/// will go.
pub const SEEK_ACROSS: i32 = 16;
pub const SEEK_UP: i32 = 12;
pub const SEEK_FROM_OWNER: f64 = 40.0;
/// The Netherite Horai's: three quarters again on each.
pub const SEEK_ACROSS_NETHERITE: i32 = 28;
pub const SEEK_UP_NETHERITE: i32 = 21;
pub const SEEK_FROM_OWNER_NETHERITE: f64 = 70.0;

// ---- Moscow: bound to another doll ----

/// Each Moscow doll's doll, as the api crate finds it.
pub static BOUND: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);

pub fn set_bound(id: u32, to: Option<u32>) {
    if let Ok(mut b) = BOUND.lock() {
        match to {
            Some(to) => b.insert(id, to),
            None => b.remove(&id),
        };
    }
}

pub fn bound_to(id: u32) -> Option<u32> {
    BOUND.lock().ok()?.get(&id).copied()
}

// ---- Mining dolls fetch what they dug ----

/// How far a mining doll teleports for something left lying, and how long it waits there for it.
pub const FETCH_RANGE_SQR: f64 = 400.0;
pub const FETCH_TICKS: i32 = 40;

// ---- Blocks players placed, which no doll digs; and whether a Horai keeps the rock it digs ----

/// Blocks a player placed: the api crate's place hook adds them and its loot hook takes them away
/// when broken. It saves them.
pub static PLACED: LazyLock<Mutex<(HashSet<[i32; 3]>, bool)>> = LazyLock::new(Default::default);

pub fn is_placed(p: [i32; 3]) -> bool {
    PLACED.lock().is_ok_and(|s| s.0.contains(&p))
}

pub fn mark_placed(p: [i32; 3]) {
    if let Ok(mut s) = PLACED.lock() {
        s.1 |= s.0.insert(p);
    }
}

pub fn unmark_placed(p: [i32; 3]) {
    if let Ok(mut s) = PLACED.lock() {
        s.1 |= s.0.remove(&p);
    }
}

/// The placed blocks as a file's text, when they changed since the last call.
pub fn placed_changes() -> Option<String> {
    let mut s = PLACED.lock().ok()?;
    if !s.1 {
        return None;
    }
    s.1 = false;
    Some(s.0.iter().map(|p| format!("{} {} {}\n", p[0], p[1], p[2])).collect())
}

/// Reads a list `placed_changes` wrote.
pub fn load_placed(text: &str) {
    let Ok(mut s) = PLACED.lock() else { return };
    for line in text.lines() {
        let v: Vec<i32> = line.split_whitespace().filter_map(|w| w.parse().ok()).collect();
        if let [x, y, z] = v[..] {
            s.0.insert([x, y, z]);
        }
    }
}

/// The Horai dolls set, in their inventory screen, to keep the stone and earth they dig.
pub static KEEP_ROCK: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

/// The block each doll on standby keeps to: where it was when it was put on standby.
static STANDBY_AT: LazyLock<Mutex<HashMap<u32, [i32; 3]>>> = LazyLock::new(Default::default);

pub fn set_standby_at(id: u32, at: Option<[i32; 3]>) {
    if let Ok(mut s) = STANDBY_AT.lock() {
        match at {
            Some(at) => s.insert(id, at),
            None => s.remove(&id),
        };
    }
}

pub fn standby_at(id: u32) -> Option<[i32; 3]> {
    STANDBY_AT.lock().ok()?.get(&id).copied()
}

/// Whether a doll in `mode` keeps to one block: on standby, and Patchouli in her other mode.
pub fn holds_still(mode: u8) -> bool {
    matches!(mode, STANDBY | SNIPE)
}

/// Past this from its block, a doll is teleported back by the level (the chunk there must be
/// loaded); nearer, it is only set back on it.
pub const STANDBY_MOVED: f64 = 8.0;

/// Whether a doll at `at` has been taken far off its block `block`.
pub fn far_off_standby(block: [i32; 3], at: [f64; 3]) -> bool {
    let d = [at[0] - f64::from(block[0]) - 0.5, at[1] - f64::from(block[1]), at[2] - f64::from(block[2]) - 0.5];
    off_standby_block(block, at) && d.iter().map(|v| v * v).sum::<f64>() > STANDBY_MOVED * STANDBY_MOVED
}

/// Whether a doll at `at` is off its standby block `block`: more than a third of a block from its
/// middle across, or up off it (a fall down stays where it landed).
pub fn off_standby_block(block: [i32; 3], at: [f64; 3]) -> bool {
    let (dx, dz) = (at[0] - (f64::from(block[0]) + 0.5), at[2] - (f64::from(block[2]) + 0.5));
    dx * dx + dz * dz > 0.3 * 0.3 || at[1] > f64::from(block[1]) + 1.0
}

pub fn set_keep_rock(id: u32, keep: bool) {
    if let Ok(mut k) = KEEP_ROCK.lock() {
        if keep {
            k.insert(id);
        } else {
            k.remove(&id);
        }
    }
}

pub fn keep_rock(id: u32) -> bool {
    KEEP_ROCK.lock().is_ok_and(|k| k.contains(&id))
}

// ---- The dolls' inventory screens: armour and shield slots, and Moscow's 128s ----
//
// As Touhou Little Maid's maid screen (`MaidMainContainer`): each armour slot holds one piece and
// takes only its own, cursed armour stays on outside creative, and the shield slot takes a shield.
// The api crate names each doll menu it opens; the game's menu engine asks these through the
// `doll-slot-place` and `doll-slot-max` injections.

/// The slot, of `n`, a doll holds its shield in: the one before its armour.
pub fn shield_slot(n: usize) -> usize {
    n - 1 - ARMOUR_SLOTS
}

/// Touhou Little Maid's baubles, as this mod's items, and the Totem of Undying.
pub const BAUBLES: [&str; 10] = [
    PACIFIER,
    "alice_dolls:fire_protect_bauble",
    "alice_dolls:explosion_protect_bauble",
    "alice_dolls:projectile_protect_bauble",
    "alice_dolls:magic_protect_bauble",
    "alice_dolls:fall_protect_bauble",
    "alice_dolls:nimble_fabric",
    "alice_dolls:item_magnet_bauble",
    "alice_dolls:ultramarine_orb_elixir",
    "minecraft:totem_of_undying",
];

/// The Pacifier: worn as a bauble, it lets an evolved doll take an earlier form.
pub const PACIFIER: &str = "alice_dolls:pacifier";

/// Dolls acting as an earlier form under the Pacifier: that form's jobs, their own stats.
pub static ACTS_AS: LazyLock<Mutex<HashMap<u32, &'static str>>> = LazyLock::new(Default::default);

pub fn set_acts_as(id: u32, form: Option<&'static str>) {
    if let Ok(mut a) = ACTS_AS.lock() {
        match form {
            Some(f) => a.insert(id, f),
            None => a.remove(&id),
        };
    }
}

pub fn acts_as(id: u32) -> Option<&'static str> {
    ACTS_AS.lock().ok().and_then(|a| a.get(&id).copied())
}

pub fn is_bauble(item: &str) -> bool {
    BAUBLES.contains(&item)
}

/// How many baubles a doll wears: a 3x3 grid.
pub const BAUBLE_SLOTS: usize = 9;
/// The grid's columns in its three rows of a chest screen, and its rows' cells.
pub const BAUBLE_COLS: std::ops::Range<usize> = 3..6;
pub const BAUBLE_CELLS: usize = 27;

/// Each doll's baubles, as the api crate keeps them.
pub static WORN: LazyLock<Mutex<HashMap<u32, Vec<Arc<str>>>>> = LazyLock::new(Default::default);

pub fn set_baubles(id: u32, worn: Vec<Arc<str>>) {
    if let Ok(mut w) = WORN.lock() {
        w.insert(id, worn);
    }
}

pub fn baubles(id: u32) -> Vec<Arc<str>> {
    WORN.lock().ok().and_then(|w| w.get(&id).cloned()).unwrap_or_default()
}

/// Whether doll `id` wears bauble `item`.
pub fn wears(id: u32, item: &str) -> bool {
    WORN.lock().is_ok_and(|w| w.get(&id).is_some_and(|b| b.iter().any(|x| &**x == item)))
}

/// Which bauble cell, of the grid starting at menu slot `at`, menu slot `i` is: Some(Some(n)) for
/// the grid's `n`th, Some(None) for the filler around it, None outside its three rows.
/// Where bauble `slot` is in the 27-cell grid under a doll's row: the inverse of [`bauble_cell`].
pub fn bauble_slot_cell(slot: usize) -> usize {
    let cols = BAUBLE_COLS.len();
    (slot / cols) * 9 + BAUBLE_COLS.start + slot % cols
}

pub fn bauble_cell(i: usize, at: usize) -> Option<Option<usize>> {
    if i < at || i >= at + BAUBLE_CELLS {
        return None;
    }
    let (row, col) = ((i - at) / 9, (i - at) % 9);
    Some(BAUBLE_COLS.contains(&col).then(|| row * BAUBLE_COLS.len() + col - BAUBLE_COLS.start))
}

/// The part of the inventory shown by a paged menu.
#[derive(Clone, Copy, Debug)]
pub struct MenuLayout {
    pub slots: usize,
    pub offset: usize,
    pub total: usize,
}

// ---- The nimble fabric ----

/// Dolls whose nimble fabric took a shot for them: they teleport on their next tick.
pub static DODGE: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

pub fn request_dodge(id: u32) {
    if let Ok(mut d) = DODGE.lock() {
        d.insert(id);
    }
}

// ---- The doll anchor ----

/// Each patrolling doll's anchor, as the api crate finds it, and that anchor's radius.
pub static ANCHOR_OF: LazyLock<Mutex<HashMap<u32, ([i32; 3], f64)>>> = LazyLock::new(Default::default);

pub fn set_anchor(id: u32, at: Option<([i32; 3], f64)>) {
    if let Ok(mut a) = ANCHOR_OF.lock() {
        match at {
            Some(at) => a.insert(id, at),
            None => a.remove(&id),
        };
    }
}

// ---- Wakasagi fishes ----

/// What Wakasagi catches, for the api crate to put in her inventory: the doll and the item.
pub static CATCHES: Mutex<Vec<(u32, &'static str)>> = Mutex::new(Vec::new());

pub fn take_catches() -> Vec<(u32, &'static str)> {
    CATCHES.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default()
}

/// Vanilla's fishing (`gameplay/fishing`): fish 85 times in 100 (cod, salmon, tropical fish and
/// pufferfish, by their weights), junk 10, treasure 5.
/// The fishing rod Wakasagi fishes with: the first in her inventory, and its enchantments.
#[derive(Clone, Copy, Debug)]
pub struct Rod {
    pub slot: usize,
    pub lure: u32,
    pub luck: u32,
    pub unbreaking: u32,
}

pub fn rod_of(id: u32) -> Option<Rod> {
    let items = inventory(id)?;
    let (slot, s) = items.iter().enumerate().find_map(|(i, s)| s.as_ref().filter(|s| &*s.item == "minecraft:fishing_rod").map(|s| (i, s)))?;
    let level = |name| s.enchantment_level(name);
    Some(Rod { slot, lure: level("minecraft:lure"), luck: level("minecraft:luck_of_the_sea"), unbreaking: level("minecraft:unbreaking") })
}

/// The love level from which Wakasagi fishes with Lure III and Luck of the Sea III of her own,
/// whatever rod she has (a better rod still counts for more).
pub const NATURAL_FISHER_LEVEL: u32 = 3;

/// Her Lure and Luck of the Sea: her rod's (its Lure and Luck), and from love level 3 at least III
/// of each.
pub fn fishing_enchantments(rod: Option<(u32, u32)>, level: u32) -> (u32, u32) {
    let (lure, luck) = rod.unwrap_or((0, 0));
    if level >= NATURAL_FISHER_LEVEL { (lure.max(3), luck.max(3)) } else { (lure, luck) }
}

/// A fishing rod's durability.
pub const ROD_DURABILITY: u32 = 64;

/// How far Wakasagi casts at an enemy, and how often: her line reaches sixteen blocks, and she casts
/// again once a second and a half has passed since she reeled the last one in.
pub const HOOK_RANGE_SQR: f64 = 16.0 * 16.0;
pub const HOOK_EVERY: i64 = 30;
/// Ticks from her cast to her reel: the bobber's flight.
pub const HOOK_FLIGHT: i32 = 8;

/// `FishingHook.pullEntity`'s pull on a mob at `at` hooked by a line from `from`: a tenth of the way
/// between them, with a little lift so a mob on the ground is not dragged into it.
pub fn hook_pull(from: [f64; 3], at: [f64; 3]) -> [f64; 3] {
    [(from[0] - at[0]) * 0.1, (from[1] - at[1]) * 0.1 + 0.2, (from[2] - at[2]) * 0.1]
}

// ---- Aya's photos ----

/// Aya dolls that just took a photo worth keeping, for the api crate to save as a screenshot.
pub static PHOTOS: Mutex<Vec<Photo>> = Mutex::new(Vec::new());

/// A photo Aya took: where her eyes were and which way she faced (degrees, as a camera's), for the
/// api crate to take the screenshot from there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Photo {
    pub doll: u32,
    pub eye: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
}

/// Aya dolls punched with an empty hand since their last tick: each takes a photo of the puncher.
pub static SNAPPED: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

pub fn snap(id: u32) {
    if let Ok(mut s) = SNAPPED.lock() {
        s.insert(id);
    }
}

/// Yaw and pitch, in degrees as vanilla's camera takes them, looking from `from` to `to`.
pub fn yaw_pitch(from: [f64; 3], to: [f64; 3]) -> (f32, f32) {
    let (dx, dy, dz) = (to[0] - from[0], to[1] - from[1], to[2] - from[2]);
    let flat = (dx * dx + dz * dz).sqrt();
    ((-dx).atan2(dz).to_degrees() as f32, (-dy.atan2(flat)).to_degrees() as f32)
}

pub fn take_photos() -> Vec<Photo> {
    PHOTOS.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default()
}

// ---- Ooedo, punched ----

/// Ooedo dolls punched with an empty hand: each lights its fuse and goes off.
pub static DETONATE: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

/// Ooedo doll `id` was punched with an empty hand.
pub fn detonate(id: u32) {
    if let Ok(mut d) = DETONATE.lock() {
        d.insert(id);
    }
}

/// How long a punched Ooedo's fuse burns: half a second.
pub const PUNCH_FUSE: i32 = 10;

/// How hard a punch knocks Ooedo along, and up, in blocks a tick: well past a player's knockback,
/// so it flies a few blocks before it goes off.
pub const PUNCH_PUSH: f64 = 0.9;
pub const PUNCH_LIFT: f64 = 0.35;

/// Ooedo's velocity after a punch from someone facing `yaw` (degrees, the game's: 0 is south),
/// added to what it had.
pub fn punched_away(yaw: f32, was: [f64; 3]) -> [f64; 3] {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    [was[0] - sin * PUNCH_PUSH, was[1].max(0.0) + PUNCH_LIFT, was[2] + cos * PUNCH_PUSH]
}


/// How a doll under a Remote Controller is to move this tick: her driver's keys and look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drive {
    /// -1 to 1 each: forward, and to the left.
    pub forward: f32,
    pub left: f32,
    pub jump: bool,
    pub yaw: f32,
    pub pitch: f32,
    /// She flies: no gravity, forward goes where her driver looks, jump climbs and `down` sinks.
    pub fly: bool,
    pub down: bool,
    /// Sprinting (faster, as a player's sprint), and crouched (slow, as a player sneaking).
    pub sprint: bool,
    pub sneak: bool,
}

/// How much faster a driven doll goes sprinting, walking and flying, and how slow crouched.
pub const SPRINT_WALK: f64 = 1.3;
pub const SPRINT_FLY: f64 = 2.0;
pub const SNEAK_WALK: f64 = 0.3;

/// The dolls being driven: the api crate writes it, her goal moves her by it.
static DRIVEN: LazyLock<Mutex<HashMap<u32, Drive>>> = LazyLock::new(Default::default);

pub fn set_drive(id: u32, drive: Option<Drive>) {
    if let Ok(mut d) = DRIVEN.lock() {
        match drive {
            Some(drive) => d.insert(id, drive),
            None => d.remove(&id),
        };
    }
}

pub fn drive_of(id: u32) -> Option<Drive> {
    DRIVEN.lock().ok()?.get(&id).copied()
}

pub fn driven(id: u32) -> bool {
    drive_of(id).is_some()
}

/// Moves of inputs that waited too long, added to a driven doll's next move so she catches up.
static CATCH_UP: LazyLock<Mutex<HashMap<u32, [f64; 3]>>> = LazyLock::new(Default::default);

pub fn add_catch_up(id: u32, by: [f64; 3]) {
    if let Ok(mut c) = CATCH_UP.lock() {
        let at = c.entry(id).or_insert([0.0; 3]);
        for i in 0..3 {
            at[i] += by[i];
        }
    }
}

pub fn take_catch_up(id: u32) -> [f64; 3] {
    CATCH_UP.lock().ok().and_then(|mut c| c.remove(&id)).unwrap_or([0.0; 3])
}

/// A walking pace, in blocks a tick.
pub const DRIVE_SPEED: f64 = 0.2;

/// Flying: blocks a tick along the look, and up or down.
pub const FLY_SPEED: f64 = 0.3;
pub const FLY_CLIMB: f64 = 0.25;
/// What a tick of flight costs her: 40 FE a second.
pub const NITORI_FLY_FE: u32 = 2;

/// Where `drive` moves a doll this tick: x, y and z in blocks. Walking it has no say in y.
pub fn drive_move(drive: &Drive) -> [f64; 3] {
    if !drive.fly {
        let [x, z] = drive_push(drive);
        return [x, 0.0, z];
    }
    let (f, l) = (f64::from(drive.forward), f64::from(drive.left));
    let len = (f * f + l * l).sqrt();
    let fast = if drive.sprint { SPRINT_FLY } else { 1.0 };
    let k = if len < 1e-3 { 0.0 } else { FLY_SPEED * fast / len.max(1.0) };
    let (sin, cos) = f64::from(drive.yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(drive.pitch).to_radians().sin_cos();
    let climb = f64::from(i8::from(drive.jump) - i8::from(drive.down)) * FLY_CLIMB;
    [(l * cos - f * cp * sin) * k, -f * sp * k + climb, (f * cp * cos + l * sin) * k]
}

/// Where `drive` pushes a doll: x and z, in blocks a tick, no faster slantwise.
pub fn drive_push(drive: &Drive) -> [f64; 2] {
    let (f, l) = (f64::from(drive.forward), f64::from(drive.left));
    let len = (f * f + l * l).sqrt();
    if len < 1e-3 {
        return [0.0, 0.0];
    }
    let (sin, cos) = f64::from(drive.yaw).to_radians().sin_cos();
    let pace = if drive.sneak {
        SNEAK_WALK
    } else if drive.sprint {
        SPRINT_WALK
    } else {
        1.0
    };
    let k = DRIVE_SPEED * pace / len.max(1.0);
    [(l * cos - f * sin) * k, (f * cos + l * sin) * k]
}

pub static ON_MISSION: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);
pub static BURST: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

pub fn set_mission(id: u32, on: bool) {
    if let Ok(mut m) = ON_MISSION.lock() {
        if on {
            m.insert(id);
        } else {
            m.remove(&id);
        }
    }
}

pub fn on_mission(id: u32) -> bool {
    ON_MISSION.lock().is_ok_and(|m| m.contains(&id))
}

pub fn missions() -> Vec<u32> {
    ON_MISSION.lock().map(|m| m.iter().copied().collect()).unwrap_or_default()
}

/// Every doll on its owner's head now.
pub fn riders() -> Vec<u32> {
    STATES.lock().map(|s| s.iter().filter(|(_, s)| s.mode == RIDE && s.enabled).map(|(&id, _)| id).collect()).unwrap_or_default()
}

pub fn burst(id: u32) {
    if let Ok(mut b) = BURST.lock() {
        b.insert(id);
    }
}

/// A blast a little bigger than a creeper's.
pub const GUIGNOL_BLAST: f32 = 4.0;

/// When each Ooedo last went off: for ten seconds after, nothing hurts it.
pub static BLASTED: LazyLock<Mutex<HashMap<u32, std::time::Instant>>> = LazyLock::new(Default::default);
pub const BLAST_GUARD: std::time::Duration = std::time::Duration::from_secs(10);

pub fn blasted(id: u32) {
    if let Ok(mut b) = BLASTED.lock() {
        b.insert(id, std::time::Instant::now());
    }
}

/// Whether Ooedo doll `id` went off within the last ten seconds (the api crate's damage hook asks).
pub fn just_blasted(id: u32) -> bool {
    BLASTED.lock().is_ok_and(|b| b.get(&id).is_some_and(|t| t.elapsed() < BLAST_GUARD))
}

/// A doll that hasn't reached its anchor in this long, path or no path, teleports to it.
pub const ANCHOR_GIVE_UP: i32 = 30 * 20;

// ---- Nitori: power and building ----

/// Whether a doll wears no armour and holds no shield: all its slots are storage (Joon's stock,
/// Nitori's one row).
pub fn wears_nothing(name: &str) -> bool {
    name == JOON || name == NITORI
}

/// What Nitori holds in herself, in FE: a little, for a hundred blocks; the battery in her
/// battery slot, or a Doll Charger she stands on, tops it up.
pub const NITORI_FE: u32 = 10_000;
/// What one block she puts down costs her.
pub const NITORI_BLOCK_FE: u32 = 100;
/// The most she draws from the battery in her slot each time she charges (every two seconds).
pub const NITORI_CHARGE: u32 = 4_000;

/// Each Nitori's power while the game runs: the api crate loads it, saves it and charges it from
/// her battery; her goal spends it.
pub static ENERGY: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);

pub fn energy(id: u32) -> Option<u32> {
    ENERGY.lock().ok()?.get(&id).copied()
}

pub fn set_energy(id: u32, fe: u32) {
    if let Ok(mut e) = ENERGY.lock() {
        e.insert(id, fe);
    }
}

/// What Nitori's battery holds at most (her own little store with none).
pub static ENERGY_CAP: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);

pub fn energy_cap(id: u32) -> u32 {
    ENERGY_CAP.lock().ok().and_then(|c| c.get(&id).copied()).unwrap_or(NITORI_FE)
}

pub fn set_energy_cap(id: u32, cap: u32) {
    if let Ok(mut c) = ENERGY_CAP.lock() {
        c.insert(id, cap.max(1));
    }
}

/// Gensokyo Flight's tags: a Puppeteer heart, and flying under the heart now.
pub const PUPPETEER_TAG: &str = "gensokyo_flight.special.puppeteer";
pub const HEART_ON_TAG: &str = "gensokyo_flight.heart_on";
/// How much longer a Puppeteer's dolls' PE and FE last, and half again more in heart flight.
pub const PUPPETEER_SHARE: f32 = 0.5;
pub const PUPPETEER_FLYING: f32 = 1.5;

/// How much longer each doll's PE and FE last, from her owner's heart, by doll id.
pub static STRETCH: LazyLock<Mutex<HashMap<u32, f32>>> = LazyLock::new(Default::default);

/// The stretch an owner with `tags` gives her dolls.
pub fn stretch_of(tags: &[String]) -> f32 {
    if !tags.iter().any(|t| t == PUPPETEER_TAG) {
        1.0
    } else if tags.iter().any(|t| t == HEART_ON_TAG) {
        1.0 + PUPPETEER_SHARE * PUPPETEER_FLYING
    } else {
        1.0 + PUPPETEER_SHARE
    }
}

pub fn stretch(id: u32) -> f32 {
    STRETCH.lock().ok().and_then(|s| s.get(&id).copied()).unwrap_or(1.0)
}

pub fn set_stretch(id: u32, by: f32) {
    if let Ok(mut s) = STRETCH.lock() {
        s.insert(id, by.max(1.0));
    }
}

/// Takes `fe` of Nitori's power: whether she had it.
pub fn spend_energy(id: u32, fe: u32) -> bool {
    let fe = if fe == 0 { 0 } else { ((fe as f32 / stretch(id)).ceil() as u32).max(1) };
    let Ok(mut e) = ENERGY.lock() else { return false };
    match e.get_mut(&id) {
        Some(have) if *have >= fe => {
            *have -= fe;
            true
        }
        _ => false,
    }
}

/// One block of a placement for Nitori to build: where, and its state as `/setblock` reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildJob {
    pub at: [i32; 3],
    pub state: String,
}

/// Each Nitori's blocks to build, lowest first, as her owner's client last read them from their
/// Horizonmatica placement.
pub static BUILD_JOBS: LazyLock<Mutex<HashMap<u32, Vec<BuildJob>>>> = LazyLock::new(Default::default);

pub fn set_jobs(id: u32, jobs: Vec<BuildJob>) {
    if let Ok(mut j) = BUILD_JOBS.lock() {
        j.insert(id, jobs);
    }
}

pub fn jobs(id: u32) -> Vec<BuildJob> {
    BUILD_JOBS.lock().ok().and_then(|j| j.get(&id).cloned()).unwrap_or_default()
}

/// A block she put down, off her list until her owner's client sends it again.
pub fn job_done(id: u32, at: [i32; 3]) {
    if let Ok(mut j) = BUILD_JOBS.lock()
        && let Some(list) = j.get_mut(&id)
    {
        list.retain(|job| job.at != at);
    }
}

/// `minecraft:oak_stairs[facing=east,half=bottom]`: its block and its properties.
pub fn split_state(text: &str) -> Option<(&str, Vec<(&str, &str)>)> {
    let (name, props) = match text.split_once('[') {
        Some((name, rest)) => (name, rest.strip_suffix(']')?),
        None => (text, ""),
    };
    let props = props
        .split(',')
        .filter(|p| !p.is_empty())
        .map(|p| p.split_once('='))
        .collect::<Option<Vec<_>>>()?;
    (!name.is_empty()).then_some((name, props))
}

#[cfg(test)]
mod nitori_tests {
    use super::*;

    #[test]
    fn a_punch_knocks_ooedo_the_way_the_puncher_faces() {
        let r = |v: [f64; 3]| v.map(|x| (x * 100.0).round() as i32);
        assert_eq!(r(punched_away(0.0, [0.0; 3])), [0, 35, 90]);
        assert_eq!(r(punched_away(90.0, [0.0; 3])), [-90, 35, 0]);
        assert_eq!(r(punched_away(180.0, [0.1, -0.5, 0.0])), [10, 35, -90]);
    }

    #[test]
    fn nitori_battery_cell_is_the_grid_s_last() {
        for slot in 0..BAUBLE_SLOTS {
            assert_eq!(bauble_cell(bauble_slot_cell(slot), 0), Some(Some(slot)));
        }
        assert_eq!(bauble_slot_cell(BAUBLE_SLOTS - 1), 23);
    }

    #[test]
    fn a_state_splits_into_its_block_and_properties() {
        assert_eq!(split_state("minecraft:stone"), Some(("minecraft:stone", vec![])));
        assert_eq!(
            split_state("minecraft:oak_stairs[facing=east,half=bottom]"),
            Some(("minecraft:oak_stairs", vec![("facing", "east"), ("half", "bottom")]))
        );
        assert_eq!(split_state("minecraft:oak_stairs[facing]"), None);
        assert_eq!(split_state("[a=b]"), None);
    }

    #[test]
    fn nitori_spends_only_the_power_she_has() {
        set_energy(7_000_001, 150);
        assert!((stretch_of(&[]) - 1.0).abs() < 1e-6);
        assert!((stretch_of(&[PUPPETEER_TAG.to_string()]) - 1.5).abs() < 1e-6);
        assert!((stretch_of(&[PUPPETEER_TAG.to_string(), HEART_ON_TAG.to_string()]) - 1.75).abs() < 1e-6);
        assert!((stretch_of(&[HEART_ON_TAG.to_string()]) - 1.0).abs() < 1e-6);
        assert!(spend_energy(7_000_001, NITORI_BLOCK_FE));
        assert!(!spend_energy(7_000_001, NITORI_BLOCK_FE));
        assert_eq!(energy(7_000_001), Some(50));
        set_energy(7_000_001, 1_000_000);
        assert_eq!(energy(7_000_001), Some(1_000_000));
        assert!(wears_nothing(NITORI) && wears_nothing(JOON) && !wears_nothing(EIRIN));
    }
}

/// How the game lays over the player it draws now, from standing upright at their feet and facing
/// ahead: moved by, then turned about an axis by degrees.
pub type Lean = ([f32; 3], [f32; 3], f32);

thread_local! {
    static LEAN: std::cell::Cell<Option<Lean>> = const { std::cell::Cell::new(None) };
}

/// Told before the mods draw on a player (`mixins/player_lean.rs`).
pub fn set_player_lean(lean: Option<Lean>) {
    LEAN.with(|l| l.set(lean));
}

pub fn player_lean() -> Option<Lean> {
    LEAN.with(std::cell::Cell::get)
}

#[cfg(test)]
mod tree_tests {
    use super::*;

    #[test]
    fn a_felled_tree_is_replanted_on_its_own_ground() {
        assert!(plants_on("minecraft:oak_sapling", "minecraft:grass_block"));
        assert!(plants_on("minecraft:spruce_sapling", "minecraft:podzol"));
        assert!(!plants_on("minecraft:oak_sapling", "minecraft:stone"));
        assert!(!plants_on("minecraft:oak_sapling", "minecraft:oak_log"));
        assert!(plants_on("minecraft:crimson_fungus", "minecraft:crimson_nylium"));
        assert!(plants_on("minecraft:mangrove_propagule", "minecraft:mud"));
        assert!(!plants_on("minecraft:oak_sapling", "minecraft:mud"));
        let t = [10, 64, 10];
        // One trunk: its own spot, if the ground takes a sapling.
        assert_eq!(replant_spots(t, &[(t, true)]), vec![t]);
        assert!(replant_spots(t, &[(t, false)]).is_empty());
        // A 2×2 trunk: all four, the trunk's spot first.
        let square = [([11, 64, 10], true), ([10, 64, 11], true), ([11, 64, 11], true), (t, true)];
        let spots = replant_spots(t, &square);
        assert_eq!(spots.len(), 4);
        assert_eq!(spots[0], t);
        // Only three good spots, or a low branch on the layer: just the trunk's own.
        assert_eq!(replant_spots(t, &[([11, 64, 10], true), ([10, 64, 11], false), ([11, 64, 11], true), (t, true)]), vec![t]);
        assert_eq!(replant_spots(t, &[([13, 64, 10], true), (t, true)]), vec![t]);
    }

    #[test]
    fn only_a_doll_with_nothing_to_strike_with_punches() {
        assert_eq!(blow_of(Some(Kind::Eirin)), PUNCH);
        assert_eq!(blow_of(Some(Kind::Nitori)), PUNCH);
        assert_eq!(blow_of(Some(Kind::Shanghai)), ATTACK_STRENGTH);
        assert_eq!(blow_of(Some(Kind::Horai)), ATTACK_STRENGTH);
    }

    #[test]
    fn only_an_owners_own_hand_hurts_their_doll() {
        assert!(by_hand("minecraft:player_attack") && by_hand("player_attack"));
        for kind in ["minecraft:thrown", "minecraft:mob_attack", "minecraft:indirect_magic", "arcadiandream:danmaku", "minecraft:lightning_bolt"] {
            assert!(!by_hand(kind), "{kind}");
        }
    }

    #[test]
    fn a_gusts_danmaku_fan_out_ahead() {
        for wave in 0..GUST_WAVES {
            let fan = gust_fan([0.0, 1.0], wave);
            assert_eq!(fan.len() as i32, GUST_SHOTS);
            assert!(fan.iter().all(|w| w[1] > 0.6 && (w[0].hypot(w[1]) - 1.0).abs() < 1e-9));
        }
        assert_eq!(gust_fan([0.0, 1.0], 0)[3], [0.0, 1.0]);
    }

    #[test]
    fn an_arrow_waits_for_who_is_in_its_way() {
        let (from, to) = ([0.0, 1.0, 0.0], [10.0, 1.0, 0.0]);
        assert!(in_the_way(from, to, [5.0, 1.0, 0.5]));
        assert!(!in_the_way(from, to, [5.0, 1.0, 3.0]));
        assert!(!in_the_way(from, to, [-1.0, 1.0, 0.0]) && !in_the_way(from, to, [12.0, 1.0, 0.0]));
    }

    #[test]
    fn a_drawn_bow_goes_among_the_swings() {
        let id = 0xFFFF_0B0E;
        set_pull(id, true);
        assert!(swings().iter().any(|&(i, t)| i == id && (PULL_MARK..=PULL_MARK + 1.0).contains(&t)));
        set_pull(id, false);
        assert!(pull_of(id).is_none() && swings().iter().all(|s| s.0 != id));
    }
}

static TEND_FOES: LazyLock<Mutex<HashMap<u32, (u32, std::time::Instant)>>> = LazyLock::new(Default::default);

pub fn set_tend_foe(id: u32, foe: u32) {
    if let Ok(mut f) = TEND_FOES.lock() {
        f.insert(id, (foe, std::time::Instant::now()));
    }
}

pub fn tend_foe(id: u32) -> Option<u32> {
    TEND_FOES.lock().ok()?.get(&id).filter(|(_, t)| t.elapsed() < std::time::Duration::from_millis(2500)).map(|(f, _)| *f)
}

/// Ooedo dolls that went off, for the api crate to see whether they stay out.
pub static OOEDO_BLEW: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub fn ooedo_blew(id: u32) {
    if let Ok(mut q) = OOEDO_BLEW.lock()
        && q.len() < 64
        && !q.contains(&id)
    {
        q.push(id);
    }
}

pub fn take_ooedo_blasts() -> Vec<u32> {
    OOEDO_BLEW.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

#[cfg(test)]
mod flock_tests {
    use super::*;

    #[test]
    fn followers_fly_in_rows_behind() {
        let owner = OwnerSeen { position: [0.0, 100.0, 0.0], velocity: [1.0, 0.0, 0.0], ..OwnerSeen::default() };
        let spots: Vec<[f64; 3]> = (0..12).map(|i| flock_spot(&owner, i)).collect();
        for (i, a) in spots.iter().enumerate() {
            assert!(a[0] <= -BEHIND && a[1] > 100.0, "behind one who goes east: {a:?}");
            for b in &spots[..i] {
                assert!((a[0] - b[0]).hypot(a[2] - b[2]) > 1.0, "none in another");
            }
        }
        // Hanging still and looking south, behind is north.
        let still = OwnerSeen { velocity: [0.0; 3], ..owner };
        assert!(flock_spot(&still, 0)[2] < -2.0);
        // It catches up with one who flies off, and then keeps its place.
        let (mut o, mut at) = (owner, [-6.0, 92.0, 3.0]);
        for _ in 0..80 {
            o.position[0] += 1.0;
            let v = flock_step(at, flock_spot(&o, 2), o.velocity);
            at = [0, 1, 2].map(|i| at[i] + v[i]);
        }
        // Where they will be once the owner's own move is seen: a tick ahead.
        o.position[0] += 1.0;
        let spot = flock_spot(&o, 2);
        assert!((0..3).all(|i| (at[i] - spot[i]).abs() < 0.2), "{at:?} {spot:?}");
    }

    #[test]
    fn each_follower_has_its_own_place() {
        assert_eq!((flock_place(0xF10C, 71, 5), flock_place(0xF10C, 70, 5), flock_place(0xF10C, 71, 6)), (0, 0, 1));
        // One long unheard of is out.
        assert_eq!(flock_place(0xF10C, 71, 100), 0);
    }
}
