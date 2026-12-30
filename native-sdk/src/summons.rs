//! The phantom doll of Alice's Grimoire (Lunatic's item asks here with tags): one of the dolls
//! that fight, or Eirin, Satori or Aya, in a random order, each once before any comes again. She follows Alice for a minute and is gone; the
//! next can be called [`REST`] ticks after that, one at a time. Asked for again while she is out she
//! is sent back at once, and then the next takes [`RECALL_REST`]. She has no menu, takes no orders,
//! picks nothing up and isn't saved.
//!
//! She comes a love level higher for every [`PE_A_LEVEL`] PE in her caller's heart, which stay
//! there. With heart PE to spare ([`PE_COST`]) her caller also has, while she is out, the first effect
//! that doll gives on the back, always at level I. Satori's sight comes whole, and for nothing. And while Alice holds the
//! book all her dolls hit harder, more so with her heart awake.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};

use mod_api::{Hand, ItemPlace, ServerHost, Text};

use crate::players::{DollPlayerAccess, PlayerView};
use crate::stacks::DollStack;
use crate::{goals, worn};

pub(crate) const BOOK: &str = "lunatic:alice_grimoire";
/// Lunatic sees this on a player who may call one now, takes the price and answers with [`ASK_TAG`];
/// without it, [`WHEN_TAG`] asks only how long is left.
const READY_TAG: &str = "alice_dolls.phantom_ready";
const ASK_TAG: &str = "alice_dolls.summon_phantom";
const WHEN_TAG: &str = "alice_dolls.phantom_when";
/// Lunatic's name tags: who a player is, and one who is everyone at once.
const ALICE_TAG: &str = "lunatic.character.Alice_Margatroid";
const ALL_TAG: &str = "lunatic.all_characters";
const AWAKE_TAG: &str = "gensokyo_flight.heart_awake";
const PE_LEVEL_TAG: &str = "gensokyo_flight.pe_level.";
/// Lunatic's `/lunatic recharge off` and `cost off`.
const NO_RECHARGE_TAG: &str = "lunatic.no_recharge";
const NO_COST_TAG: &str = "lunatic.no_cost";
const PE_COST_TAG: &str = "gensokyo_flight.pe_cost.";

pub(crate) const LIFE: u64 = 60 * 20;
pub(crate) const REST: u64 = 30 * 20;
/// The wait after she is sent back early, and how long she is out before she can be: the key
/// that called her may still be held.
pub(crate) const RECALL_REST: u64 = 45 * 20;
const RECALL_AFTER: u64 = 30;
pub(crate) const PE_COST: i32 = 3;
/// Her love level: one for each of these in the heart, and no more than a big heart holds.
const PE_A_LEVEL: i32 = 6;
const MOST_LEVELS: i32 = 8;
/// A call is tried this long before it is given up (her level may not be in place yet).
const TRY_FOR: u64 = 40;
/// Not ticked for this long, she is gone.
const LOST_AFTER: u64 = 100;
/// What the book makes of its holder's dolls' blows, and with an awake heart.
pub(crate) const BOOK_HARM: f32 = 1.1;
pub(crate) const AWAKE_HARM: f32 = 1.25;

/// Who may come: every doll that goes for enemies while she follows, and three of their own.
pub(crate) const POOL: [&str; 9] = [
    goals::SHANGHAI,
    goals::MARISA,
    goals::REIMU,
    goals::GOLIATH,
    goals::NETHERITE_GOLIATH,
    goals::PATCHOULI,
    goals::EIRIN,
    goals::SATORI,
    goals::AYA,
];

#[derive(Clone, Debug)]
struct Out {
    id: u32,
    doll: &'static str,
    dimension: String,
    ends: u64,
    seen: u64,
    /// Whether PE was paid for her effect.
    gift: bool,
}

#[derive(Clone, Debug, Default)]
struct Caller {
    out: Option<Out>,
    ready_at: u64,
    asked_until: u64,
}

/// Who is still to come for a caller, the next one last, and who came last.
#[derive(Clone, Debug, Default)]
struct Bag {
    left: Vec<&'static str>,
    last: Option<&'static str>,
}

impl Bag {
    /// The next to come: she stays so until she has come or is put off.
    fn next(&mut self, mut random: impl FnMut() -> u64) -> &'static str {
        if self.left.is_empty() {
            self.left = POOL.to_vec();
            for i in (1..self.left.len()).rev() {
                self.left.swap(i, (random() % (i as u64 + 1)) as usize);
            }
            // Never the same one twice running, from one round to the next.
            if self.left.last().copied() == self.last {
                self.left.rotate_right(1);
            }
        }
        self.left.last().copied().unwrap_or(POOL[0])
    }

    fn came(&mut self) {
        self.last = self.left.pop();
    }

    /// She could not come: the others go first.
    fn put_off(&mut self) {
        self.left.rotate_right(1);
    }
}

/// Kept while the game runs, whichever world it is in.
static BAGS: LazyLock<Mutex<HashMap<u128, Bag>>> = LazyLock::new(Default::default);

fn bag<T>(player: u128, with: impl FnOnce(&mut Bag) -> T) -> T {
    with(BAGS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).entry(player).or_default())
}

static NOW: AtomicU64 = AtomicU64::new(1);
static CALLERS: LazyLock<Mutex<HashMap<u128, Caller>>> = LazyLock::new(Default::default);
/// Whose client was told it sees with Satori.
static SIGHTED: LazyLock<Mutex<HashSet<u128>>> = LazyLock::new(Default::default);
/// This client's own.
static CLIENT_SIGHT: AtomicBool = AtomicBool::new(false);

fn callers() -> MutexGuard<'static, HashMap<u128, Caller>> {
    CALLERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn caller(player: u128) -> Caller {
    callers().get(&player).cloned().unwrap_or_default()
}

pub(crate) fn is(id: u32) -> bool {
    goals::summoned(id)
}

/// Her own tick: she is still here.
pub(crate) fn ticked(id: u32) {
    let now = NOW.load(Ordering::Relaxed);
    for c in callers().values_mut() {
        if let Some(o) = c.out.as_mut().filter(|o| o.id == id) {
            o.seen = now;
        }
    }
}

/// She fell, or is otherwise gone: the wait for the next begins.
pub(crate) fn gone(id: u32) {
    let now = NOW.load(Ordering::Relaxed);
    goals::set_summoned(id, false);
    for c in callers().values_mut() {
        if c.out.as_ref().is_some_and(|o| o.id == id) {
            c.out = None;
            c.ready_at = now + REST;
        }
    }
}

/// The effect of `doll`'s back that a phantom gives, always at level I.
pub(crate) fn effect_of(doll: &str) -> Option<&'static str> {
    match doll {
        goals::AYA => Some("minecraft:speed"),
        goals::EIRIN => Some("minecraft:regeneration"),
        _ => worn::gift(doll).map(|(effect, _)| effect),
    }
}

fn effect_name(doll: &str) -> &'static str {
    match doll {
        goals::SATORI => "Satori's sight",
        goals::AYA => "Speed I",
        goals::EIRIN => "Regeneration I",
        goals::SHANGHAI | goals::GOLIATH | goals::NETHERITE_GOLIATH => "Strength I",
        _ => "Danmaku Power I",
    }
}

/// `player` sees with a phantom Satori, as with one on their back.
pub(crate) fn sight(player: u128) -> bool {
    callers().get(&player).and_then(|c| c.out.as_ref()).is_some_and(|o| o.doll == goals::SATORI)
}

pub(crate) fn client_told(on: bool) {
    CLIENT_SIGHT.store(on, Ordering::Relaxed);
}

pub(crate) fn client_sight() -> bool {
    CLIENT_SIGHT.load(Ordering::Relaxed)
}

/// What `tags` and the book in hand make of a player's dolls' blows.
pub(crate) fn harm_of(tags: &[String], book: bool) -> f32 {
    let alice = tags.iter().any(|t| t == ALICE_TAG || t == ALL_TAG);
    if !book || !alice {
        1.0
    } else if tags.iter().any(|t| t == AWAKE_TAG) {
        AWAKE_HARM
    } else {
        BOOK_HARM
    }
}

/// The love level she comes at with `pe` in her caller's heart.
fn level_with(pe: i32) -> u32 {
    (pe / PE_A_LEVEL).clamp(0, MOST_LEVELS) as u32
}

fn pe_of(tags: &[String]) -> i32 {
    tags.iter().find_map(|t| t.strip_prefix(PE_LEVEL_TAG)?.parse().ok()).unwrap_or(0)
}

fn sound(host: &mut dyn ServerHost, p: &PlayerView, name: &str, pitch: f32) {
    if let Some(level) = host.player(p.uuid).and_then(|pl| pl.level(host)) {
        level.play_sound(host, name, p.position, mod_api::SoundSource::Players, 0.8, pitch);
    }
}

fn secs(ticks: u64) -> u64 {
    ticks.div_ceil(20)
}

fn call(host: &mut dyn ServerHost, p: &PlayerView, tags: &[String], now: u64) -> bool {
    let name = bag(p.uuid, |b| b.next(crate::new_tag));
    let Some(doll) = crate::doll_named(name) else { return false };
    let stack = DollStack::new(doll.item, 1);
    let turn = f64::from(p.yaw).to_radians();
    let spots: [[f64; 2]; 4] = [[1.2, 0.0], [-1.2, 0.0], [0.0, 1.2], [0.0, 0.0]];
    let mut came = None;
    let level = level_with(pe_of(tags));
    for [side, ahead] in spots {
        let at = [
            p.position[0] - turn.cos() * side - turn.sin() * ahead,
            p.position[1],
            p.position[2] - turn.sin() * side + turn.cos() * ahead,
        ];
        came = crate::spawn_doll(host, p.uuid, &p.dimension, at, &stack, |d| {
            d.summoned = true;
            d.mode = goals::FOLLOW;
            d.enabled = true;
            d.anchor = None;
            d.standby_at = None;
            d.chat_level = 0;
            d.favour = crate::favour_for(level);
        });
        if came.is_some() {
            break;
        }
    }
    let Some(id) = came else { return false };
    goals::set_summoned(id, true);
    bag(p.uuid, Bag::came);
    crate::debug(host, &format!("phantom {name} came as {id}"));
    let free = tags.iter().any(|t| t == NO_COST_TAG);
    let free = free || name == goals::SATORI;
    let gift = free || pe_of(tags) >= PE_COST;
    if gift && !free && let Some(pl) = host.player(p.uuid) {
        let _ = pl.entity().add_tag(host, &format!("{PE_COST_TAG}{}", PE_COST * 10));
    }
    let out = Out { id, doll: name, dimension: p.dimension.clone(), ends: now + LIFE, seen: now, gift };
    callers().insert(p.uuid, Caller { out: Some(out), ready_at: u64::MAX, asked_until: 0 });
    let with = match (gift, free) {
        (true, true) => format!(", {}", effect_name(name)),
        (true, false) => format!(", {} ({PE_COST} PE)", effect_name(name)),
        _ => String::new(),
    };
    host.action_bar(p.uuid, Text::literal(format!("Phantom {name}, level {level}, for {} s{with}", LIFE / 20)));
    sound(host, p, "minecraft:entity.illusioner.mirror_move", 1.2);
    true
}

/// She goes: at once if her level is in place, else at her own next tick (`entity_tick_post`).
fn end(host: &mut dyn ServerHost, out: &Out) {
    gone(out.id);
    if crate::remove_entity(host, &out.dimension, out.id) {
        crate::forget(out.id);
    }
}

fn can_recall(out: &Out, now: u64) -> bool {
    now + LIFE >= out.ends + RECALL_AFTER
}

fn retag(host: &mut dyn ServerHost, player: u128, tags: &[String], tag: &str, on: bool) {
    if tags.iter().any(|t| t == tag) != on
        && let Some(p) = host.player(player)
    {
        let _ = if on { p.entity().add_tag(host, tag) } else { p.entity().remove_tag(host, tag) };
    }
}

pub(crate) fn server_tick(host: &mut dyn ServerHost) {
    let now = NOW.fetch_add(1, Ordering::Relaxed) + 1;
    let players = host.server_players();
    let mut harm = HashMap::new();
    for p in &players {
        let tags = host.player(p.uuid).and_then(|pl| pl.entity().tags(host)).unwrap_or_default();
        let asked = tags.iter().any(|t| t == ASK_TAG);
        let when = tags.iter().any(|t| t == WHEN_TAG);
        retag(host, p.uuid, &tags, ASK_TAG, false);
        retag(host, p.uuid, &tags, WHEN_TAG, false);
        let mut c = caller(p.uuid);
        let rested = tags.iter().any(|t| t == NO_RECHARGE_TAG);
        if let Some(o) = c.out.clone() {
            let over = now >= o.ends || p.dimension != o.dimension || p.health <= 0.0 || p.game_mode == 3;
            if over || now > o.seen + LOST_AFTER {
                end(host, &o);
                sound(host, p, "minecraft:entity.illusioner.cast_spell", 1.4);
                host.action_bar(p.uuid, Text::literal(format!("The phantom {} is gone; the next in {} s", o.doll, REST / 20)));
                c = caller(p.uuid);
            }
        }
        let back = when && c.out.as_ref().is_some_and(|o| can_recall(o, now));
        if back && let Some(o) = c.out.clone() {
            end(host, &o);
            if let Some(c) = callers().get_mut(&p.uuid) {
                c.ready_at = now + RECALL_REST;
            }
            sound(host, p, "minecraft:entity.illusioner.cast_spell", 1.4);
            host.action_bar(p.uuid, Text::literal(format!("The phantom {} is called back; the next in {} s", o.doll, RECALL_REST / 20)));
            c = caller(p.uuid);
        }
        if asked && c.out.is_none() && (rested || now >= c.ready_at) {
            c.asked_until = now + TRY_FOR;
        }
        if c.asked_until > 0 && c.out.is_none() {
            if call(host, p, &tags, now) {
                c = caller(p.uuid);
            } else {
                if now >= c.asked_until {
                    c.asked_until = 0;
                    let name = bag(p.uuid, |b| {
                        let name = b.next(crate::new_tag);
                        b.put_off();
                        name
                    });
                    crate::debug(host, &format!("phantom {name} could not come at {:?} in {}", p.position, p.dimension));
                    host.action_bar(p.uuid, Text::literal(format!("The phantom {name} could not come here")));
                }
                callers().insert(p.uuid, c.clone());
            }
        }
        if when && !back {
            let text = match &c.out {
                Some(o) => format!("The phantom {} is out for {} s more", o.doll, secs(o.ends.saturating_sub(now))),
                None => format!("The next phantom doll in {} s", secs(c.ready_at.saturating_sub(now))),
            };
            host.action_bar(p.uuid, Text::literal(text));
        }
        let ready = c.out.is_none() && c.asked_until == 0 && (rested || now >= c.ready_at);
        retag(host, p.uuid, &tags, READY_TAG, ready);
        if now % 20 == 0
            && let Some(o) = c.out.as_ref().filter(|o| o.gift)
            && let Some(effect) = effect_of(o.doll)
        {
            crate::add_riding_effect(host, p.uuid, effect, 0);
        }
        if now % 10 == 0 {
            let book = [Hand::Main, Hand::Off].into_iter().any(|hand| {
                (ItemPlace::PlayerHand { player: p.uuid, hand }).stack(host).is_some_and(|s| s.item().id(host) == BOOK)
            });
            let by = harm_of(&tags, book);
            if by > 1.0 {
                harm.insert(p.uuid, by);
            }
        }
        let sees = sight(p.uuid);
        let told = SIGHTED.lock().is_ok_and(|s| s.contains(&p.uuid));
        if sees != told {
            crate::send_doll_packet(host, p.uuid, crate::net::SIGHT, &[u8::from(sees)]);
            SIGHTED.lock().ok().map(|mut s| if sees { s.insert(p.uuid) } else { s.remove(&p.uuid) });
        }
    }
    if now % 10 == 0 {
        goals::set_owner_harm(harm);
    }
}

pub(crate) fn left(host: &mut dyn ServerHost, player: u128) {
    if let Some(o) = caller(player).out {
        end(host, &o);
    }
    SIGHTED.lock().ok().map(|mut s| s.remove(&player));
}

pub(crate) fn stopping(host: &mut dyn ServerHost) {
    let all: Vec<Out> = callers().values().filter_map(|c| c.out.clone()).collect();
    for o in all {
        end(host, &o);
    }
    callers().clear();
    SIGHTED.lock().ok().map(|mut s| s.clear());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_of_the_pool_come_before_any_comes_again() {
        assert!(POOL.iter().all(|n| crate::doll_named(n).is_some()));
        let mut first = HashMap::new();
        for _ in 0..9_000 {
            let mut b = Bag::default();
            let mut last = None;
            for _ in 0..2 {
                let mut round = HashSet::new();
                for _ in 0..POOL.len() {
                    let name = b.next(crate::new_tag);
                    assert_eq!(b.next(crate::new_tag), name);
                    b.came();
                    assert!(round.insert(name) && last != Some(name));
                    if last.is_none() {
                        *first.entry(name).or_insert(0u32) += 1;
                    }
                    last = Some(name);
                }
            }
        }
        assert!(first.len() == POOL.len() && first.values().all(|n| (800..=1_200).contains(n)), "{first:?}");
    }

    #[test]
    fn one_who_could_not_come_is_not_lost() {
        let mut b = Bag::default();
        let late = b.next(crate::new_tag);
        b.put_off();
        for i in 1..=POOL.len() {
            assert_eq!(b.next(crate::new_tag) == late, i == POOL.len());
            b.came();
        }
    }

    #[test]
    fn six_pe_make_a_level() {
        assert_eq!([0, 5, 6, 11, 12, 24, 48, 999].map(level_with), [0, 0, 1, 1, 2, 4, 8, 8]);
        for level in 0..=8 {
            assert_eq!(crate::favour_level(crate::favour_for(level)), (level, 0, crate::favour_step(level)));
        }
    }

    #[test]
    fn a_phantom_gives_only_her_first_effect_at_level_one() {
        assert_eq!(effect_of(goals::AYA), Some("minecraft:speed"));
        assert_eq!(effect_of(goals::GOLIATH), Some("minecraft:strength"));
        assert_eq!(effect_of(goals::PATCHOULI), Some(worn::DANMAKU_POWER));
        assert_eq!(effect_of(goals::SATORI), None);
        for doll in POOL {
            assert!(crate::doll_named(doll).is_some(), "{doll}");
            assert!(doll == goals::SATORI || effect_of(doll).is_some(), "{doll}");
        }
    }

    #[test]
    fn the_wait_starts_when_she_is_gone() {
        let (id, player) = (0xFFFF_0001, 0xA11CE);
        let now = NOW.load(Ordering::Relaxed);
        goals::set_summoned(id, true);
        let out = Out { id, doll: goals::SATORI, dimension: String::new(), ends: now + LIFE, seen: now, gift: true };
        callers().insert(player, Caller { out: Some(out), ready_at: u64::MAX, asked_until: 0 });
        assert!(is(id) && sight(player) && crate::tend::is_clone(id));
        gone(id);
        assert!(!is(id) && !sight(player));
        let c = caller(player);
        assert!(c.out.is_none() && c.ready_at >= now + REST);
        callers().remove(&player);
    }

    #[test]
    fn she_is_not_sent_back_by_the_use_that_called_her() {
        let out = Out { id: 1, doll: goals::AYA, dimension: String::new(), ends: 5000 + LIFE, seen: 5000, gift: false };
        assert!(!can_recall(&out, 5000) && !can_recall(&out, 5000 + RECALL_AFTER - 1));
        assert!(can_recall(&out, 5000 + RECALL_AFTER));
        assert!(RECALL_REST > REST);
    }

    #[test]
    fn only_alices_book_strengthens_her_dolls() {
        let tags = |t: &[&str]| t.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(harm_of(&tags(&[ALICE_TAG]), true), BOOK_HARM);
        assert_eq!(harm_of(&tags(&[ALICE_TAG, AWAKE_TAG]), true), AWAKE_HARM);
        assert_eq!(harm_of(&tags(&[ALICE_TAG, AWAKE_TAG]), false), 1.0);
        assert_eq!(harm_of(&tags(&[AWAKE_TAG]), true), 1.0);
        assert_eq!(pe_of(&tags(&["gensokyo_flight.pe_level.12"])), 12);
    }

    #[test]
    fn a_gust_reaches_only_what_is_in_front() {
        let me = [0.0, 64.0, 0.0];
        assert!(goals::gust_catches(me, [0.0, 1.0], [1.0, 64.0, 4.0]));
        assert!(!goals::gust_catches(me, [0.0, 1.0], [0.0, 64.0, -3.0]));
        assert!(!goals::gust_catches(me, [0.0, 1.0], [0.0, 64.0, 9.0]));
    }
}
