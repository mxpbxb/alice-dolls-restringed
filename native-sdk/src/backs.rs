//! What dolls do on their owner's back beyond the effects they give on the head (`worn.rs`):
//!
//! - Horai (every kind) and Patchouli: Night Vision (Horai's only underground, below Y 50).
//! - Germany: Luck. Marisa: Speed. Reimu: Absorption, now and then. Aya: Speed I (Speed II rides
//!   the head). Wakasagi: Dolphin's Grace. Goliath and Netherite Goliath: Resistance.
//! - Ooedo: half the harm from explosions. London: ender pearls never hurt, and eyes of ender
//!   never break.
//! - Yuuka: crops round her owner grow faster. Joon: villagers trade a little cheaper, less than
//!   Hero of the Village. Alice: the owner's dolls near her are tougher and hit harder.
//!
//! Yukari's cheaper gaps are Yukari Gaps' own, and Nitori's cheaper tools Kappa Tech's: they look
//! at the back slots themselves.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use mod_api::{Hand, HostBlockStates, ItemPlace, ServerHost};

use crate::Doll;
use crate::goals;
use crate::players::PlayerView;
use crate::stacks::DollStack;

/// An effect for `ticks`, hidden as the others the dolls give are.
fn effect(host: &mut dyn ServerHost, player: u128, effect: &str, amplifier: i32, ticks: i32) {
    let Some(p) = host.player(player) else { return };
    let Some(living) = host.living(p.entity()) else { return };
    let Some(key) = host.effect_key(effect) else { return };
    living.add_effect(host, &mod_api::ActiveEffect::new(key, ticks, amplifier, true, false, false));
}

fn has_effect(host: &dyn ServerHost, player: u128, effect: &str) -> bool {
    host.player(player)
        .and_then(|p| host.living(p.entity()))
        .zip(host.effect_key(effect))
        .is_some_and(|(living, key)| living.effect(host, key).is_some())
}

fn any(dolls: &[&'static Doll], names: &[&str]) -> bool {
    dolls.iter().any(|d| names.contains(&d.name))
}

/// Once a second, for each player with dolls on their back.
pub(crate) fn give(host: &mut dyn ServerHost, p: &PlayerView, dolls: &[&'static Doll], second: u32) {
    let horai = any(dolls, &[goals::HORAI, goals::DIAMOND_HORAI, goals::NETHERITE_HORAI]);
    // Night Vision flickers in its last ten seconds: kept well above that.
    if any(dolls, &[goals::PATCHOULI]) || (horai && p.position[1] < 50.0) {
        effect(host, p.uuid, "minecraft:night_vision", 0, 300);
    }
    if any(dolls, &[goals::GERMANY]) {
        effect(host, p.uuid, "minecraft:luck", 0, 60);
    }
    if any(dolls, &[goals::MARISA, goals::AYA]) {
        effect(host, p.uuid, "minecraft:speed", 0, 60);
    }
    if any(dolls, &[goals::WAKASAGI]) {
        effect(host, p.uuid, "minecraft:dolphins_grace", 0, 60);
    }
    if any(dolls, &[goals::GOLIATH, goals::NETHERITE_GOLIATH]) {
        effect(host, p.uuid, "minecraft:resistance", 0, 60);
    }
    // Absorption fills its hearts when given: a minute's, given again only once it is over.
    if any(dolls, &[goals::REIMU]) && !has_effect(host, p.uuid, "minecraft:absorption") {
        effect(host, p.uuid, "minecraft:absorption", 0, 1200);
    }
    if any(dolls, &[goals::YUUKA]) {
        grow_crops(host, p, second);
    }
    if any(dolls, &[goals::ALICE]) {
        cheer_dolls(host, p);
    }
    if any(dolls, &[goals::JOON]) {
        cheaper_trades(host, p);
    }
}

// ---- Ooedo and London: the harm they spare ----

/// What an explosion does to `player`: half, with Ooedo on their back.
pub(crate) fn explosion_factor(player: u128, damage_type: &str) -> f32 {
    let ty = damage_type.strip_prefix("minecraft:").unwrap_or(damage_type);
    if matches!(ty, "explosion" | "player_explosion" | "fireworks" | "bad_respawn_point") && crate::worn::wears(player, goals::OOEDO) {
        0.5
    } else {
        1.0
    }
}

/// An ender pearl's landing does `player` no harm, with London on their back.
pub(crate) fn pearl_spared(player: u128, damage_type: &str) -> bool {
    damage_type.strip_prefix("minecraft:").unwrap_or(damage_type) == "ender_pearl" && crate::worn::wears(player, goals::LONDON)
}

// ---- London: eyes of ender never break ----
//
// The game decides when an eye is thrown whether it will break (one in five) and tells nobody. So
// each eye a London wearer throws is given back at once, and the eye it drops at the end of its
// flight, if it drops one, is taken away as it appears.

const EYE: &str = "minecraft:ender_eye";
/// An eye flies 80 ticks; it is looked for a little either side of that.
const EYE_FLIGHT: std::ops::RangeInclusive<u32> = 70..=100;

struct Throw {
    player: u128,
    hand: Hand,
    /// How many were in the hand before.
    before: u32,
    dimension: String,
    at: [f64; 3],
    tick: u32,
    /// The eye is known to have gone (and was given back): the drop is now looked for.
    thrown: bool,
}

static THROWS: Mutex<Vec<Throw>> = Mutex::new(Vec::new());

/// An eye used by a London wearer: looked at next tick, to see if it flew.
pub(crate) fn eye_used(host: &mut dyn ServerHost, stack: &mod_api::ItemStack, hand: Hand, player: u128, tick: u32) {
    if stack.item().id(host) != EYE || !crate::worn::wears(player, goals::LONDON) {
        return;
    }
    let Some(p) = host.player(player) else { return };
    let (Some(at), Some(level)) = (p.entity().position(host), p.level(host)) else { return };
    let dimension = level.dimension_id().to_owned();
    if let Ok(mut t) = THROWS.lock()
        && t.len() < 64
    {
        t.push(Throw { player, hand, before: stack.count(), dimension, at, tick, thrown: false });
    }
}

/// Each tick: an eye that left the hand is given back; old throws are forgotten.
pub(crate) fn eyes_tick(host: &mut dyn ServerHost, players: &[PlayerView], tick: u32) {
    let Ok(mut throws) = THROWS.lock() else { return };
    let mut refunds = Vec::new();
    throws.retain_mut(|t| {
        if t.thrown {
            return tick.wrapping_sub(t.tick) <= *EYE_FLIGHT.end();
        }
        if tick.wrapping_sub(t.tick) < 1 {
            return true;
        }
        let now = ItemPlace::PlayerHand { player: t.player, hand: t.hand }.stack(host);
        let left = now.filter(|s| s.item().id(host) == EYE).map_or(0, |s| s.count());
        if left + 1 == t.before {
            t.thrown = true;
            refunds.push(t.player);
            return true;
        }
        false
    });
    drop(throws);
    for player in refunds {
        if let Some(view) = players.iter().find(|p| p.uuid == player) {
            crate::give_or_drop(host, view, vec![DollStack::new(EYE, 1)]);
        }
    }
}

/// An item appearing: the eye a London wearer's thrown eye dropped is taken away.
pub(crate) fn item_joined(host: &mut dyn ServerHost, dimension: &str, entity: u32, at: [f64; 3], tick: u32) -> bool {
    let Ok(mut throws) = THROWS.lock() else { return false };
    let Some(i) = throws.iter().position(|t| {
        t.thrown
            && t.dimension == dimension
            && EYE_FLIGHT.contains(&tick.wrapping_sub(t.tick))
            && (t.at[0] - at[0]).hypot(t.at[2] - at[2]) < 24.0
    }) else {
        return false;
    };
    let is_eye = host
        .entity(entity)
        .and_then(|e| host.item_entity(e))
        .and_then(|item| item.stack(host))
        .is_some_and(|s| s.item().id(host) == EYE && s.count() == 1);
    if is_eye {
        throws.remove(i);
    }
    is_eye
}

// ---- Yuuka: crops grow faster ----

const CROP_REACH: i32 = 8;
/// Blocks looked at a second, of the 17 by 5 by 17 round the owner.
const CROP_TRIES: u32 = 24;

fn mix(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn grow_crops(host: &mut dyn ServerHost, p: &PlayerView, second: u32) {
    let Some(level) = host.level(&p.dimension) else { return };
    let base = p.position.map(|v| v.floor() as i32);
    for i in 0..CROP_TRIES {
        let r = mix(second.wrapping_mul(CROP_TRIES).wrapping_add(i) ^ (p.uuid as u32));
        let side = (2 * CROP_REACH + 1) as u32;
        let at = [base[0] + (r % side) as i32 - CROP_REACH, base[1] + ((r >> 8) % 5) as i32 - 2, base[2] + ((r >> 16) % side) as i32 - CROP_REACH];
        let Some(block) = level.block(host, at) else { continue };
        if host.block_in_tag(block, "minecraft:crops") != Some(true) {
            continue;
        }
        let Some(state) = level.block_state(host, at) else { continue };
        let states = host.block_states();
        let Some(age) = state.property(&states, "age").ok().flatten().and_then(|a| a.parse::<u32>().ok()) else { continue };
        // A state past the crop's last age doesn't exist: that one is grown.
        let Ok(older) = state.with(&states, "age", &(age + 1).to_string()) else { continue };
        let _ = level.set_block(host, at, older, mod_api::BlockUpdateFlags::CLIENTS);
    }
}

// ---- Alice: her owner's dolls near her are stronger ----

const CHEER_REACH: f64 = 16.0;

fn cheer_dolls(host: &mut dyn ServerHost, p: &PlayerView) {
    let mine: Vec<u32> = crate::KNOWN.lock().map(|k| k.iter().filter(|(_, k)| k.owner == p.uuid).map(|(id, _)| *id).collect()).unwrap_or_default();
    for id in mine {
        let Some(entity) = host.entity(id) else { continue };
        let near = entity.level(host).is_some_and(|l| l.dimension_id() == p.dimension)
            && entity.position(host).is_some_and(|at| (0..3).map(|i| (at[i] - p.position[i]).powi(2)).sum::<f64>() <= CHEER_REACH * CHEER_REACH);
        if !near {
            continue;
        }
        let Some(living) = host.living(entity) else { continue };
        for (effect, amplifier) in [("minecraft:health_boost", 0), ("minecraft:strength", 0), ("minecraft:resistance", 0), ("minecraft:regeneration", 0)] {
            if let Some(key) = host.effect_key(effect) {
                living.add_effect(host, &mod_api::ActiveEffect::new(key, 60, amplifier, true, false, false));
            }
        }
    }
}

// ---- Joon: a little cheaper, less than Hero of the Village ----

/// Of each price, what Joon takes off: half Hero of the Village I's 30%.
const JOON_OFF: f32 = 0.15;

/// Villagers already made cheaper, by their trader, for this time trading.
static CHEAPENED: LazyLock<Mutex<HashSet<(u32, u128)>>> = LazyLock::new(Default::default);

fn cheaper_trades(host: &mut dyn ServerHost, p: &PlayerView) {
    let Some(level) = host.level(&p.dimension) else { return };
    let near = level.entities_in(host, p.position.map(|v| v - 8.0), p.position.map(|v| v + 8.0)).unwrap_or_default();
    for entity in near {
        let Some(merchant) = host.merchant(entity) else { continue };
        let trading = merchant.trading_player(host).is_some_and(|t| t.uuid() == p.uuid);
        let key = (entity.id(), p.uuid);
        let Ok(mut done) = CHEAPENED.lock() else { return };
        if !trading {
            done.remove(&key);
            continue;
        }
        if !done.insert(key) {
            continue;
        }
        drop(done);
        for (i, mut offer) in merchant.offers(host).unwrap_or_default().into_iter().enumerate() {
            let off = (offer.base_cost_a.stack.count() as f32 * JOON_OFF).floor() as i32;
            if off > 0 {
                offer.special_price_diff -= off;
                let _ = merchant.set_offer(host, i as u32, offer);
            }
        }
    }
}

// ---- Drops ----

/// The drops of a block `player` broke, as a furnace would give them back.
pub(crate) fn smelt_drops(host: &mut dyn ServerHost, player: u128, dimension: &str, drops: &mut [mod_api::ItemStack]) {
    if !crate::worn::wears(player, goals::GRAND_GUIGNOL) {
        return;
    }
    let Some(level) = host.level(dimension) else { return };
    let Ok(smelting) = mod_api::Identifier::parse("minecraft:smelting") else { return };
    for drop in drops.iter_mut() {
        let count = drop.count();
        let mut one = drop.clone();
        if one.set_count(1).is_err() {
            continue;
        }
        let Ok(Some(found)) = level.recipe_for(host, &smelting, &mod_api::RecipeInput::Single(one)) else { continue };
        let mut out = found.output;
        if out.set_count((out.count() * count).min(64)).is_ok() {
            *drop = out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ooedo_halves_blasts_only() {
        assert_eq!(explosion_factor(1, "minecraft:explosion"), 1.0, "nobody wears her");
        assert!(!pearl_spared(1, "minecraft:ender_pearl"));
    }

    #[test]
    fn spots_spread_round_the_owner() {
        let seen: HashSet<u32> = (0..200).map(|i| mix(i) % 17).collect();
        assert_eq!(seen.len(), 17);
    }

    #[test]
    fn an_eye_drop_is_looked_for_round_its_flight() {
        assert!(EYE_FLIGHT.contains(&80) && !EYE_FLIGHT.contains(&10));
    }
}
