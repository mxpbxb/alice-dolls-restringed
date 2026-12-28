//! A doll's effects on its owner stack with the same effect from anywhere else (a beacon, a
//! potion, another mod): Speed II from Aya and a beacon's Speed I make Speed IV's level less one,
//! Speed III; Eirin's Regeneration II and a potion's Regeneration I make Regeneration III.
//!
//! The game keeps only the strongest of one effect and hides the weaker under it, so the other
//! effect is read as it lands: when one comes while a doll's is on, the doll's is taken off first,
//! so the other lands where it can be read, and at the end of that tick the doll's goes back on
//! with the other's levels on top of its own, for as long as the other was to last.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use mod_api::{ActiveEffect, EffectKey, LivingRef, ServerHost};

/// How long a doll's effect is given for: it is given again each second while she is there.
const TICKS: i32 = 60;

struct Boost {
    /// The doll's own amplifier.
    base: i32,
    /// When a doll last gave it at that amplifier: of two dolls that give it, the stronger counts.
    based: u32,
    icon: bool,
    /// The amplifier last given, and the tick it runs out.
    ours: Option<i32>,
    until: u32,
    /// The same effect from elsewhere: its amplifier and the tick it ends (`u32::MAX`: never).
    other: Option<(i32, u32)>,
}

/// Whether an effect is one given here: short, and ambient. A beacon's is longer, a potion's isn't
/// ambient. So hers is known for hers after a relog, a restart or another doll's giving it, and
/// never piles onto itself.
fn from_a_doll(ambient: bool, duration: i32) -> bool {
    ambient && (0..=TICKS).contains(&duration)
}

/// Of two dolls that give the same effect, the stronger: the weaker counts once she hasn't given it
/// for longer than they take turns.
fn strongest(base: i32, based: u32, amplifier: i32, now: u32) -> (i32, u32) {
    if amplifier < base && now.saturating_sub(based) <= TURN { (base, based) } else { (amplifier, now) }
}
const TURN: u32 = 25;

static BOOSTS: LazyLock<Mutex<HashMap<(u128, String), Boost>>> = LazyLock::new(Default::default);
/// Set while a doll's effect is being given, so its own landing isn't taken for another's.
static ADDING: AtomicBool = AtomicBool::new(false);
/// Effects from elsewhere that landed this tick, to read at its end.
static LANDED: Mutex<Vec<(u128, String)>> = Mutex::new(Vec::new());

fn now() -> u32 {
    crate::worn::TICKS.load(Ordering::Relaxed)
}

/// What `amplifier` of a doll's comes to with `other` on top: the other's levels added to hers.
pub(crate) fn stacked(amplifier: i32, other: Option<i32>) -> i32 {
    (amplifier + other.map_or(0, |o| o + 1)).clamp(0, 127)
}

/// Keeps the stronger of what was known from elsewhere and what is there now.
fn note_other(b: &mut Boost, amplifier: i32, duration: i32, now: u32) {
    let end = if duration < 0 { u32::MAX } else { now.saturating_add(duration as u32) };
    let keep = b.other.is_some_and(|(a, e)| e > now && a > amplifier);
    if !keep {
        b.other = Some((amplifier, end));
    }
}

/// Gives `owner` a doll's `effect` at `amplifier`, stacked on the same effect from elsewhere.
pub(crate) fn give(host: &mut dyn ServerHost, owner: u128, effect: &str, amplifier: i32, icon: bool) {
    let Some(player) = host.player(owner) else { return };
    let Some(living) = host.living(player.entity()) else { return };
    let Some(key) = host.effect_key(effect) else { return };
    let now = now();
    let current = living.effect(host, key);
    let Ok(mut all) = BOOSTS.lock() else { return };
    let b = all.entry((owner, effect.to_owned())).or_insert(Boost { base: amplifier, based: now, icon, ours: None, until: 0, other: None });
    let (amplifier, based) = strongest(b.base, b.based, amplifier, now);
    b.base = amplifier;
    b.based = based;
    b.icon = icon;
    if b.other.is_some_and(|(_, end)| end <= now) {
        b.other = None;
    }
    // Another's on top, stronger or longer than a doll's ever is: read it.
    if let Some(cur) = current
        && !from_a_doll(cur.ambient, cur.duration)
    {
        note_other(b, cur.amplifier, cur.duration, now);
    }
    let total = stacked(amplifier, b.other.map(|(a, _)| a));
    // Less than before with nothing else under it (a doll taken off, or the other run out): the
    // stronger one comes off at once, not when it runs out.
    if b.ours.is_some_and(|o| o > total) && b.until > now && b.other.is_none() {
        living.remove_effect(host, key);
    }
    ADDING.store(true, Ordering::Relaxed);
    living.add_effect(host, &ActiveEffect::new(key, TICKS, total, true, true, true));
    ADDING.store(false, Ordering::Relaxed);
    b.ours = Some(total);
    b.until = now + TICKS as u32;
}

/// An effect about to land on `living`: if it is one a doll gives them and hers is on, hers comes
/// off so this one lands where it can be read.
pub(crate) fn landing(host: &mut dyn ServerHost, living: LivingRef, key: EffectKey) {
    if ADDING.load(Ordering::Relaxed) {
        return;
    }
    let Some(uuid) = living.entity().uuid(host) else { return };
    let name = key.id(host);
    let now = now();
    let Ok(mut all) = BOOSTS.lock() else { return };
    let Some(b) = all.get_mut(&(uuid, name.clone())) else { return };
    if b.ours.is_none() || b.until <= now {
        return;
    }
    living.remove_effect(host, key);
    b.ours = None;
    if let Ok(mut l) = LANDED.lock() {
        l.push((uuid, name));
    }
}

/// The end of each tick: what landed is read, and the dolls' effects go back on top of it.
pub(crate) fn server_tick(host: &mut dyn ServerHost) {
    let landed: Vec<_> = LANDED.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
    for (uuid, name) in landed {
        let Some(key) = host.effect_key(&name) else { continue };
        let Some(living) = host.player(uuid).and_then(|p| host.living(p.entity())) else { continue };
        let current = living.effect(host, key);
        let again = {
            let Ok(mut all) = BOOSTS.lock() else { continue };
            let Some(b) = all.get_mut(&(uuid, name.clone())) else { continue };
            if let Some(cur) = current
                && !from_a_doll(cur.ambient, cur.duration)
            {
                note_other(b, cur.amplifier, cur.duration, now());
            }
            (b.base, b.icon)
        };
        give(host, uuid, &name, again.0, again.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hers_never_piles_onto_itself() {
        assert!(from_a_doll(true, 60) && from_a_doll(true, 1));
        // A beacon's, a potion's, one without end.
        assert!(!from_a_doll(true, 340) && !from_a_doll(false, 40) && !from_a_doll(true, -1));
        // A Horai (0) beside a Diamond Horai (1): hers stays Haste II, until the Diamond one is gone.
        assert_eq!(strongest(1, 100, 0, 110), (1, 100));
        assert_eq!(strongest(1, 100, 0, 130), (0, 130));
        assert_eq!(strongest(0, 100, 1, 110), (1, 110));
    }

    #[test]
    fn levels_add_up() {
        // Aya's Speed II (1) with a beacon's Speed I (0): Speed III (2).
        assert_eq!(stacked(1, Some(0)), 2);
        // Eirin's Regeneration II (1) with Regeneration II from a potion (1): Regeneration IV (3).
        assert_eq!(stacked(1, Some(1)), 3);
        assert_eq!(stacked(1, None), 1);
    }
}
