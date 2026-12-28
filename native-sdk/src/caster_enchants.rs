//! Danmaku enchantments: Touhou Little Maid's three gohei ones (`InitEnchantments`) and this mod's
//! Powerful Danmaku. The enchantments are data (`data/alice_dolls_native/enchantment`); this is
//! what they do.
//!
//! The goheis (`tags/item/enchantable/gohei.json`: Touhou Items' two, its copy of Little Maid's,
//! and Lunatic's Miko Stick) take all four. The other danmaku casters
//! (`tags/item/enchantable/danmaku_caster.json`: Touhou Items' shooting items, Arcadian Dream's
//! shots, Lunatic's rod, fan and torch) take Powerful Danmaku, Ender's Ender and Speedy, which
//! works on them only at I.
//!
//! - Speedy Danmaku (I-II): what the caster fires flies twice as fast at I, three times at II
//!   (`TaskDanmakuAttack`: the velocity times the level plus one).
//! - Impeding Danmaku (I-IV, goheis): a hit slows what it hits, Slowness one above the level, for
//!   20 and 10 a level seconds (`EntityDanmaku.onHitEntity`).
//! - Ender's Ender: danmaku hurts endermen, which otherwise teleport away from it.
//! - Powerful Danmaku (I-V): danmaku hits a quarter harder, and a quarter more a level, as Power
//!   does an arrow.
//!
//! Touhou Items' shots are its own, not the game's projectiles, so it reads Speedy and Ender's
//! Ender itself when it fires. Impeding and Powerful Danmaku are done here for every caster's hits.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use mod_api::{
    Flow, Hand, ItemPlace, LivingIncomingDamageEvent, ProjectileImpactEvent, ProjectileLaunchEvent,
    ServerHost,
};

use crate::players::PlayerView;
use crate::stacks::DollStack;

pub(crate) const SPEEDY: &str = "alice_dolls_native:speedy";
pub(crate) const IMPEDING: &str = "alice_dolls_native:impeding";
pub(crate) const ENDERS_ENDER: &str = "alice_dolls_native:enders_ender";
pub(crate) const POWERFUL: &str = "alice_dolls_native:powerful";

/// The goheis: as the gohei tag lists them.
pub(crate) const GOHEIS: [&str; 4] = [
    "thkaguyamod:hakurei_gohei",
    "thkaguyamod:miko_stick",
    "thkaguyamod:maid_gohei",
    "lunatic:miko_stick",
];

/// Every caster, the goheis first: as the caster tag lists them.
pub(crate) const CASTERS: [&str; 22] = [
    "thkaguyamod:hakurei_gohei",
    "thkaguyamod:miko_stick",
    "thkaguyamod:maid_gohei",
    "lunatic:miko_stick",
    "thkaguyamod:mini_hakkero",
    "thkaguyamod:laevateinn",
    "thkaguyamod:spear_the_gungnir",
    "thkaguyamod:homing_amulet",
    "thkaguyamod:diffusion_amulet",
    "thkaguyamod:spiritual_strike_talisman",
    "thkaguyamod:yuyuko_fan",
    "thkaguyamod:kappa_water_pistol",
    "arcadiandream:circle_shot",
    "arcadiandream:bubble_shot",
    "arcadiandream:amulet_shot",
    "arcadiandream:star_shot",
    "arcadiandream:kunai_shot",
    "arcadiandream:pellet_shot",
    "lunatic:purification_rod",
    "lunatic:hauchiwa_fan",
    "lunatic:lampad_torch",
    "lunatic:patchouli_grimoire",
];

/// The levels that work, capped as the enchantments are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Levels {
    pub speedy: u32,
    pub impeding: u32,
    pub ender: bool,
    pub power: u32,
}

impl Levels {
    /// The levels on a gohei (`gohei`) or another caster: Speedy works on the others only at I,
    /// and Impeding not at all.
    pub(crate) fn new(gohei: bool, speedy: u32, impeding: u32, ender: u32, power: u32) -> Levels {
        Levels {
            speedy: speedy.min(if gohei { 2 } else { 1 }),
            impeding: if gohei { impeding.min(4) } else { 0 },
            ender: ender > 0,
            power: power.min(5),
        }
    }

    pub(crate) fn any(self) -> bool {
        self != Levels::default()
    }

    /// How many times faster its danmaku flies.
    pub(crate) fn speed(self) -> f64 {
        f64::from(self.speedy + 1)
    }

    /// Impeding's Slowness: its amplifier, and how long, in ticks.
    pub(crate) fn slowness(self) -> Option<(i32, i32)> {
        (self.impeding > 0).then(|| (self.impeding as i32, (20 + 10 * self.impeding as i32) * 20))
    }

    /// What its danmaku's harm is multiplied by.
    pub(crate) fn harm(self) -> f32 {
        if self.power == 0 { 1.0 } else { 1.0 + 0.25 * (self.power + 1) as f32 }
    }
}

/// What a player holds in their main hand, as of the last server tick: Impeding and Powerful
/// Danmaku are read from it when a hit lands, where no host is to hand.
static HELD: LazyLock<Mutex<HashMap<u128, Levels>>> = LazyLock::new(Default::default);
/// The game's projectiles fired from an enchanted caster, and the tick they were fired on.
static SHOTS: LazyLock<Mutex<HashMap<u32, (Levels, u32)>>> = LazyLock::new(Default::default);
/// Slowness to give, next tick: what was hit, the amplifier, the ticks.
static SLOW: LazyLock<Mutex<Vec<(u32, i32, i32)>>> = LazyLock::new(Default::default);
static NOW: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// A projectile's levels are forgotten this long after it was fired.
const SHOT_TICKS: u32 = 400;

/// The enchantments on `player`'s main hand, if it holds a caster.
fn held(host: &mut dyn ServerHost, player: u128) -> Levels {
    let Some(stack) = (ItemPlace::PlayerHand { player, hand: Hand::Main }).stack(host) else {
        return Levels::default();
    };
    let id = stack.item().id(host);
    if !CASTERS.contains(&id.as_str()) {
        return Levels::default();
    }
    let Some(stack) = DollStack::from_game(host, &stack) else {
        return Levels::default();
    };
    Levels::new(
        GOHEIS.contains(&id.as_str()),
        stack.enchantment_level(SPEEDY),
        stack.enchantment_level(IMPEDING),
        stack.enchantment_level(ENDERS_ENDER),
        stack.enchantment_level(POWERFUL),
    )
}

/// Each server tick: what each player holds, and the Slowness the hits since gave.
pub(crate) fn server_tick(host: &mut dyn ServerHost, players: &[PlayerView]) {
    let now = NOW.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut holding = HashMap::new();
    for p in players {
        let levels = held(host, p.uuid);
        if levels.any() {
            holding.insert(p.uuid, levels);
        }
    }
    if let Ok(mut h) = HELD.lock() {
        *h = holding;
    }
    if let Ok(mut shots) = SHOTS.lock() {
        shots.retain(|_, (_, at)| now.wrapping_sub(*at) < SHOT_TICKS);
    }
    let slow = SLOW.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default();
    if slow.is_empty() {
        return;
    }
    let Some(key) = host.effect_key("minecraft:slowness") else { return };
    for (victim, amplifier, ticks) in slow {
        if let Some(entity) = host.entity(victim)
            && let Some(living) = host.living(entity)
        {
            living.add_effect(host, &mod_api::ActiveEffect::new(key, ticks, amplifier, false, true, true));
        }
    }
}

/// A player's danmaku hit something: Powerful Danmaku makes it hit harder, and Impeding slows
/// what it hit. The levels are those of the caster the shot came from when it was one of the
/// game's projectiles, else those in the player's hand.
pub(crate) fn on_hurt(event: &mut LivingIncomingDamageEvent<'_>) {
    if event.entity == event.source.causing || event.container.new_damage() <= 0.0 {
        return;
    }
    if !crate::worn::is_danmaku(event.source.damage_type) {
        return;
    }
    let (Ok(victim), Ok(striker)) = (u32::try_from(event.entity), u32::try_from(event.source.causing)) else {
        return;
    };
    let Some(player) = crate::PLAYER_IDS.lock().ok().and_then(|ids| ids.get(&striker).copied()) else {
        return;
    };
    let shot = u32::try_from(event.source.direct)
        .ok()
        .and_then(|id| SHOTS.lock().ok().and_then(|s| s.get(&id).map(|(l, _)| *l)));
    let levels = shot.or_else(|| HELD.lock().ok().and_then(|h| h.get(&player).copied())).unwrap_or_default();
    let harm = levels.harm();
    if harm > 1.0 {
        let damage = event.container.new_damage();
        event.container.set_new_damage(damage * harm);
    }
    if let Some((amplifier, ticks)) = levels.slowness()
        && let Ok(mut slow) = SLOW.lock()
    {
        slow.push((victim, amplifier, ticks));
    }
}

/// One of the game's projectiles was fired by a player: Speedy sends it faster, and its levels
/// are kept for its hit.
pub(crate) fn launched(host: &mut dyn ServerHost, event: &ProjectileLaunchEvent<'_>) {
    let Some(player) = event.player else { return };
    let levels = held(host, player);
    if !levels.any() {
        return;
    }
    if levels.speedy > 0
        && let Some(entity) = host.entity(event.entity)
        && let Some(v) = entity.velocity(host)
    {
        let k = levels.speed();
        entity.set_velocity(host, v.map(|c| c * k));
    }
    let now = NOW.load(std::sync::atomic::Ordering::Relaxed);
    if let Ok(mut shots) = SHOTS.lock() {
        shots.insert(event.entity, (levels, now));
    }
}

/// Whether a shot of `kind` with these levels, hitting an `entity_kind`, is turned into a hurt the
/// enderman takes: Arcadian Dream's danmaku already hurts endermen.
pub(crate) fn hurts_enderman(levels: Levels, kind: &str, entity_kind: &str) -> bool {
    levels.ender && entity_kind == "minecraft:enderman" && !kind.starts_with("arcadiandream:")
}

/// A projectile from a caster with Ender's Ender meets an enderman: in place of the hit it would
/// teleport away from, it takes the shot's harm as magic, from the shooter, and the shot is spent.
pub(crate) fn impact(host: &mut dyn ServerHost, event: &mut ProjectileImpactEvent<'_>) -> Flow {
    let Some(victim) = event.entity else { return Flow::Continue };
    let Some(levels) = SHOTS.lock().ok().and_then(|s| s.get(&event.projectile).map(|(l, _)| *l)) else {
        return Flow::Continue;
    };
    if !hurts_enderman(levels, event.kind, event.entity_kind) {
        return Flow::Continue;
    }
    let Some(target) = host.entity(victim) else { return Flow::Continue };
    let shot = host.entity(event.projectile);
    let damage = shot
        .and_then(|s| host.projectile(s))
        .and_then(|p| p.base_damage(host))
        .map_or(DANMAKU_DAMAGE, |d| d as f32);
    let owner = host.entity(event.owner);
    target.hurt(host, "minecraft:indirect_magic", damage, None, owner);
    if let Some(shot) = shot {
        shot.discard(host);
    }
    Flow::Cancel
}

/// What a shot that names no harm of its own does to an enderman: a Touhou Little Maid danmaku's.
const DANMAKU_DAMAGE: f32 = 4.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_capped_as_the_enchantments_are() {
        assert_eq!(Levels::new(true, 5, 9, 3, 8), Levels { speedy: 2, impeding: 4, ender: true, power: 5 });
        assert!(!Levels::new(true, 0, 0, 0, 0).any());
        assert!(Levels::new(true, 0, 0, 1, 0).any());
    }

    #[test]
    fn other_casters_get_speedy_one_and_no_impeding() {
        assert_eq!(Levels::new(false, 2, 4, 1, 5), Levels { speedy: 1, impeding: 0, ender: true, power: 5 });
    }

    #[test]
    fn speedy_doubles_then_triples() {
        assert_eq!([0, 1, 2].map(|l| Levels::new(true, l, 0, 0, 0).speed()), [1.0, 2.0, 3.0]);
    }

    #[test]
    fn impeding_slows_as_little_maid_does() {
        assert_eq!(Levels::new(true, 0, 0, 0, 0).slowness(), None);
        assert_eq!(Levels::new(true, 0, 1, 0, 0).slowness(), Some((1, 600)));
        assert_eq!(Levels::new(true, 0, 4, 0, 0).slowness(), Some((4, 1200)));
    }

    #[test]
    fn powerful_danmaku_is_power_for_danmaku() {
        assert_eq!([0, 1, 5].map(|l| Levels::new(false, 0, 0, 0, l).harm()), [1.0, 1.5, 2.5]);
    }

    #[test]
    fn enders_ender_only_for_endermen_and_not_arcadian_danmaku() {
        let ender = Levels::new(false, 0, 0, 1, 0);
        assert!(hurts_enderman(ender, "lunatic:yin_yang_orb_homing", "minecraft:enderman"));
        assert!(!hurts_enderman(ender, "arcadiandream:star_bullet", "minecraft:enderman"));
        assert!(!hurts_enderman(ender, "lunatic:yin_yang_orb_homing", "minecraft:zombie"));
        assert!(!hurts_enderman(Levels::default(), "lunatic:yin_yang_orb_homing", "minecraft:enderman"));
    }

    fn ids(json: &str) -> Vec<String> {
        json.split("\"id\"").skip(1).filter_map(|rest| rest.split('"').nth(1).map(str::to_owned)).collect()
    }

    #[test]
    fn the_lists_are_the_tags_and_each_enchantment_names_its_tag() {
        let casters = include_str!("../data/alice_dolls_native/tags/item/enchantable/danmaku_caster.json");
        let goheis = include_str!("../data/alice_dolls_native/tags/item/enchantable/gohei.json");
        assert_eq!(ids(casters), CASTERS.map(str::to_owned).to_vec());
        assert_eq!(ids(goheis), GOHEIS.map(str::to_owned).to_vec());
        assert_eq!(CASTERS[..GOHEIS.len()], GOHEIS);
        let caster_tag = "\"#alice_dolls_native:enchantable/danmaku_caster\"";
        let gohei_tag = "\"#alice_dolls_native:enchantable/gohei\"";
        for json in [
            include_str!("../data/alice_dolls_native/enchantment/speedy.json"),
            include_str!("../data/alice_dolls_native/enchantment/enders_ender.json"),
            include_str!("../data/alice_dolls_native/enchantment/powerful.json"),
        ] {
            assert!(json.contains(caster_tag));
        }
        assert!(include_str!("../data/alice_dolls_native/enchantment/impeding.json").contains(gohei_tag));
        let lang = include_str!("../assets/alice_dolls_native/lang/en_us.json");
        for id in [SPEEDY, IMPEDING, ENDERS_ENDER, POWERFUL] {
            let key = format!("\"enchantment.{}\"", id.replace(':', "."));
            assert!(lang.contains(&key), "{key}");
        }
    }
}
