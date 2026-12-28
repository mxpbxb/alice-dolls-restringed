
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use mod_api::{Hand, HostTransaction, ItemPlace, ItemResource, ServerHost, Tag, Text};

use crate::players::{DollPlayerAccess, PlayerView};
use crate::stacks::StackData;
use crate::ItemStack;

pub(crate) const LANCE_ITEM: &str = "alice_dolls:alice_lance";
const MARK: &str = "wl";
const CONJURED: &str = "wl:c";
pub(crate) const DAMAGE: f32 = 14.0;
const SWEEP: f32 = DAMAGE - 2.0;
const REACH: f64 = 5.0;
const SWEEP_REACH: f64 = 4.0;
const DELAY: u64 = 12;
const SWEEP_DELAY: u64 = 5;
const BREACH: f32 = 4.0;
const THRUST_ARC: f64 = 0.35;
const SWEEP_ARC: f64 = 0.0;
const AGAIN: u64 = 10;
const PRESS: u64 = 8;
pub(crate) const STOOD: u8 = 0;
pub(crate) const STANCE: u8 = 1;
pub(crate) const SWEEPING: u8 = 2;
pub(crate) const THRUSTING: u8 = 3;
pub(crate) const THRUST_ONE: u8 = 4;
const QUICK_DELAY: u64 = 3;

pub(crate) fn lance(conjured: bool) -> ItemStack {
    let mut paper = ItemStack::new("minecraft:paper", 1);
    paper.extra = Some(Box::new(StackData {
        custom_name: Some(Tag::String(if conjured { CONJURED } else { MARK }.into())),
        ..StackData::default()
    }));
    let mut s = ItemStack::new(LANCE_ITEM, 1);
    s.extra = Some(Box::new(StackData {
        custom_name: conjured.then(|| Tag::String("Alice's Lance (conjured)".into())),
        enchantments: vec![("minecraft:sharpness".into(), 5)],
        container: vec![(0, paper)],
        ..StackData::default()
    }));
    s
}

pub(crate) fn kind_of(stack: &ItemStack) -> Option<bool> {
    if stack.item != LANCE_ITEM {
        return None;
    }
    let (_, paper) = stack.container().iter().find(|(i, _)| *i == 0)?;
    match paper.extra.as_deref()?.custom_name.as_ref()? {
        Tag::String(n) => match n.to_string_lossy().as_ref() {
            MARK => Some(false),
            CONJURED => Some(true),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Clone, Debug)]
struct Stance {
    since: u64,
    put_by: Option<ItemStack>,
}

#[derive(Default)]
struct State {
    stances: HashMap<u128, Stance>,
    strikes: HashMap<u128, (u64, bool)>,
    owed: HashMap<u128, ItemStack>,
    pushes: Vec<(String, u32, [f64; 3])>,
    struck: Vec<(u32, u32)>,
    told: Vec<(u128, u8)>,
    rest: HashMap<u128, u64>,
    quick: HashMap<u128, u64>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
static HOLDERS: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);
static FALLS: LazyLock<Mutex<HashMap<u32, [f64; 2]>>> = LazyLock::new(Default::default);
const SMASH_FALL: f64 = 1.5;
const SMASH_SHARE: f32 = 0.75;
static TICKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static STRIKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn now() -> u64 {
    TICKS.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn blow(striker: u32, victim: u32, damage_type: &str) -> Option<f32> {
    let melee = damage_type.strip_prefix("minecraft:").unwrap_or(damage_type) == "player_attack";
    if STRIKING.load(std::sync::atomic::Ordering::Relaxed) || !(melee && HOLDERS.lock().ok()?.contains(&striker)) {
        return None;
    }
    if let Ok(mut s) = STATE.lock()
        && s.struck.len() < 64
    {
        s.struck.push((striker, victim));
    }
    let fall = FALLS.lock().ok().and_then(|mut f| {
        let e = f.get_mut(&striker)?;
        let fall = e[0] - e[1];
        e[0] = e[1];
        Some(fall)
    });
    Some(DAMAGE + smash(fall.unwrap_or(0.0)))
}

fn smash(fall: f64) -> f32 {
    if fall <= SMASH_FALL {
        return 0.0;
    }
    let f = fall as f32;
    let mace = if f <= 3.0 { 4.0 * f } else if f <= 8.0 { 12.0 + 2.0 * (f - 3.0) } else { 22.0 + (f - 8.0) };
    mace * SMASH_SHARE
}

fn track_falls(host: &mut dyn ServerHost) {
    let ids: Vec<u32> = HOLDERS.lock().map(|h| h.iter().copied().collect()).unwrap_or_default();
    let mut now = HashMap::new();
    for id in ids {
        let Some(e) = host.entity(id) else { continue };
        let (Some(at), vy) = (e.position(host), e.velocity(host).map_or(0.0, |v| v[1])) else { continue };
        now.insert(id, (at[1], vy));
    }
    let Ok(mut f) = FALLS.lock() else { return };
    f.retain(|id, _| now.contains_key(id));
    for (id, (y, vy)) in now {
        let e = f.entry(id).or_insert([y, y]);
        e[0] = if vy >= -0.01 { y } else { e[0].max(y) };
        e[1] = y;
    }
}

fn held(host: &mut dyn ServerHost, player: u128, hand: Hand) -> Option<ItemStack> {
    let stack = ItemPlace::PlayerHand { player, hand }.stack(host)?;
    ItemStack::from_game(host, &stack)
}

fn look(p: &PlayerView) -> [f64; 3] {
    let (yaw, pitch) = (f64::from(p.yaw).to_radians(), f64::from(p.pitch).to_radians());
    [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()]
}

fn tell(host: &mut dyn ServerHost, player: u128, text: &str) {
    host.action_bar(player, Text::literal(text));
}

pub(crate) fn used(host: &mut dyn ServerHost, player: u128, stack: &ItemStack) -> bool {
    if kind_of(stack) != Some(false) {
        return false;
    }
    if !in_stance(player) {
        let resting = STATE.lock().is_ok_and(|s| s.rest.get(&player).is_some_and(|r| *r > now()) || s.strikes.contains_key(&player));
        if !resting {
            enter(host, player);
        }
        return true;
    }
    let Ok(mut s) = STATE.lock() else { return true };
    let fresh = s.stances.get(&player).is_some_and(|st| now() < st.since + PRESS);
    if !fresh && !s.strikes.contains_key(&player) {
        s.strikes.insert(player, (now() + DELAY, true));
        s.told.push((player, THRUSTING));
    }
    drop(s);
    let _ = host;
    true
}

pub(crate) fn swung(host: &mut dyn ServerHost, player: u128) -> bool {
    let Ok(mut s) = STATE.lock() else { return false };
    let Some(since) = s.stances.get(&player).map(|st| st.since) else { return false };
    if now() < since + 3 || s.strikes.contains_key(&player) {
        return true;
    }
    s.strikes.insert(player, (now() + SWEEP_DELAY, false));
    s.told.push((player, SWEEPING));
    drop(s);
    drop_twin(host, player);
    true
}

fn drop_twin(host: &mut dyn ServerHost, player: u128) {
    let off = ItemPlace::PlayerHand { player, hand: Hand::Off };
    if let Some(s) = off.stack(host)
        && ItemStack::from_game(host, &s).is_some_and(|m| kind_of(&m) == Some(true))
    {
        let resource = ItemResource::of(&s);
        let _ = host.transaction(|host, tx| if off.extract(host, tx, &resource, 1) == 1 { Ok(()) } else { Err(()) });
    }
}

fn enter(host: &mut dyn ServerHost, player: u128) {
    let _ = host;
    STATE.lock().ok().map(|mut s| {
        s.stances.insert(player, Stance { since: now(), put_by: None });
        s.told.push((player, STANCE));
    });
}

pub(crate) fn quick_thrust(player: u128) {
    let Ok(mut s) = STATE.lock() else { return };
    if s.strikes.contains_key(&player) || s.quick.contains_key(&player) {
        return;
    }
    s.quick.insert(player, now() + QUICK_DELAY);
    s.told.push((player, THRUST_ONE));
}

pub(crate) fn in_stance(player: u128) -> bool {
    STATE.lock().is_ok_and(|s| s.stances.contains_key(&player))
}

pub(crate) fn stand(host: &mut dyn ServerHost, player: u128) {
    let Some(stance) = STATE.lock().ok().and_then(|mut s| {
        s.strikes.remove(&player);
        let st = s.stances.remove(&player);
        if st.is_some() {
            s.told.push((player, STOOD));
            s.rest.insert(player, now() + AGAIN);
        }
        st
    }) else {
        return;
    };
    drop_twin(host, player);
    if let Some(back) = stance.put_by {
        let alive = host.server_players().iter().any(|p| p.uuid == player && p.health > 0.0);
        let left = if alive { give_to_off_hand(host, player, back) } else { Some(back) };
        if let Some(left) = left {
            STATE.lock().ok().map(|mut s| s.owed.insert(player, left));
        }
    }
}

fn give_to_off_hand(host: &mut dyn ServerHost, player: u128, stack: ItemStack) -> Option<ItemStack> {
    let off = ItemPlace::PlayerHand { player, hand: Hand::Off };
    if let Some(game) = stack.to_game(host) {
        let resource = ItemResource::of(&game);
        let count = stack.count;
        if host.transaction(|host, tx| if off.insert(host, tx, &resource, count) == count { Ok(()) } else { Err(()) }).is_ok() {
            return None;
        }
    }
    host.give_doll_stack(player, stack)
}

pub(crate) fn returned(host: &mut dyn ServerHost, player: u128) {
    if let Some(stack) = STATE.lock().ok().and_then(|mut s| s.owed.remove(&player))
        && let Some(left) = host.give_doll_stack(player, stack)
    {
        STATE.lock().ok().map(|mut s| s.owed.insert(player, left));
    }
}

pub(crate) fn pound(dimension: &str, id: u32, dir: [f64; 3]) {
    STATE.lock().ok().map(|mut s| s.pushes.push((dimension.to_owned(), id, dir)));
}

pub(crate) fn take_told() -> Vec<(u128, u8)> {
    STATE.lock().map(|mut s| std::mem::take(&mut s.told)).unwrap_or_default()
}

pub(crate) fn tick(host: &mut dyn ServerHost) {
    let t = TICKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let (mut pushes, struck) = STATE.lock().map(|mut s| (std::mem::take(&mut s.pushes), std::mem::take(&mut s.struck))).unwrap_or_default();
    for (striker, victim) in struck {
        let (Some(a), Some(b)) = (host.entity(striker), host.entity(victim)) else { continue };
        let (Some(from), Some(to), Some(level)) = (a.position(host), b.position(host), b.level(host)) else { continue };
        let d = [to[0] - from[0], 0.0, to[2] - from[2]];
        let len = (d[0] * d[0] + d[2] * d[2]).sqrt().max(1e-6);
        pushes.push((level.dimension_id().to_owned(), victim, [d[0] / len, 0.0, d[2] / len]));
    }
    for (dimension, id, dir) in pushes {
        if let Some(e) = crate::entity_in_level(host, &dimension, id) {
            let _ = e.set_velocity(host, [dir[0] * 1.3, 0.55, dir[2] * 1.3]);
        }
    }
    track_falls(host);
    let due: Vec<(u128, bool)> = STATE
        .lock()
        .map(|s| s.strikes.iter().filter(|(_, (at, _))| *at <= t).map(|(&p, &(_, paired))| (p, paired)).collect())
        .unwrap_or_default();
    for (player, paired) in due {
        STRIKING.store(true, std::sync::atomic::Ordering::Relaxed);
        strike(host, player, paired, false);
        STRIKING.store(false, std::sync::atomic::Ordering::Relaxed);
        stand(host, player);
    }
    let quick: Vec<u128> = STATE
        .lock()
        .map(|mut s| {
            let due: Vec<u128> = s.quick.iter().filter(|(_, at)| **at <= t).map(|(p, _)| *p).collect();
            for p in &due {
                s.quick.remove(p);
            }
            due
        })
        .unwrap_or_default();
    for player in quick {
        STRIKING.store(true, std::sync::atomic::Ordering::Relaxed);
        strike(host, player, true, true);
        STRIKING.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    for p in host.server_players() {
        let (stanced, busy, resting) = STATE
            .lock()
            .map(|s| (s.stances.contains_key(&p.uuid), s.strikes.contains_key(&p.uuid), s.rest.get(&p.uuid).is_some_and(|r| *r > t)))
            .unwrap_or((false, true, true));
        let _ = (stanced, resting);
        if busy {
            continue;
        }
    }
    if t % 20 != 0 {
        return;
    }
    let mut holders = HashSet::new();
    for p in host.server_players() {
        let main = held(host, p.uuid, Hand::Main);
        if main.as_ref().and_then(kind_of).is_some() {
            if let Ok(id) = u32::try_from(p.entity_id) {
                holders.insert(id);
            }
            if let Some(living) = host.player(p.uuid).and_then(|pl| host.living(pl.entity()))
                && let Some(key) = host.effect_key("minecraft:slowness")
            {
                living.add_effect(host, &mod_api::ActiveEffect::new(key, 30, 0, true, true, true));
            }
        } else if in_stance(p.uuid) {
            stand(host, p.uuid);
        }
        let paired = STATE.lock().is_ok_and(|s| s.stances.contains_key(&p.uuid));
        for (i, s) in host.player_stacks(p.uuid).into_iter().enumerate() {
            let Some(s) = s else { continue };
            if kind_of(&s) != Some(true) || (paired && i == 36) {
                continue;
            }
            let slot = if i == 36 { -106 } else { i as i32 };
            let place = ItemPlace::PlayerSlot { player: p.uuid, slot };
            if let Some(g) = place.stack(host) {
                let resource = ItemResource::of(&g);
                let _ = host.transaction(|host, tx| if place.extract(host, tx, &resource, 1) == 1 { Ok(()) } else { Err(()) });
            }
        }
    }
    HOLDERS.lock().ok().map(|mut h| *h = holders);
}

fn armor_factor(damage: f32, armor: f32, toughness: f32) -> f32 {
    let kept = (armor - 4.0 * damage / (toughness + 8.0)).clamp(armor * 0.2, 20.0);
    1.0 - kept / 25.0
}

fn breached(damage: f32, armor: f32, toughness: f32) -> f32 {
    let full = armor_factor(damage, armor, toughness);
    if full <= 0.0 {
        return damage;
    }
    damage * armor_factor(damage, armor * (1.0 - 0.15 * BREACH).max(0.0), toughness) / full
}

fn strike(host: &mut dyn ServerHost, player: u128, paired: bool, single: bool) {
    let Some(p) = host.server_players().into_iter().find(|p| p.uuid == player) else { return };
    let Some(me) = host.player(player).map(|pl| pl.entity()) else { return };
    let Some(level) = me.level(host) else { return };
    let dir = look(&p);
    let eye = [p.position[0], p.position[1] + f64::from(p.eye_height), p.position[2]];
    let min = p.position.map(|v| v - REACH - 1.0);
    let max = p.position.map(|v| v + REACH + 1.0);
    let mut hit = 0;
    let mut targets = Vec::new();
    for e in level.entities_in(host, min, max).unwrap_or_default() {
        if e.id() == me.id() || host.living(e).is_none() || crate::tend::is_phantom(e.id()) {
            continue;
        }
        if crate::known(e.id()).is_some_and(|k| k.owner == player) {
            continue;
        }
        let Some(at) = e.position(host) else { continue };
        let to = [at[0] - eye[0], at[1] + 0.9 - eye[1], at[2] - eye[2]];
        let len = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
        let reach = if paired { REACH + 0.5 } else { SWEEP_REACH };
        if len > reach || len < 1e-6 {
            continue;
        }
        let facing = (to[0] * dir[0] + to[1] * dir[1] + to[2] * dir[2]) / len;
        if facing < if paired { THRUST_ARC } else { SWEEP_ARC } {
            continue;
        }
        if !crate::tend::in_sight(host, level, eye, at) {
            continue;
        }
        targets.push((e, facing, len));
    }
    if paired {
        targets.sort_by(|a, b| (b.1 - b.2 * 0.05).total_cmp(&(a.1 - a.2 * 0.05)));
        targets.truncate(1);
    }
    for (e, _, _) in targets {
        let was = e.velocity(host);
        if paired {
            let (armor, tough) = host.living(e).map_or((0.0, 0.0), |l| {
                (
                    l.attribute_value(host, "minecraft:armor").unwrap_or(0.0) as f32,
                    l.attribute_value(host, "minecraft:armor_toughness").unwrap_or(0.0) as f32,
                )
            });
            let damage = if single { DAMAGE } else { DAMAGE * 2.0 };
            e.hurt(host, "minecraft:player_attack", breached(damage, armor, tough), None, Some(me));
            pound(level.dimension_id(), e.id(), dir);
        } else {
            e.hurt(host, "minecraft:player_attack", SWEEP, None, Some(me));
            if let Some(v) = was {
                let _ = e.set_velocity(host, v);
            }
        }
        hit += 1;
    }
    let sound = if paired { "minecraft:entity.player.attack.strong" } else { "minecraft:entity.player.attack.sweep" };
    crate::player_sound(host, &p.dimension, sound, p.position, 1.0, if paired { 0.8 } else { 1.0 });
    if hit == 0 && !single {
        tell(host, player, "The blow met nothing");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thrust_goes_through_armor_as_breach_four() {
        assert_eq!(breached(28.0, 0.0, 0.0), 28.0);
        let hit = breached(28.0, 20.0, 8.0);
        assert!((hit * armor_factor(28.0, 20.0, 8.0) - 28.0 * armor_factor(28.0, 8.0, 8.0)).abs() < 1e-3);
        assert!(hit > 28.0);
    }

    #[test]
    fn a_falling_blow_hits_as_a_lighter_mace() {
        assert_eq!(smash(1.0), 0.0);
        assert_eq!(smash(3.0), 9.0);
        assert_eq!(smash(8.0), 16.5);
        assert_eq!(smash(18.0), 24.0);
    }

    #[test]
    fn her_lance_and_its_conjured_twin_are_told_apart() {
        assert_eq!(kind_of(&lance(false)), Some(false));
        assert_eq!(kind_of(&lance(true)), Some(true));
        assert_eq!(kind_of(&ItemStack::new(LANCE_ITEM, 1)), None);
        assert_eq!(lance(false).enchantment_level("minecraft:sharpness"), 5);
    }

    #[test]
    fn only_a_melee_blow_with_the_lance_is_hers() {
        HOLDERS.lock().unwrap().insert(77);
        assert_eq!(blow(77, 1, "minecraft:player_attack"), Some(DAMAGE));
        assert_eq!(blow(77, 1, "minecraft:arrow"), None);
        assert_eq!(blow(78, 1, "minecraft:player_attack"), None);
    }

    #[test]
    fn a_struck_blow_carries_no_push_of_its_own() {
        HOLDERS.lock().unwrap().insert(79);
        STRIKING.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(blow(79, 1, "minecraft:player_attack"), None);
        STRIKING.store(false, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(blow(79, 1, "minecraft:player_attack"), Some(DAMAGE));
    }
}
