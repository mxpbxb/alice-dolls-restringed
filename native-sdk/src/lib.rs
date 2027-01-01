//! Alice's Dolls for the eltanschauung/horizon fork: a port of the 1.7.10 mod by iwa_yukinoshita.
//!
//! Alice's dolls: Shanghai fights and steals, Horai finds and mines ore, Ooedo blows itself up
//! next to monsters, Germany chops trees, London finds spawners, Russia gathers what is dropped and
//! lights the dark with torches. The extras: Marisa and Reimu shoot danmaku, Aya takes photos,
//! Goliath fights, Yuuka farms; Wakasagi keeps you company. Right-click one for its menu (its mode
//! button goes Standby, Patrol, Follow, Rideon and back to Standby); with a Doll Core to switch its AI on and
//! off (a doll obeys only the player who placed it); with a book to change how much it says; with a chest
//! to open its inventory. Sneak and right-click it empty-handed, hit it with a Doll Core, or kill it,
//! to get the item back.
//!
//! A doll is its own mob, `alice_dolls:doll` (declared in the assets mod), named for which doll it
//! is: this mod draws it, and `goals.rs` drives it, slow fall and all. This crate saves each doll's
//! state and hands it to the goals each tick. Dolls from before 0.43, which were chickens, become
//! dolls the first time they tick.

mod stacking;
mod model;
mod doll_menu;
pub use doll_menu::inventory_screen;
mod net;
mod joon;
mod joon_play;
mod joon_ui;
#[allow(dead_code)]
mod value;
mod throw;
mod satori;
mod satori_ui;
mod horizonmatica;
mod nitori;
mod remote;
mod possess;
mod walk;
mod worn;
mod backs;
mod pe;
mod naming;
mod pacifier_model;
mod panel;
mod posts;
mod gui_kit;
mod filter;
mod players;
mod memory;
mod tend;
mod tend_lance;
mod tend_flight;
mod tend_keep;
mod tend_ui;
mod tlm_shanghai;
mod tlm_goliath;
mod caster_enchants;
mod summons;
pub mod stacks;
pub mod goals;

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use mod_api::{
    CameraPoseEvent, ClientHost, HudMode, RenderLivingPreEvent, RenderNameTagEvent,
    AttachmentCodec, AttachmentError, AttachmentType, AttackEntityEvent, Compound,
    EntityTickListenedEvent, EntityTickPostEvent, Flow, Holder, Hooks, Host, EntityInteractEvent,
    LivingIncomingDamageEvent, LootDropsEvent, PlayerRespawnedEvent, MenuClickedEvent, MenuClosedEvent,
    ScreenRenderPostEvent, ScreenMouseScrolledPreEvent, RightClickBlockEvent,
    EntityPlaceEvent, ServerHost, Tag, Text, TooltipEvent,
    UseItemEvent, UseOnEvent, SubmitCustomGeometryEvent, Direction, LivingDeathEvent, ClientTickPostEvent,
    HostSide, InteractionResult, LevelRandomHost, ServerTickEvent, ServerTickPhase, FarmlandTrampleEvent,
};

use players::{DollPlayerAccess, PlayerView, max_stack_size};
use stacks::{DollStack as ItemStack, StackData};

// The kind every doll is underneath.
const KIND: &str = goals::DOLL_TYPE;
/// What a doll was before 0.43.
const LEGACY_KIND: &str = "minecraft:chicken";
const DOLL_CORE: &str = "alice_dolls:doll_core";
/// Rung, it brings every one of its owner's dolls to them, on standby.
const DOLL_BELL: &str = "alice_dolls:doll_bell";
/// What a Moscow doll stacks everything to when she becomes one: two more for each level after.
const MOSCOW_STACK: u32 = 128;
/// A Moscow doll's slots go up one a level, to this: a doll item keeps stacks over 99 in its
/// container from `EXTRA_SLOT` on, so no doll has more slots than that.
const MOSCOW_MAX_SLOTS: usize = EXTRA_SLOT;
/// The most a Moscow doll stacks to, whatever her level: three 99s, all a doll item's container has
/// room for past her slots.
const MOSCOW_MAX_STACK: u32 = 297;

/// The levels a doll has gained in her present form.
fn levels_in_form(favour: u32, form_level: u32) -> u32 {
    favour_level(favour).0.saturating_sub(form_level)
}

/// How many of anything a slot of a Moscow doll at this favour holds.
fn moscow_stack(data: &DollData) -> u32 {
    (MOSCOW_STACK + 2 * levels_in_form(data.favour, data.form_level)).min(MOSCOW_MAX_STACK) + chip_stack(data)
}

/// The Storage Chip: 32 more to a stack for the dolls that keep things, two to a doll.
pub(crate) const STACK_CHIP: &str = "alice_dolls:storage_chip";
const CHIP_STACK: u32 = 32;
pub(crate) const STACK_CHIPS: usize = 2;
/// The Fire Chip: the Fire Protect Bauble's guard, and every third blow of hers burns.
pub(crate) const FIRE_CHIP: &str = "alice_dolls:fire_chip";
/// The Shulk Chip, for any doll: her menu opens from her item, in any slot.
pub(crate) const SHULK_CHIP: &str = "alice_dolls:shulk_chip";
/// The Anchor Chip, for Nitori: wherever she is put on patrol is her anchor, with no anchor block.
pub(crate) const ANCHOR_CHIP: &str = "alice_dolls:anchor_chip";

fn has_anchor_chip(data: &DollData) -> bool {
    data.extensions.iter().flatten().any(|s| s.item == ANCHOR_CHIP)
}

/// The spot an Anchor Chip keeps a doll to, now that she is at `at` in `dimension`: where she went
/// on patrol, for as long as she is; a new one in another dimension, or too far off to walk back.
fn chip_spot(data: &DollData, dimension: &str, at: [f64; 3]) -> Option<([i32; 3], String)> {
    if !has_anchor_chip(data) || goals::base_mode(data.mode) != goals::PATROL {
        return None;
    }
    let near = |p: &[i32; 3]| (0..3).map(|i| (f64::from(p[i]) - at[i]).powi(2)).sum::<f64>() <= ANCHOR_RANGE * ANCHOR_RANGE;
    match &data.chip_at {
        Some((p, d)) if d == dimension && near(p) => data.chip_at.clone(),
        _ => Some((at.map(|v| v.floor() as i32), dimension.to_owned())),
    }
}
const FIRE_BAUBLE: &str = "alice_dolls:fire_protect_bauble";

fn chip_stack(data: &DollData) -> u32 {
    data.extensions.iter().flatten().filter(|s| s.item == STACK_CHIP).count() as u32 * CHIP_STACK
}

/// How many of `item` one slot of `name`'s holds: her own limit, the item's when she has none, and
/// never two of what doesn't stack (Moscow's take those as they always have).
fn slot_max(host: &dyn Host, name: &str, data: &DollData, item: &str) -> u32 {
    let own = max_stack_size(host, item).unwrap_or(64);
    match stack_limit(name, data) {
        Some(limit) if own > 1 || name == goals::MOSCOW || data.phantom => limit,
        _ => own,
    }
}

/// What a slot of `name` holds of anything, when the doll sets it: Moscow does, and Storage Chips.
fn stack_limit(name: &str, data: &DollData) -> Option<u32> {
    if data.phantom {
        return Some(tend::PACK_STACK + chip_stack(data));
    }
    if name == goals::MOSCOW {
        return Some(moscow_stack(data));
    }
    let more = chip_stack(data);
    (more > 0).then_some(64 + more)
}

/// How many slots `doll` has at this favour: a Moscow doll one more for each level in her form.
fn slots_at(doll: &Doll, favour: u32, form_level: u32) -> usize {
    if doll.name != goals::MOSCOW {
        return doll.slots;
    }
    (doll.slots + levels_in_form(favour, form_level) as usize).min(MOSCOW_MAX_SLOTS)
}

fn slots_for(doll: &Doll, data: &DollData) -> usize {
    if data.phantom {
        return tend::PACK_SLOTS;
    }
    slots_at(doll, data.favour, data.form_level)
}

/// `items` grown to `to` slots, what it wears (its last four, and the shield before them) moved to
/// its new last ones. Whether it grew.
fn grow_items(items: &mut Vec<Option<ItemStack>>, to: usize) -> bool {
    let old = items.len();
    if old >= to {
        return false;
    }
    items.resize(to, None);
    if old > goals::ARMOUR_SLOTS + 1 {
        for k in 0..=goals::ARMOUR_SLOTS {
            items.swap(old - 1 - k, to - 1 - k);
        }
    }
    true
}
/// `DollBase.getSizeInventory`: one row.
const INVENTORY: usize = 9;
/// Grand Guignol's slots, and those of them (the second row) that only take what she has smelted.
const GUIGNOL_SLOTS: usize = 27;
const GUIGNOL_OUT: std::ops::Range<usize> = 9..18;

/// Whether slot `i` of `n` of `name`'s is one nothing can be put in: Grand Guignol's output row.
fn output_slot(name: &str, n: usize, i: usize) -> bool {
    name == goals::GRAND_GUIGNOL && n >= GUIGNOL_SLOTS && GUIGNOL_OUT.contains(&i)
}

/// Puts what fits of `stack` in the slots of `name`'s that things may be put in: how many are left.
fn store_picked(name: &str, items: &mut [Option<ItemStack>], stack: &ItemStack, max: u32) -> u32 {
    let n = items.len();
    if !output_slot(name, n, GUIGNOL_OUT.start) {
        return store_some(items, stack, max);
    }
    let left = store_some(&mut items[..GUIGNOL_OUT.start], stack, max);
    if left == 0 {
        return 0;
    }
    store_some(&mut items[GUIGNOL_OUT.end..goals::shield_slot(n)], &ItemStack { count: left, ..stack.clone() }, max)
}

fn picked_room(name: &str, items: &[Option<ItemStack>], stack: &ItemStack, max: u32) -> u32 {
    let n = items.len();
    if !output_slot(name, n, GUIGNOL_OUT.start) {
        return room_for(items, stack, max);
    }
    room_for(&items[..GUIGNOL_OUT.start], stack, max) + room_for(&items[GUIGNOL_OUT.end..goals::shield_slot(n)], stack, max)
}

/// Whether `item` grows into a tree: Germany keeps a stack's worth of each to plant.
fn is_sapling(item: &str) -> bool {
    item.ends_with("_sapling") || item.ends_with("_propagule") || matches!(item, "minecraft:crimson_fungus" | "minecraft:warped_fungus")
}
const SAPLINGS_KEPT: u32 = 64;

/// How many of slot `i`'s `stack` the doll `name` holds on to when it empties itself: Germany the
/// first 64 of each sapling (`kept` counts them), Grand Guignol what is still to be smelted.
fn holds_back(host: &mut dyn ServerHost, id: u32, name: &str, n: usize, i: usize, stack: &ItemStack, kept: &mut HashMap<String, u32>) -> u32 {
    if name == goals::GERMANY && is_sapling(&stack.item) {
        let had = kept.entry(stack.item.to_string()).or_default();
        let more = stack.count.min(SAPLINGS_KEPT.saturating_sub(*had));
        *had += more;
        return more;
    }
    if name == goals::GRAND_GUIGNOL && !output_slot(name, n, i) && smelted(host, id, stack).is_some() {
        return stack.count;
    }
    0
}

/// One of the dolls: the name that makes a doll mob this doll, its item, its texture, what it holds
/// (`getHeldItem`, empty for nothing), how many slots its inventory has (`getSizeInventory`), and
/// how it is drawn.
#[derive(Debug)]
pub struct Doll {
    name: &'static str,
    item: &'static str,
    sprite: &'static str,
    held: &'static str,
    slots: usize,
    look: model::Look,
}

impl PartialEq for Doll {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

/// Each doll's slots: one row more than the original's (Russia and Moscow, with their own, aside).
const DOLL_SLOTS: usize = INVENTORY + 9;
const EXTRA_SLOTS: usize = 27;

const fn base(name: &'static str, item: &'static str, sprite: &'static str, held: &'static str) -> Doll {
    Doll { name, item, sprite, held, slots: DOLL_SLOTS, look: model::Look::Base }
}

static DOLLS: [Doll; 24] = [
    base(goals::SHANGHAI, "alice_dolls:shanghai_doll", "alice_dolls:entity/shanghai", "minecraft:golden_sword"),
    base(goals::HORAI, "alice_dolls:horai_doll", "alice_dolls:entity/horai", "minecraft:golden_pickaxe"),
    base(goals::DIAMOND_HORAI, "alice_dolls:diamond_horai_doll", "alice_dolls:entity/horai", "minecraft:diamond_pickaxe"),
    base(goals::NETHERITE_HORAI, "alice_dolls:netherite_horai_doll", "alice_dolls:entity/horai", "minecraft:netherite_pickaxe"),
    base(goals::OOEDO, "alice_dolls:ooedo_doll", "alice_dolls:entity/ooedo", "minecraft:tnt"),
    base(goals::GERMANY, "alice_dolls:germany_doll", "alice_dolls:entity/germany", "minecraft:golden_axe"),
    base(goals::LONDON, "alice_dolls:london_doll", "alice_dolls:entity/london", "minecraft:ender_eye"),
    // Russia carries four rows.
    Doll { slots: 36, ..base(goals::RUSSIA, "alice_dolls:russia_doll", "alice_dolls:entity/russia", "minecraft:chest") },
    // Moscow: Russia set in diamonds, with two rows more, stacks of 128, and a doll to look after.
    Doll { slots: 54, ..base(goals::MOSCOW, "alice_dolls:moscow_doll", "alice_dolls:entity/russia", "minecraft:ender_chest") },
    // Grand Guignol: a row to smelt from, a row for what comes of it, and four more to smelt.
    Doll { slots: GUIGNOL_SLOTS, ..base(goals::GRAND_GUIGNOL, "alice_dolls:grand_guignol_doll", "alice_dolls:entity/grandguignol", "") },
    // The extras carry two rows. Their items were thKaguya's: Lunatic has Aya's fan, Yuuka's
    // parasol and a gohei (its Miko Stick); Marisa's Mini-Hakkero is this mod's own.
    Doll {
        name: goals::MARISA,
        item: "alice_dolls:marisa_doll",
        sprite: "alice_dolls:entity/marisa",
        held: "thkaguyamod:mini_hakkero",
        slots: EXTRA_SLOTS,
        look: model::Look::Boxes(&model::MARISA),
    },
    Doll {
        name: goals::REIMU,
        item: "alice_dolls:reimu_doll",
        sprite: "alice_dolls:entity/reimu",
        held: "lunatic:miko_stick",
        slots: EXTRA_SLOTS,
        look: model::Look::Boxes(&model::REIMU),
    },
    Doll {
        name: goals::AYA,
        item: "alice_dolls:aya_doll",
        sprite: "alice_dolls:entity/aya",
        held: "lunatic:hauchiwa_fan",
        slots: EXTRA_SLOTS,
        look: model::Look::Boxes(&model::AYA),
    },
    Doll {
        name: goals::WAKASAGI,
        item: "alice_dolls:wakasagi_doll",
        sprite: "alice_dolls:entity/wakasagi",
        held: "minecraft:fishing_rod",
        // Twice the others': a fisher's catch fills a row fast.
        slots: 2 * EXTRA_SLOTS,
        look: model::Look::Boxes(&model::WAKASAGI),
    },
    Doll {
        name: goals::GOLIATH,
        item: "alice_dolls:goliath_doll",
        sprite: "alice_dolls:entity/goliath",
        held: "minecraft:diamond_sword",
        // The first four are what it wears (`goals::wear_armour`), the rest a row and a half.
        slots: EXTRA_SLOTS,
        look: model::Look::Boxes(&model::GOLIATH),
    },
    // Goliath with a netherite sword: two harder, quicker, and 5% more health.
    Doll {
        name: goals::NETHERITE_GOLIATH,
        item: "alice_dolls:netherite_goliath_doll",
        sprite: "alice_dolls:entity/goliath",
        held: "minecraft:netherite_sword",
        slots: EXTRA_SLOTS,
        look: model::Look::Boxes(&model::GOLIATH),
    },
    Doll {
        name: goals::YUUKA,
        item: "alice_dolls:yuuka_doll",
        sprite: "alice_dolls:entity/yuuka",
        held: "lunatic:yuuka_parasol",
        slots: EXTRA_SLOTS,
        look: model::Look::Boxes(&model::YUUKA),
    },
    // Yukari, Patchouli and Alice: their own models (mxpbxb's), two rows each.
    Doll {
        name: goals::YUKARI,
        item: "alice_dolls:yukari_doll",
        sprite: "alice_dolls:entity/yukari",
        held: "",
        slots: EXTRA_SLOTS,
        look: model::Look::Boxes(&model::YUKARI),
    },
    Doll {
        name: goals::PATCHOULI,
        item: "alice_dolls:patchouli_doll",
        sprite: "alice_dolls:entity/patchouli",
        held: "lunatic:patchouli_grimoire",
        slots: EXTRA_SLOTS,
        look: model::Look::Boxes(&model::PATCHOULI),
    },
    Doll {
        name: goals::ALICE,
        item: "alice_dolls:alice_doll",
        sprite: "alice_dolls:entity/alice",
        held: "lunatic:alice_grimoire",
        slots: EXTRA_SLOTS,
        look: model::Look::Boxes(&model::ALICE),
    },
    // Joon trades: a large chest of stock, and nothing to wear.
    Doll {
        name: goals::JOON,
        item: "alice_dolls:joon_doll",
        sprite: "alice_dolls:entity/joon",
        held: "",
        slots: joon::SLOTS,
        look: model::Look::Boxes(&model::JOON),
    },
    // Eirin heals her owner and their other dolls.
    Doll {
        name: goals::EIRIN,
        item: "alice_dolls:eirin_doll",
        sprite: "alice_dolls:entity/eirin",
        held: "lunatic:eirin_longbow",
        slots: EXTRA_SLOTS,
        look: model::Look::Boxes(&model::EIRIN),
    },
    // Nitori builds her owner's Horizonmatica placements, on power: one row, and a battery slot.
    Doll {
        name: goals::NITORI,
        item: "alice_dolls:nitori_doll",
        sprite: "alice_dolls:entity/nitori",
        held: "",
        slots: INVENTORY,
        look: model::Look::Boxes(&model::NITORI),
    },
    // Satori finds structures and biomes (her item used); on her owner's head she tells who placed
    // a block and where a player is; on their back she shows them who is near (`satori`).
    Doll {
        name: goals::SATORI,
        item: "alice_dolls:satori_doll",
        sprite: "alice_dolls:entity/satori",
        held: "",
        slots: EXTRA_SLOTS,
        look: model::Look::Boxes(&model::SATORI),
    },
];

/// Nitori's battery slot: the last cell of her bauble grid (the first, before 0.47.5: a battery
/// left there moves over).
pub(crate) const NITORI_BATTERY: usize = goals::BAUBLE_SLOTS / 2;
pub(crate) const OOEDO_CHIP: &str = "alice_dolls:ooedo_chip";
const OOEDO_BLAST_FE: u32 = 2_000;

/// Ooedo went off: without her chip she goes back to her owner's pocket. With it she stays out if
/// the battery in her battery slot pays for the blast, or a TNT from her inventory does.
fn ooedo_after_blast(host: &mut dyn ServerHost, id: u32) {
    let holder = Holder::Entity(id);
    if !DOLL.has(host, holder).unwrap_or(false) {
        return;
    }
    let mut data = DOLL.get(host, holder).unwrap_or_default();
    let chip = data.extensions.iter().flatten().any(|s| s.item == OOEDO_CHIP);
    if chip {
        if let Some(b) = data.baubles.get(NITORI_BATTERY).cloned().flatten()
            && nitori::settle(host, &b, 0, 0).is_some_and(|(have, _, _)| have >= OOEDO_BLAST_FE)
            && let Some((_, _, back)) = nitori::settle(host, &b, OOEDO_BLAST_FE, 0)
        {
            data.baubles[NITORI_BATTERY] = back;
            let _ = DOLL.set(host, holder, data);
            return;
        }
        let mut items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        if let Some(slot) = items.iter_mut().find(|s| s.as_ref().is_some_and(|s| s.item == "minecraft:tnt" && s.count > 0)) {
            if let Some(st) = slot.as_mut()
                && st.count > 1
            {
                st.count -= 1;
            } else {
                *slot = None;
            }
            goals::put_inventory(id, items.clone());
            data.items = items;
            let _ = DOLL.set(host, holder, data);
            return;
        }
    }
    let owner = data.owner;
    if owner == 0 {
        return;
    }
    let Some(dimension) = host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned()) else { return };
    let _ = doll_dies(host, id);
    remove_entity(host, &dimension, id);
    let text = if chip { "Ooedo Doll : no power or TNT left, back to your pocket" } else { "Ooedo Doll : back to your pocket" };
    host.action_bar(owner, Text::literal(text));
}
/// How far from where she began it an unanchored patrolling doll may wander before she counts as lost.
const LOST_DISTANCE: f64 = 100.0;

/// Where a doll now at `at` in `dimension` began her patrol: where she was first seen on it, for as
/// long as she is, with no anchor to keep to.
fn patrol_spot(data: &DollData, dimension: &str, at: [f64; 3]) -> Option<([i32; 3], String)> {
    if goals::base_mode(data.mode) != goals::PATROL || data.anchor.is_some() || has_anchor_chip(data) {
        return None;
    }
    data.patrol_from.clone().or_else(|| Some((at.map(|v| v.floor() as i32), dimension.to_owned())))
}

/// Whether a doll at `at` in `dimension` is lost, having begun her patrol at `from`.
fn strayed(from: &([i32; 3], String), dimension: &str, at: [f64; 3]) -> bool {
    from.1 != dimension || (0..3).map(|i| (at[i] - f64::from(from.0[i])).powi(2)).sum::<f64>() > LOST_DISTANCE * LOST_DISTANCE
}
/// Each doll's times lost, by her tag.
static LOST_STRIKES: LazyLock<Mutex<HashMap<u64, u8>>> = LazyLock::new(Default::default);
static NITORI_LAST: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);

/// The Kappa Tech Doll Charger: Nitori draws power from one she stands on, and goes home to one
/// beside her anchor.
const DOLL_CHARGER: &str = "kappa_tech:doll_charger";

/// What Nitori has on her screen: her power and the most she holds, for her owner's client.
static NITORI_SHOWN: LazyLock<Mutex<HashMap<u128, (u32, u32)>>> = LazyLock::new(Default::default);
/// What her owner's client was told last.
static NITORI_SENT: LazyLock<Mutex<HashMap<u128, (u32, u32)>>> = LazyLock::new(Default::default);
/// The client's: her power on the Nitori screen open now.
static CLIENT_NITORI_FE: Mutex<Option<(u32, u32)>> = Mutex::new(None);

pub(crate) fn client_nitori_fe() -> Option<(u32, u32)> {
    CLIENT_NITORI_FE.lock().ok().and_then(|c| *c)
}

/// The London Doll is no longer made: every London, placed or as an item, becomes a Shanghai Doll,
/// keeping all it had (its items, favour, level, owner and the rest).
pub(crate) const LONDON_ITEM: &str = "alice_dolls:london_doll";
pub(crate) const SHANGHAI_ITEM: &str = "alice_dolls:shanghai_doll";

/// A London item as the Shanghai it now is, its data kept: None for anything else.
pub(crate) fn as_shanghai(stack: &ItemStack) -> Option<ItemStack> {
    (stack.item == LONDON_ITEM).then(|| ItemStack { item: SHANGHAI_ITEM.into(), ..stack.clone() })
}

/// The London items in `player`'s inventory, and in the menu they have open (a chest, a barrel,
/// a backpack...), turned into Shanghais, each in its own slot.
fn londons_to_shanghais(host: &mut dyn ServerHost, player: u128, menu: Option<mod_api::MenuRef>) {
    use mod_api::ItemPlace;
    let open = menu.map_or(0, |_| host.menu_contents(player).map_or(0, |c| c.len()));
    let places = (0..36)
        .chain([-106])
        .map(|slot| ItemPlace::PlayerSlot { player, slot })
        .chain(menu.into_iter().flat_map(|menu| (0..open).map(move |slot| ItemPlace::MenuSlot { menu, slot })))
        .collect::<Vec<_>>();
    for place in places {
        london_to_shanghai(host, &place);
    }
}

/// The London item at `place`, if one is there, turned into a Shanghai.
fn london_to_shanghai(host: &mut dyn ServerHost, place: &mod_api::ItemPlace) {
    use mod_api::{HostTransaction, ItemResource};
    {
        let Some(game) = place.stack(host) else { return };
        if game.item().id(host) != LONDON_ITEM {
            return;
        }
        let Some(mut one) = ItemStack::from_game(host, &game).as_ref().and_then(as_shanghai) else { return };
        one.count = 1;
        let Some(one) = one.to_game(host) else { return };
        let count = game.count();
        let _ = host.transaction(|host, tx| {
            if place.extract(host, tx, &ItemResource::of(&game), count) == count && place.insert(host, tx, &ItemResource::of(&one), count) == count {
                Ok(())
            } else {
                Err(())
            }
        });
    }
}

pub(crate) fn doll_named(name: &str) -> Option<&'static Doll> {
    DOLLS.iter().find(|d| d.name == name)
}

fn doll_for_item(item: &str) -> Option<&'static Doll> {
    DOLLS.iter().find(|d| d.item == item)
}

/// Which doll the mob `id` is, by its name.
fn doll_of(host: &dyn Host, id: u32) -> Option<&'static Doll> {
    let name = host.entity(id).and_then(|e| e.name(host))?;
    doll_named(&name)
}

/// A doll's health when its kind is not known: a character doll's.
const HEALTH: f32 = goals::DOLL_HEALTH;

fn health_of(doll: &Doll) -> f32 {
    goals::base_health(doll.name)
}
/// The original's starting state bits, 528: chat level 2.
const DEFAULT_CHAT_LEVEL: u8 = 2;

#[derive(Default)]
struct Mod;

/// What is saved with a doll beyond the game's own data.
#[derive(Clone, Debug, PartialEq)]
struct DollData {
    /// The player's UUID.
    owner: u128,
    mode: u8,
    /// Work AI on or off.
    enabled: bool,
    chat_level: u8,
    /// Its inventory, by slot.
    items: Vec<Option<ItemStack>>,
    /// A Moscow doll's doll: its UUID, 0 for none.
    bound: u128,
    /// A Diamond or Netherite Horai keeps the stone and earth it digs, rather than voiding it.
    keep_rock: bool,
    /// It doesn't empty what it carries into the chest by its anchor.
    no_deposit: bool,
    /// A storage doll leaves dropped items where they lie (its menu's switch).
    no_collect: bool,
    /// Its void filter (`filter`): the items, each counted as its number.
    filter: Vec<Option<ItemStack>>,
    /// The filter keeps only its items (else it voids them).
    whitelist: bool,
    /// Its baubles: the 4x4 grid, `goals::BAUBLE_SLOTS` of them.
    baubles: Vec<Option<ItemStack>>,
    /// Its extension parts: the row of chip slots, `remote::SLOTS` of them.
    extensions: Vec<Option<ItemStack>>,
    /// The anchor it keeps to on patrol: the nearest within 30 blocks when it was placed or set to
    /// patrol.
    anchor: Option<[i32; 3]>,
    /// Experience points it has picked up, for its owner to take with a glass bottle.
    xp: u32,
    /// Favour points, from food it ate and Point items it was given: its level comes from them.
    favour: u32,
    /// The level it was at when it took its present form: a Horai or Goliath grows into its next
    /// form three levels on.
    form_level: u32,
    /// The earlier form she takes while she wears the Pacifier ("" for her own).
    form: String,
    /// A Horai's giga quarry: its corner (least x and z) and top layer, while she digs it.
    giga: Option<[i32; 3]>,
    /// This doll's own id, saved with it and new each time a doll is placed: however often it is
    /// loaded again (under a new entity id), it is known as one doll by this. 0 until it is given one.
    tag: u64,
    /// Joon's trades, as her owner set them.
    trades: Vec<joon::Trade>,
    /// On standby, the block it keeps to: where it was when it was put on standby.
    standby_at: Option<[i32; 3]>,
    /// The dimension that block is in.
    standby_in: Option<String>,
    /// Where her Anchor Chip keeps her while she is on patrol, and in which dimension.
    chip_at: Option<([i32; 3], String)>,
    /// Where she began the patrol she is on, and in which dimension ([`patrol_spot`]).
    patrol_from: Option<([i32; 3], String)>,
    /// Nitori's power, in FE.
    energy: u32,
    /// The name its owner gave it with a name tag, shown after its title ("" for none): only the
    /// small dolls and the Goliaths take one (`nameable`).
    nickname: String,
    phantom: bool,
    hostile: bool,
    guignol: bool,
    /// A phantom clone's original, by its own id (`tag`); 0 for every other doll.
    copy_of: u64,
    /// Called by Alice's Grimoire (`summons`): never loaded again.
    summoned: bool,
}

impl Default for DollData {
    fn default() -> Self {
        Self {
            owner: 0,
            mode: goals::STANDBY,
            enabled: true,
            chat_level: DEFAULT_CHAT_LEVEL,
            items: vec![None; INVENTORY],
            bound: 0,
            keep_rock: false,
            no_deposit: false,
            no_collect: false,
            filter: vec![None; filter::CELLS],
            whitelist: false,
            baubles: vec![None; goals::BAUBLE_SLOTS],
            extensions: vec![None; remote::SLOTS],
            xp: 0,
            favour: 0,
            form_level: 0,
            form: String::new(),
            anchor: None,
            giga: None,
            tag: 0,
            trades: Vec::new(),
            standby_at: None,
            standby_in: None,
            chip_at: None,
            patrol_from: None,
            energy: 0,
            nickname: String::new(),
            phantom: false,
            hostile: false,
            guignol: false,
            copy_of: 0,
            summoned: false,
        }
    }
}

/// A new doll id: random, never 0.
fn new_tag() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    h.finish().max(1)
}

fn encode(data: &DollData) -> Result<Compound, AttachmentError> {
    let mut tag: Compound = [
        ("owner_high".into(), Tag::Long((data.owner >> 64) as i64)),
        ("owner_low".into(), Tag::Long(data.owner as u64 as i64)),
        ("mode".into(), Tag::Byte(data.mode as i8)),
        ("enabled".into(), Tag::Byte(i8::from(data.enabled))),
        ("chat_level".into(), Tag::Byte(data.chat_level as i8)),
        ("Items".into(), stacks::encode_items(&split_big(&data.items))),
        ("bound_high".into(), Tag::Long((data.bound >> 64) as i64)),
        ("bound_low".into(), Tag::Long(data.bound as u64 as i64)),
        ("keep_rock".into(), Tag::Byte(i8::from(data.keep_rock))),
        ("no_deposit".into(), Tag::Byte(i8::from(data.no_deposit))),
        ("no_collect".into(), Tag::Byte(i8::from(data.no_collect))),
        ("Baubles".into(), stacks::encode_items(&data.baubles)),
    ]
    .into();
    if data.filter.iter().any(Option::is_some) {
        tag.insert("Filter".into(), stacks::encode_items(&data.filter));
    }
    if data.whitelist {
        tag.insert("whitelist".into(), Tag::Byte(1));
    }
    if data.extensions.iter().any(Option::is_some) {
        tag.insert("Extensions".into(), stacks::encode_items(&data.extensions));
    }
    if let Some(a) = data.anchor {
        tag.insert("anchor".into(), Tag::IntArray(a.to_vec()));
    }
    if data.xp > 0 {
        tag.insert("xp".into(), Tag::Int(data.xp.min(i32::MAX as u32) as i32));
    }
    if data.favour > 0 {
        tag.insert("favour".into(), Tag::Int(data.favour.min(i32::MAX as u32) as i32));
    }
    if data.form_level > 0 {
        tag.insert("form_level".into(), Tag::Int(data.form_level as i32));
    }
    if !data.form.is_empty() {
        tag.insert("form".into(), Tag::String(data.form.as_str().into()));
    }
    if let Some(g) = data.giga {
        tag.insert("giga".into(), Tag::IntArray(g.to_vec()));
    }
    if data.tag != 0 {
        tag.insert("doll_id".into(), Tag::Long(data.tag as i64));
    }
    if !data.trades.is_empty() {
        tag.insert("Trades".into(), joon::encode_trades(&data.trades));
    }
    if let Some(s) = data.standby_at {
        tag.insert("standby_at".into(), Tag::IntArray(s.to_vec()));
    }
    if let Some(d) = &data.standby_in {
        tag.insert("standby_in".into(), Tag::String(d.as_str().into()));
    }
    if let Some((at, d)) = &data.chip_at {
        tag.insert("chip_at".into(), Tag::IntArray(at.to_vec()));
        tag.insert("chip_in".into(), Tag::String(d.as_str().into()));
    }
    if let Some((at, d)) = &data.patrol_from {
        tag.insert("patrol_from".into(), Tag::IntArray(at.to_vec()));
        tag.insert("patrol_in".into(), Tag::String(d.as_str().into()));
    }
    if !data.nickname.is_empty() {
        tag.insert("nickname".into(), Tag::String(data.nickname.as_str().into()));
    }
    if data.energy > 0 {
        tag.insert("energy".into(), Tag::Int(data.energy.min(i32::MAX as u32) as i32));
    }
    if data.phantom {
        tag.insert("phantom".into(), Tag::Int(1));
    }
    if data.summoned {
        tag.insert("summoned".into(), Tag::Int(1));
    }
    if data.hostile {
        tag.insert("hostile".into(), Tag::Int(1));
    }
    if data.guignol {
        tag.insert("guignol".into(), Tag::Int(1));
    }
    if data.copy_of != 0 {
        tag.insert("copy_of".into(), Tag::Long(data.copy_of as i64));
    }
    Ok(tag)
}

/// A grid saved by the 4x4 version, into the 3x3: the first nine kept, the rest into empty inventory
/// slots (and lost only when there are none).
fn fit_baubles(data: &mut DollData) {
    let worn: Vec<ItemStack> = data.baubles.drain(..).flatten().collect();
    data.baubles = vec![None; goals::BAUBLE_SLOTS];
    for (i, b) in worn.into_iter().enumerate() {
        if i < goals::BAUBLE_SLOTS {
            data.baubles[i] = Some(b);
        } else if let Some(slot) = data.items.iter_mut().find(|s| s.is_none()) {
            *slot = Some(b);
        }
    }
}

fn decode(tag: &Compound) -> Result<DollData, AttachmentError> {
    let long = |key: &str| match tag.get(&key.into()) {
        Some(Tag::Long(n)) => Ok(*n as u64),
        _ => Err(AttachmentError::Decode),
    };
    let byte = |key: &str| match tag.get(&key.into()) {
        Some(Tag::Byte(n)) => Some(*n as u8),
        _ => None,
    };
    // A doll saved by the first version has only `standby`, and otherwise followed.
    let old_mode = if byte("standby") == Some(1) { goals::STANDBY } else { goals::FOLLOW };
    let mut data = DollData {
        owner: (u128::from(long("owner_high")?) << 64) | u128::from(long("owner_low")?),
        mode: byte("mode").unwrap_or(old_mode),
        enabled: byte("enabled").is_none_or(|n| n != 0),
        chat_level: byte("chat_level").unwrap_or(DEFAULT_CHAT_LEVEL),
        // Every slot a doll can have (a slot past them was lost before), and big stacks put back.
        items: merge_big(stacks::decode_items(tag.get(&"Items".into()), 256)),
        bound: match (long("bound_high"), long("bound_low")) {
            (Ok(h), Ok(l)) => (u128::from(h) << 64) | u128::from(l),
            _ => 0,
        },
        keep_rock: byte("keep_rock").is_some_and(|n| n != 0),
        no_deposit: byte("no_deposit").is_some_and(|n| n != 0),
        no_collect: byte("no_collect").is_some_and(|n| n != 0),
        filter: stacks::decode_items(tag.get(&"Filter".into()), filter::CELLS),
        whitelist: byte("whitelist").is_some_and(|n| n != 0),
        baubles: stacks::decode_items(tag.get(&"Baubles".into()), 16),
        extensions: stacks::decode_items(tag.get(&"Extensions".into()), remote::SLOTS),
        anchor: match tag.get(&"anchor".into()) {
            Some(Tag::IntArray(v)) if v.len() == 3 => Some([v[0], v[1], v[2]]),
            _ => None,
        },
        xp: match tag.get(&"xp".into()) {
            Some(Tag::Int(n)) => (*n).max(0) as u32,
            _ => 0,
        },
        favour: match tag.get(&"favour".into()) {
            Some(Tag::Int(n)) => (*n).max(0) as u32,
            _ => 0,
        },
        form_level: match tag.get(&"form_level".into()) {
            Some(Tag::Int(n)) => (*n).max(0) as u32,
            _ => 0,
        },
        form: match tag.get(&"form".into()) {
            Some(Tag::String(s)) => s.to_string_lossy(),
            _ => String::new(),
        },
        giga: match tag.get(&"giga".into()) {
            Some(Tag::IntArray(v)) if v.len() == 3 => Some([v[0], v[1], v[2]]),
            _ => None,
        },
        tag: long("doll_id").unwrap_or(0),
        trades: joon::decode_trades(tag.get(&"Trades".into())),
        standby_at: match tag.get(&"standby_at".into()) {
            Some(Tag::IntArray(v)) if v.len() == 3 => Some([v[0], v[1], v[2]]),
            _ => None,
        },
        standby_in: match tag.get(&"standby_in".into()) {
            Some(Tag::String(s)) => s.to_string().ok(),
            _ => None,
        },
        patrol_from: match (tag.get(&"patrol_from".into()), tag.get(&"patrol_in".into())) {
            (Some(Tag::IntArray(v)), Some(Tag::String(d))) if v.len() == 3 => d.to_string().ok().map(|d| ([v[0], v[1], v[2]], d)),
            _ => None,
        },
        chip_at: match (tag.get(&"chip_at".into()), tag.get(&"chip_in".into())) {
            (Some(Tag::IntArray(v)), Some(Tag::String(d))) if v.len() == 3 => d.to_string().ok().map(|d| ([v[0], v[1], v[2]], d)),
            _ => None,
        },
        energy: match tag.get(&"energy".into()) {
            Some(Tag::Int(n)) => (*n).max(0) as u32,
            _ => 0,
        },
        nickname: match tag.get(&"nickname".into()) {
            Some(Tag::String(s)) => clean_nickname(&s.to_string_lossy()),
            _ => String::new(),
        },
        phantom: matches!(tag.get(&"phantom".into()), Some(Tag::Int(1))),
        hostile: matches!(tag.get(&"hostile".into()), Some(Tag::Int(1))),
        guignol: matches!(tag.get(&"guignol".into()), Some(Tag::Int(1))),
        copy_of: long("copy_of").unwrap_or(0),
        summoned: matches!(tag.get(&"summoned".into()), Some(Tag::Int(1))),
    };
    fit_baubles(&mut data);
    Ok(data)
}

/// The point nearest `at`.
fn nearest_point(at: [f64; 3], points: impl IntoIterator<Item = [f64; 3]>) -> Option<[f64; 3]> {
    let d2 = |p: &[f64; 3]| (0..3).map(|i| (p[i] - at[i]).powi(2)).sum::<f64>();
    points.into_iter().min_by(|a, b| d2(a).total_cmp(&d2(b)))
}

static CATCH_ROLLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x9e37_79b9);

/// The catches that come in enchanted, as fishing treasure's do (`enchant_with_levels` 30 from
/// `#minecraft:on_random_loot`): a book becomes an enchanted book.
const ENCHANTED_CATCHES: [&str; 3] = ["minecraft:book", "minecraft:bow", "minecraft:fishing_rod"];

/// `stack` enchanted at level 30 by doll `doll`'s level's random; None when the roll was refused.
fn enchant_catch(host: &mut dyn ServerHost, doll: u32, stack: &ItemStack) -> Option<ItemStack> {
    let level = host.entity(doll)?.level(host)?;
    let game = stack.to_game(host)?;
    let pool = mod_api::Identifier::parse("minecraft:on_random_loot").ok()?;
    let rolled = mod_api::ItemResource::of(&game).enchant_randomly(host, level, 30, &pool).ok()??;
    ItemStack::from_game(host, &rolled.to_stack(1)?)
}

/// What a catch gives in experience, as `FishingHook.retrieve` does: 1 to 6 points, by `roll`.
fn fishing_xp(roll: u32) -> u32 {
    let mut x = roll.wrapping_mul(0x9e37_79b9);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2c1b_3c6d);
    x ^= x >> 12;
    1 + x % 6
}

/// How far round a doll it draws experience orbs in.
const XP_REACH: f64 = 4.0;

/// Takes in the experience orbs round doll `id`: whether it took any.
fn absorb_xp(host: &mut dyn ServerHost, id: u32, data: &mut DollData) -> bool {
    let Some(entity) = host.entity(id) else { return false };
    let (Some(at), Some(level)) = (entity.position(host), entity.level(host)) else { return false };
    let dimension = level.dimension_id().to_owned();
    let min = [at[0] - XP_REACH, at[1] - 2.0, at[2] - XP_REACH];
    let max = [at[0] + XP_REACH, at[1] + 3.0, at[2] + XP_REACH];
    let mut took = false;
    for orb in host.experience_orbs(&dimension, min, max) {
        let points = (orb.value.max(0) as u32).saturating_mul(orb.count.max(1));
        // Gone at once, or, if this game won't remove it, aged out on its next tick.
        if remove_entity(host, &dimension, orb.id) || host.set_experience_orb(&dimension, orb.id, None, None, Some(6000)) {
            data.xp = data.xp.saturating_add(points);
            took = true;
        }
    }
    if took {
        level.play_sound(host, "minecraft:entity.experience_orb.pickup", at, mod_api::SoundSource::Neutral, 0.3, 1.4);
    }
    took
}

/// Dolls that only follow their owner (or ride on their back): no mode button, no other mode.
pub(crate) fn follow_only(name: &str) -> bool {
    matches!(name, goals::ALICE | goals::YUKARI | goals::JOON | goals::SATORI)
}

/// `toggleMode`.
fn is_goliath(name: &str) -> bool {
    name == goals::GOLIATH || name == goals::NETHERITE_GOLIATH
}

/// The next mode for `doll`: a Goliath is too big for its owner's head, and skips Rideon.
fn next_mode_of(name: &str, mode: u8) -> u8 {
    let next = next_mode(mode);
    if next == goals::RIDE && is_goliath(name) { goals::STANDBY } else { next }
}

fn next_mode(mode: u8) -> u8 {
    match mode {
        goals::STANDBY => goals::PATROL,
        goals::PATROL => goals::FOLLOW,
        goals::FOLLOW => goals::RIDE,
        _ => goals::STANDBY,
    }
}

/// The strong mode an ink sac gives `doll`, if it has one.
fn strong_mode(name: &str) -> Option<u8> {
    match name {
        goals::REIMU => Some(goals::STRONG_PATROL),
        goals::MARISA => Some(goals::STRONG_RIDE),
        _ => None,
    }
}

/// The special mode doll `name` goes to next from `mode`: each she has in turn, then standby. None
/// for a doll with none.
fn next_secret(name: &str, mode: u8) -> Option<u8> {
    let round: &[u8] = match name {
        goals::DIAMOND_HORAI | goals::NETHERITE_HORAI => &[goals::SECRET, goals::SECRET_ALL, goals::GIGA],
        goals::PATCHOULI => &[goals::SNIPE],
        goals::YUUKA => &[goals::BLOOM],
        n if is_horai(n) => &[goals::GIGA],
        n => return strong_mode(n).map(|s| if s == mode { goals::STANDBY } else { s }),
    };
    Some(match round.iter().position(|m| *m == mode) {
        Some(i) => round.get(i + 1).copied().unwrap_or(goals::STANDBY),
        None => round[0],
    })
}

/// Puts doll `id` into `mode` as a click with its item would.
fn enter_secret(host: &mut dyn ServerHost, id: u32, data: &mut DollData, mode: u8) {
    let place = host.entity(id).and_then(|e| Some((e.position(host)?, e.level(host)?.dimension_id().to_owned())));
    data.giga = None;
    if let Some((at, dimension)) = place {
        match mode {
            goals::GIGA => data.giga = Some(goals::giga_corner(at.map(|c| c.floor() as i32))),
            goals::STRONG_PATROL => data.anchor = nearest_anchor(&dimension, data.owner, at),
            _ => {}
        }
    } else if mode == goals::GIGA {
        return;
    }
    data.mode = mode;
    if mode != goals::STANDBY {
        data.enabled = true;
    }
    say(host, id, data, 1, mode_name(mode));
}

fn mode_name(mode: u8) -> &'static str {
    match mode {
        goals::PATROL => "Patrol mode",
        goals::FOLLOW => "Follow mode",
        goals::RIDE => "Rideon mode",
        goals::SECRET => "Secret mode: off to find diamonds and ancient debris",
        goals::SECRET_ALL => "Secret mode, every ore: ancient debris, diamonds, gold and emeralds first, coal last",
        goals::GIGA => "Giga quarry: a 20x20 pit, down to bedrock",
        goals::BLOOM => "Secret mode: free bonemeal, and her wheat baked into bread",
        goals::SNIPE => "Secret mode: twice the damage, at anything within 128 blocks",
        goals::STRONG_PATROL => "Secret mode: on patrol, with twice the damage and sight",
        goals::STRONG_RIDE => "Secret mode: on your head, with twice the damage and range",
        _ => "Standby mode",
    }
}

/// `chatMessage`'s `lastMsg`: a doll does not repeat itself.
static LAST_SAID: LazyLock<Mutex<HashMap<u32, String>>> = LazyLock::new(Default::default);

/// `chatMessage`: tells the owner, if the doll's chat level allows and it is news, over their
/// hotbar rather than in chat.
fn say(host: &mut dyn ServerHost, id: u32, data: &DollData, level: u8, text: &str) {
    if data.chat_level < level {
        return;
    }
    let Ok(mut last) = LAST_SAID.lock() else { return };
    if last.get(&id).is_some_and(|said| said.eq_ignore_ascii_case(text)) {
        return;
    }
    last.insert(id, text.to_owned());
    drop(last);
    let name = doll_of(host, id).map_or("Doll", |d| d.name);
    host.action_bar(data.owner, Text::literal(format!("{} : {text}", titled(name, &data.nickname))));
}

/// A doll's sound, at `at`, for everyone near it in its level (`play_local_sound` is this client's
/// alone, and nothing at all on a dedicated server).
fn doll_sound(host: &mut dyn ServerHost, id: u32, sound: &str, at: [f64; 3], volume: f32, pitch: f32) {
    match host.entity(id).and_then(|e| e.level(host)) {
        Some(level) => {
            level.play_sound(host, sound, at, SOUND_NEUTRAL, volume, pitch);
        }
        None => {}
    }
}

/// A sound a player made, for everyone near them in `dimension`.
fn player_sound(host: &mut dyn ServerHost, dimension: &str, sound: &str, at: [f64; 3], volume: f32, pitch: f32) {
    match host.level(dimension) {
        Some(level) => {
            level.play_sound(host, sound, at, SOUND_NEUTRAL, volume, pitch);
        }
        None => {}
    }
}

/// `SoundSource.NEUTRAL`.
const SOUND_NEUTRAL: mod_api::SoundSource = mod_api::SoundSource::Neutral;

fn click(host: &mut dyn ServerHost, id: u32) {
    if let Some(at) = host.entity(id).and_then(|e| e.position(host)) {
        doll_sound(host, id, "minecraft:ui.button.click", at, 0.3, 1.0);
    }
}

fn tell_state(id: u32, data: &DollData) {
    // Joon, out visiting, follows whoever she is with.
    if let Some(target) = joon_play::visiting(id) {
        goals::set_state(id, goals::FOLLOW, true, target);
        return;
    }
    goals::set_state(id, data.mode, data.enabled, data.owner);
    goals::set_giga_site(id, if data.mode == goals::GIGA { data.giga } else { None });
}

/// The Horai dolls, each of which can dig a giga quarry.
fn is_horai(name: &str) -> bool {
    name == goals::HORAI || name == goals::DIAMOND_HORAI || name == goals::NETHERITE_HORAI
}

/// Yuuka's item for her other mode.
const BLOOM_ITEM: &str = "minecraft:cactus";

/// What a giga quarry is entered with: sneak and right-click a Horai holding this.
const GIGA_PICKAXE: &str = "minecraft:golden_pickaxe";

static DOLL: AttachmentType<DollData> = AttachmentType {
    namespace: "alice_dolls",
    name: "doll",
    default: DollData::default,
    codec: Some(AttachmentCodec { encode, decode }),
    copy_on_death: false,
    sync: false,
};

/// What is remembered of each doll seen since the game started: a dying or exploding doll's item
/// and inventory go to its owner, and by then its attachment may be gone.
#[derive(Clone)]
struct Known {
    doll: &'static Doll,
    owner: u128,
    items: Vec<Option<ItemStack>>,
    baubles: Vec<Option<ItemStack>>,
    extensions: Vec<Option<ItemStack>>,
    favour: u32,
    form_level: u32,
    trades: Vec<joon::Trade>,
    /// Its void filter, and whether it is a whitelist.
    filter: Vec<Option<ItemStack>>,
    whitelist: bool,
    /// The name its owner gave it with a name tag ("" for none).
    nickname: String,
    tag: u64,
}

static KNOWN: LazyLock<Mutex<HashMap<u32, Known>>> = LazyLock::new(Default::default);

fn remember(id: u32, doll: &'static Doll, data: &DollData) {
    if let Ok(mut known) = KNOWN.lock() {
        known.insert(
            id,
            Known {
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
            },
        );
    }
}

fn known(id: u32) -> Option<Known> {
    KNOWN.lock().ok()?.get(&id).cloned()
}

fn forget(id: u32) -> Option<Known> {
    goals::set_pull(id, false);
    LATER.lock().ok().map(|mut l| l.remove(&id));
    SEEN.lock().ok().map(|mut s| s.remove(&id));
    TAGS.lock().ok().map(|mut t| t.remove(&id));
    tend::clone_gone(id);
    KNOWN.lock().ok()?.remove(&id)
}

/// Each known doll's own id (`DollData::tag`), from its ticks.
static TAGS: LazyLock<Mutex<HashMap<u32, u64>>> = LazyLock::new(Default::default);

fn tag_of(id: u32) -> u64 {
    TAGS.lock().ok().and_then(|t| t.get(&id).copied()).unwrap_or(0)
}

/// Doll `id` is the doll with its own id `tag`: any doll known under another entity id with that id
/// is this one from an earlier load, and is forgotten. Returns the entity ids forgotten.
fn claim_tag(id: u32, tag: u64) -> Vec<u32> {
    let stale: Vec<u32> = match TAGS.lock() {
        Ok(mut t) => {
            t.insert(id, tag);
            t.iter().filter(|&(&other, &was)| other != id && was == tag).map(|(&other, _)| other).collect()
        }
        Err(_) => return Vec::new(),
    };
    for &other in &stale {
        forget(other);
    }
    stale
}

/// Whether a doll with this health is one still: not gone (no body), nor dead. One whose health can't
/// be read is taken to be.
fn stands(health: Option<Option<f32>>) -> bool {
    health.is_some_and(|h| h.is_none_or(|h| h > 0.0))
}

/// Dolls that died: the death's own drops are cleared.
static DIED: LazyLock<Mutex<std::collections::HashSet<u32>>> = LazyLock::new(Default::default);

/// Doll `id` dies, whatever killed it (a mob, another doll, the void): its item and all it carried
/// go to its owner, or drop where it fell when they can't take them, and it is forgotten, with any
/// entry for it from an earlier load.
/// What `dress` last gave each doll: its max health (as bits) and the four pieces it wears.
static DRESSED: LazyLock<Mutex<HashMap<u32, (u32, [Option<ItemStack>; 4])>>> = LazyLock::new(Default::default);

/// Where armour part 0 (the helmet) to 3 (the boots) is worn.
const WORN: [mod_api::EquipmentSlot; 4] =
    [mod_api::EquipmentSlot::Head, mod_api::EquipmentSlot::Chest, mod_api::EquipmentSlot::Legs, mod_api::EquipmentSlot::Feet];

/// A doll's level and armour, on the doll mob itself (as `goals::wear_armour` and the levelled
/// health of the pre-SDK mod did): its max health grows with its love level (a doll gets the new
/// health in full), and what is in its armour slots, each only when it is that piece, is worn as its
/// equipment, so it counts against every blow.
///
/// What the doll mob really has is read back every time, never taken from what was last written:
/// a write made before the mob was ready, or anything that puts the type's max health back or
/// clears its equipment (a reload, a merge of its data), is put right on the next tick.
fn dress(host: &mut dyn ServerHost, id: u32, doll: &Doll, items: &[Option<ItemStack>], level: u32) {
    let want = worn_wanted(doll, items);
    let health = goals::levelled_health(health_of(doll), level);
    let had = DRESSED.lock().ok().and_then(|d| d.get(&id).cloned());
    let Some(living) = host.entity(id).and_then(|e| host.living(e)) else { return };
    // The mob's own maximum, which its hits and healing go by. Not the attribute map's base: the
    // doll's type has no row in the game's attribute catalog, so that read always comes back empty.
    let max = living.max_health(host).map(f64::from);
    if max.is_none_or(|m| (m - f64::from(health)).abs() > 1e-3) {
        let ok = living.set_attribute_base(host, "minecraft:max_health", f64::from(health));
        // Its new health in full when its maximum is new to it (a level, a new form, just placed);
        // a maximum only put back (something reset it) heals nothing; never more than it.
        let now = living.health(host).unwrap_or(health);
        let new = had.as_ref().is_none_or(|(h, _)| *h != health.to_bits());
        if ok && (new || now > health) {
            living.set_health(host, health);
        }
        if !ok && first_time(&DRESS_FAILED, id) {
            debug(host, &format!("dress {id}: max health {health} was refused"));
        }
    }
    for (part, slot) in WORN.into_iter().enumerate() {
        let worn = living.equipment(host, slot).and_then(|s| ItemStack::from_game(host, &s));
        let changed = had.as_ref().is_some_and(|(_, w)| w[part] != want[part]);
        if !changed && same_piece(worn.as_ref(), want[part].as_ref()) {
            continue;
        }
        let stack = want[part].as_ref().and_then(|s| s.to_game(host));
        if !matches!(living.set_equipment(host, slot, stack), Ok(true)) && first_time(&DRESS_FAILED, id) {
            debug(host, &format!("dress {id}: armour part {part} was refused"));
        }
    }
    DRESSED.lock().ok().map(|mut d| d.insert(id, (health.to_bits(), want)));
}

/// The block a doll standing at `at` is on.
fn block_under(at: [f64; 3]) -> [i32; 3] {
    [at[0].floor() as i32, (at[1] + 0.01).floor() as i32, at[2].floor() as i32]
}

/// The block a doll in `mode` at `at` keeps to, having kept to `kept` (in this dimension): on
/// standby the one it was on when it was put on standby, however far off it is now, or with none
/// yet the one it is on; none in a mode that moves. The bell names its new one (`stand_by`).
fn standby_block(mode: u8, kept: Option<[i32; 3]>, at: [f64; 3]) -> Option<[i32; 3]> {
    goals::holds_still(mode).then(|| kept.unwrap_or_else(|| block_under(at)))
}

/// Dolls whose `dress` write was refused, logged once each.
static DRESS_FAILED: LazyLock<Mutex<std::collections::HashSet<u32>>> = LazyLock::new(Default::default);

/// What a doll wears, helmet to boots: what is in each of its armour slots, when it is that piece.
fn worn_wanted(doll: &Doll, items: &[Option<ItemStack>]) -> [Option<ItemStack>; 4] {
    let n = items.len();
    std::array::from_fn(|part| {
        if n < goals::ARMOUR_SLOTS || goals::wears_nothing(doll.name) {
            return None;
        }
        items[goals::armour_slot(n, part)].clone().filter(|s| goals::armour_part(&s.item) == Some(part))
    })
}

/// The armour and toughness of a doll's worn pieces, helmet to boots, as vanilla's armour items
/// give them; another mod's piece counts as iron.
fn armour_of(worn: &[Option<ItemStack>; 4]) -> (f32, f32) {
    worn.iter().enumerate().fold((0.0, 0.0), |(a, t), (part, s)| {
        let Some(s) = s else { return (a, t) };
        let name = s.item.strip_prefix("minecraft:").unwrap_or(&s.item);
        let material = name.rsplit_once('_').map_or(name, |m| m.0);
        let (points, toughness): ([f32; 4], f32) = match material {
            "leather" => ([1.0, 3.0, 2.0, 1.0], 0.0),
            "chainmail" => ([2.0, 5.0, 4.0, 1.0], 0.0),
            "golden" => ([2.0, 5.0, 3.0, 1.0], 0.0),
            "copper" => ([2.0, 4.0, 3.0, 1.0], 0.0),
            "diamond" => ([3.0, 8.0, 6.0, 3.0], 2.0),
            "netherite" => ([3.0, 8.0, 6.0, 3.0], 3.0),
            "turtle" => ([2.0, 0.0, 0.0, 0.0], 0.0),
            _ => ([2.0, 6.0, 5.0, 2.0], 0.0),
        };
        (a + points[part], t + toughness)
    })
}

/// `CombatRules.getDamageAfterAbsorb`: armour takes up to four fifths of a blow, less of a heavy
/// one, and toughness keeps more of it against heavy ones.
fn damage_after_armour(damage: f32, armour: f32, toughness: f32) -> f32 {
    let f = 2.0 + toughness / 4.0;
    let share = (armour - damage / f).clamp(armour * 0.2, 20.0) / 25.0;
    damage * (1.0 - share)
}

/// The harm no armour turns aside (vanilla's `bypasses_armor` damage types).
fn armour_bypassed(damage_type: &str) -> bool {
    matches!(
        damage_type.strip_prefix("minecraft:").unwrap_or(damage_type),
        "on_fire" | "in_wall" | "cramming" | "drown" | "fly_into_wall" | "generic" | "wither" | "dragon_breath"
            | "starve" | "fall" | "freeze" | "stalagmite" | "magic" | "indirect_magic" | "out_of_world"
            | "generic_kill" | "sonic_boom" | "outside_border"
    )
}

/// Whether the piece worn is the one wanted: the same item. Its wear from blows is its own, so a
/// worn piece is not put back to the slot's copy on every hit.
fn same_piece(worn: Option<&ItemStack>, want: Option<&ItemStack>) -> bool {
    match (worn, want) {
        (None, None) => true,
        (Some(a), Some(b)) => a.item == b.item,
        _ => false,
    }
}

/// Takes off what `dress` put on, so a dying doll drops its armour only from its inventory.
fn undress(host: &mut dyn ServerHost, id: u32) {
    DRESSED.lock().ok().map(|mut d| d.remove(&id));
    let Some(living) = host.entity(id).and_then(|e| host.living(e)) else { return };
    for slot in WORN {
        let _ = living.set_equipment(host, slot, None);
    }
}

/// A doll's max health at its love level.
fn levelled_health_of(host: &dyn Host, id: u32) -> f32 {
    let base = doll_of(host, id).map_or(HEALTH, health_of);
    goals::levelled_health(base, goals::level_of(id))
}

fn doll_dies(host: &mut dyn ServerHost, id: u32) -> Flow {
    undress(host, id);
    let place = host.entity(id).and_then(|e| Some((e.level(host)?.dimension_id().to_owned(), e.position(host)?)));
    let tag = TAGS.lock().ok().and_then(|t| t.get(&id).copied());
    let saved = || -> Option<Known> {
        let doll = doll_of(host, id)?;
        let d = DOLL.get(host, Holder::Entity(id)).into_iter().next()?;
        Some(Known { doll, owner: d.owner, items: d.items, baubles: d.baubles, extensions: d.extensions, favour: d.favour, form_level: d.form_level, trades: d.trades, filter: d.filter, whitelist: d.whitelist, nickname: d.nickname, tag: d.tag })
    };
    let Some(mut k) = forget(id).or_else(saved) else { return Flow::Continue };
    if let Some(live) = goals::inventory(id) {
        k.items = live;
    }
    if let Some(tag) = tag {
        let copies: Vec<u32> = TAGS.lock().map(|t| t.iter().filter(|&(_, &g)| g == tag).map(|(&o, _)| o).collect()).unwrap_or_default();
        for other in copies {
            forget(other);
        }
    }
    DIED.lock().ok().map(|mut d| d.insert(id));
    let left = give_to_owner(host, k.owner, belongings(&k));
    if let Some((dimension, at)) = place {
        let _ = drop_stacks(host, &dimension, at, left);
    }
    Flow::Continue
}

/// Doll `id` is the one saved as `uuid`. An entity's id is only for one load of it: when a doll's
/// chunk or level is loaded again it comes back under a new id, and the doll known under the id it
/// had is this one, so that is forgotten (else it would be in the bell twice and count twice
fn claim(id: u32, uuid: u128) -> Option<u32> {
    let old = UUIDS.lock().ok()?.insert(uuid, id).filter(|&old| old != id)?;
    forget(old).map(|_| old)
}

// ---- Dolls in a level that isn't in place ----
//
// A dedicated server has one level in place at a time, and a doll in any other can't be reached
// (its entity, its data, a teleport) until its own tick puts its level in place. What is done to a
// doll from elsewhere waits for that tick, and what the server shows of a doll is from its last.

/// What a doll was, as of its own last tick.
#[derive(Clone)]
struct Seen {
    dimension: String,
    at: [f64; 3],
    mode: u8,
    enabled: bool,
    hostile: bool,
    when: Instant,
}

static SEEN: LazyLock<Mutex<HashMap<u32, Seen>>> = LazyLock::new(Default::default);
/// How long a doll's last tick still says where it is.
const SEEN_FRESH: Duration = Duration::from_secs(3);

fn seen(id: u32) -> Option<Seen> {
    SEEN.lock().ok()?.get(&id).cloned()
}

type Job = Box<dyn FnOnce(&Mod, &mut dyn ServerHost) + Send>;
/// Work waiting for each doll's level to be in place, in order, each with when it is given up.
static LATER: LazyLock<Mutex<HashMap<u32, Vec<(Instant, Job)>>>> = LazyLock::new(Default::default);
const LATER_MAX: usize = 256;
/// How long an order or a screen waits for its doll.
const ORDER_WAIT: Duration = Duration::from_secs(60);
/// How long what changes a doll's things waits for it (until it is forgotten, in practice).
const SAVE_WAIT: Duration = Duration::from_secs(7 * 24 * 3600);

// ---- The bell, and a doll whose chunk isn't loaded ----
//
// A doll left behind in an unloaded chunk has no tick to come in. The bell holds the chunk it was
// last seen in until it does, or for `ORDER_WAIT`. Loaded again it has a new entity id, so it is
// known by its own (`DollData::tag`).

/// A far doll called by the bell.
struct Called {
    by: u128,
    until: Instant,
    /// Where it was last seen: the dimension, the block and its chunk, held for it.
    dimension: String,
    block: [i32; 3],
}

static CALLED: LazyLock<Mutex<HashMap<u64, Called>>> = LazyLock::new(Default::default);
static BELL_TICKETS: std::sync::OnceLock<mod_api::TicketController> = std::sync::OnceLock::new();

/// Holds the chunk of `block` for a called doll, or lets it go.
fn hold_chunk(host: &mut dyn ServerHost, dimension: &str, block: [i32; 3], on: bool) -> bool {
    let Some(&controller) = BELL_TICKETS.get() else { return false };
    let Some(level) = host.level(dimension) else { return false };
    let Some(chunk) = level.chunk_ref(host, [block[0] >> 4, block[2] >> 4]) else { return false };
    chunk.set_mod_forced(host, controller, mod_api::TicketOwner::Block(block), on, false)
}

/// Calls doll `id`, not ticking where it was last seen, to player `by`: whether it can be.
fn call_far(host: &mut dyn ServerHost, id: u32, by: u128) -> bool {
    let Some(s) = seen(id) else { return false };
    let Some(tag) = TAGS.lock().ok().and_then(|t| t.get(&id).copied()) else { return false };
    let block = block_under(s.at);
    // Held already (rung twice), it stays held.
    let _ = hold_chunk(host, &s.dimension, block, true);
    let old = CALLED.lock().ok().and_then(|mut c| {
        c.insert(tag, Called { by, until: Instant::now() + ORDER_WAIT, dimension: s.dimension.clone(), block })
    });
    if let Some(old) = old.filter(|o| o.block != block || o.dimension != s.dimension) {
        release(host, &old);
    }
    true
}

/// Lets go of the chunk held for `called`, unless another called doll waits in the same block.
fn release(host: &mut dyn ServerHost, called: &Called) {
    let shared = CALLED.lock().is_ok_and(|c| c.values().any(|o| o.block == called.block && o.dimension == called.dimension));
    if !shared {
        hold_chunk(host, &called.dimension, called.block, false);
    }
}

/// The called dolls that never came: their chunks are let go.
fn drop_late_calls(host: &mut dyn ServerHost) {
    let now = Instant::now();
    let late: Vec<(u64, Called)> = CALLED
        .lock()
        .map(|mut c| {
            let tags: Vec<u64> = c.iter().filter(|(_, o)| o.until < now).map(|(&t, _)| t).collect();
            tags.iter().filter_map(|t| Some((*t, c.remove(t)?))).collect()
        })
        .unwrap_or_default();
    for (tag, called) in &late {
        release(host, called);
        if let Some(title) = memory::not_there(*tag) {
            host.tell(called.by, Text::literal(format!("{title} isn't where she was last seen any more")));
        }
    }
}

/// Doll `id`'s own tick, loaded again: if the bell called it, it goes to the ringer and stands by.
fn answer_call(host: &mut dyn ServerHost, id: u32, tag: u64) -> bool {
    let Some(called) = CALLED.lock().ok().and_then(|mut c| c.remove(&tag)) else { return false };
    release(host, &called);
    let Some(p) = host.server_players().into_iter().find(|p| p.uuid == called.by) else { return false };
    // A ringer gone to another dimension since is not followed, as none are called from one.
    if !teleport_mob(host, &p.dimension, id, p.position) {
        return false;
    }
    stand_by(host, id, &p.dimension, p.position);
    true
}

/// Doll `id` stands by where it has been brought: at `at` in `dimension`, its block from now on.
/// A phantom clone keeps the mode her doll is in.
fn stand_by(host: &mut dyn ServerHost, id: u32, dimension: &str, at: [f64; 3]) {
    let holder = Holder::Entity(id);
    if DOLL.has(host, holder).unwrap_or(false) {
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        if tend::is_clone(id) {
            // A phantom clone goes on as her doll does, from here.
            data.mode = tend::original_mode(id).unwrap_or(data.mode);
            data.standby_at = standby_block(data.mode, None, at);
            data.anchor = nearest_anchor(dimension, data.owner, at);
        } else {
            data.mode = goals::STANDBY;
            data.standby_at = Some(block_under(at));
        }
        data.standby_in = data.standby_at.map(|_| dimension.to_owned());
        goals::set_standby_at(id, data.standby_at);
        tell_state(id, &data);
        let _ = DOLL.set(host, holder, data);
    }
}

impl Mod {
    fn draw_screen(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if tend_ui::ours(host, event.screen.id) {
            tend_ui::draw(host, event.draw, event.screen.rect, event.screen.mouse);
            return;
        }
        if satori_ui::ours(host, event.screen.id) {
            satori_ui::draw(host, event.draw, event.screen.rect, event.screen.mouse);
            return;
        }
        if joon_ui::ours(host, event.screen.id) {
            joon_ui::draw(host, event.draw, event.screen.rect, event.screen.mouse);
            return;
        }
        naming::draw(host, event.draw, event.screen);
        let Some(net::Menu { title: name, total: size, offset, view, empty, big, switch_window, .. }) = CLIENT_MENU.lock().ok().and_then(|v| v.clone()) else {
            return;
        };
        if event.screen.title.is_none_or(|t| host.text_string(t).ok().as_deref() != Some(name.as_str())) {
            return;
        }
        let [x, y, _, _] = event.screen.rect;
        tend_ui::draw_pack_button(event.draw, &name, event.screen.rect, event.screen.mouse);
        // Moscow's slots past an item's stack: the item drawn again over a blank slot, with her count.
        for (i, item, count) in big.iter().filter(|b| usize::from(b.0) < view) {
            let i = usize::from(*i);
            let (sx, sy) = (x + 8.0 + 18.0 * (i % 9) as f32, y + 18.0 + 18.0 * (i / 9) as f32);
            if let Some(stack) = ItemStack::new(item.clone(), 1).to_game(host) {
                event.draw.fill([sx, sy, 16.0, 16.0], 0xFF8B_8B8B);
                event.draw.gui_draw_item_with(&stack, [sx, sy], Some(&short_count(*count)));
            }
        }
        // The extension row: a chip's outline in each empty slot, as the armour slots have theirs.
        let row = doll_menu::extension_row(view, name.starts_with(goals::JOON), switch_window.is_some());
        for (k, _) in empty.iter().skip(view).take(remote::SLOTS).enumerate().filter(|(_, e)| **e) {
            let i = row + k;
            let (sx, sy) = (x + 8.0 + 18.0 * (i % 9) as f32, y + 18.0 + 18.0 * (i / 9) as f32);
            event.draw.sprite("alice_dolls_native:gui/extension_slot", [0.0, 0.0, 16.0, 16.0], [sx, sy, 16.0, 16.0], None);
        }
        if name.starts_with(goals::NITORI) {
            let (rect, mouse) = (event.screen.rect, event.screen.mouse);
            nitori_power(&mut *event.draw, rect, mouse, None, CLIENT_NITORI_FE.lock().ok().and_then(|c| *c));
            return;
        }
        if size <= goals::ARMOUR_SLOTS || name.starts_with(goals::JOON) {
            return;
        }
        let first = !OUTLINES_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed);
        let slots = [
            (goals::armour_slot(size, 0), "helmet"),
            (goals::armour_slot(size, 1), "chestplate"),
            (goals::armour_slot(size, 2), "leggings"),
            (goals::armour_slot(size, 3), "boots"),
            (goals::shield_slot(size), "shield"),
        ];
        for (d, sprite) in slots {
            // The doll's slot `d`, where this screen shows it, if it does.
            let Some(i) = d.checked_sub(offset).filter(|&i| i < view) else { continue };
            if empty.get(i) != Some(&true) {
                continue;
            }
            let (sx, sy) = (x + 8.0 + 18.0 * (i % 9) as f32, y + 18.0 + 18.0 * (i / 9) as f32);
            let drawn = event.draw.sprite(&format!("gui/sprites/container/slot/{sprite}"), [0.0, 0.0, 16.0, 16.0], [sx, sy, 16.0, 16.0], None);
            if first {
                debug(host, &format!("outline {sprite} at slot {i} ({sx},{sy}) of {name}: drawn {drawn}"));
            }
        }
    }

    /// Does `job` to doll `id` now if its level is in place and nothing waits before it for the
    /// doll; otherwise in the doll's next tick (unless `wait` is up by then).
    fn at_doll(&self, host: &mut dyn ServerHost, id: u32, wait: Duration, job: Job) {
        let queued = LATER.lock().is_ok_and(|l| l.get(&id).is_some_and(|v| !v.is_empty()));
        if !queued && host.entity(id).is_some() {
            job(self, host);
            return;
        }
        if let Ok(mut l) = LATER.lock() {
            let jobs = l.entry(id).or_default();
            if jobs.len() < LATER_MAX {
                jobs.push((Instant::now() + wait, job));
            }
        }
    }

    /// In doll `id`'s own tick: what waited for it.
    fn run_later(&self, host: &mut dyn ServerHost, id: u32) {
        let jobs = LATER.lock().ok().and_then(|mut l| l.remove(&id)).unwrap_or_default();
        let now = Instant::now();
        for (until, job) in jobs {
            if until >= now {
                job(self, host);
            }
        }
    }
}

/// One right-click reaches the game more than once: each hand asks, and a held button asks again
/// every 4 ticks. A player's click counts only after a pause of `CLICK_GAP` since the last time they
/// asked, so holding the button is one click however long it is held.
static LAST_CLICK: LazyLock<Mutex<HashMap<u128, Instant>>> = LazyLock::new(Default::default);
const CLICK_GAP: Duration = Duration::from_millis(350);

fn fresh_click(player: u128) -> bool {
    let Ok(mut clicks) = LAST_CLICK.lock() else { return true };
    let now = Instant::now();
    let fresh = clicks.get(&player).is_none_or(|at| now.duration_since(*at) >= CLICK_GAP);
    clicks.insert(player, now);
    fresh
}

/// Touhou Items' bomb, and the limited spell card (of a few casts) a doll gives for one: a card of
/// the character it is of. A doll whose character has no card there gives none.
/// Arcadian Dream's bomb, or Touhou Items'.
const BOMBS: [&str; 2] = ["arcadiandream:bomb_item", "thkaguyamod:bomb_item"];
const STARDUST: &str = "thkaguyamod:spell_card_stardust_reverie_limited";
const SPARK: &str = "thkaguyamod:spell_card_master_spark_limited";
/// Arcadian Dream's 1UP.
const EXTEND: &str = "arcadiandream:extend_item";
fn doll_card(name: &str) -> Option<&'static str> {
    Some(match name {
        goals::MARISA => STARDUST,
        goals::REIMU => "thkaguyamod:spell_card_musou_fuuin_limited",
        goals::PATCHOULI => "thkaguyamod:spell_card_agunisyain_limited",
        goals::YUKARI => "thkaguyamod:spell_card_mesh_light_darkness_limited",
        goals::YUUKA => "thkaguyamod:spell_card_kachoufuugetu_limited",
        goals::WAKASAGI => "thkaguyamod:spell_card_tail_fin_slap_limited",
        _ => return None,
    })
}

/// One of `item` dropped where doll `id` stands.
fn drop_at_doll(host: &mut dyn ServerHost, id: u32, item: &str) {
    let Some(e) = host.entity(id) else { return };
    let (Some(at), Some(level)) = (e.position(host), e.level(host)) else { return };
    let dimension = level.dimension_id().to_owned();
    let stack: Compound = [("id".into(), Tag::String(item.into())), ("count".into(), Tag::Int(1))].into();
    let nbt: Compound = [("Item".into(), Tag::Compound(stack)), ("PickupDelay".into(), Tag::Short(10))].into();
    host.summon(&dimension, "minecraft:item", [at[0], at[1] + 0.5, at[2]], nbt);
}

/// Hands `stacks` to `owner`: what did not fit, or everything when the owner is not here.
fn give_to_owner(host: &mut dyn ServerHost, owner: u128, stacks: Vec<ItemStack>) -> Vec<ItemStack> {
    if owner == 0 {
        return stacks;
    }
    stacks.into_iter().filter_map(|stack| host.give_doll_stack(owner, stack)).collect()
}

/// Drop complete stacks, returning any that the level could not spawn.
fn drop_stacks(host: &mut dyn ServerHost, dimension: &str, at: [f64; 3], stacks: Vec<ItemStack>) -> Vec<ItemStack> {
    let Some(level) = host.level(dimension) else {
        return stacks;
    };
    stacks.into_iter().filter(|stack| {
        let Some(game_stack) = stack.to_game(host) else {
            return true;
        };
        !matches!(level.spawn_item_with_motion(host, at[0], at[1] + 0.5, at[2], game_stack, [0.0; 3], 10), Ok(Some(_)))
    }).collect()
}

/// Hands `stacks` to `player`; what doesn't fit (or can't be given now) drops at their feet.
fn give_or_drop(host: &mut dyn ServerHost, player: &PlayerView, stacks: Vec<ItemStack>) {
    let left = give_to_owner(host, player.uuid, stacks);
    if left.is_empty() {
        return;
    }
    let lost = drop_stacks(host, &player.dimension, player.position, left);
    if !lost.is_empty() {
        debug(host, &format!("could neither give nor drop {} stacks: {:?}", lost.len(), lost.iter().map(|s| &s.item).collect::<Vec<_>>()));
    }
}

/// A gone doll's item, for its owner: it carries the doll's inventory as a shulker box does.
fn belongings(k: &Known) -> Vec<ItemStack> {
    let mut item = doll_item(k.doll, &k.items);
    // Its baubles ride in the item's container from slot `BAUBLES_IN_ITEM`, past every inventory.
    let worn: Vec<(u8, ItemStack)> =
        k.baubles.iter().enumerate().filter_map(|(i, s)| Some(((BAUBLES_IN_ITEM + i) as u8, s.clone()?))).collect();
    if !worn.is_empty() {
        let data = item.extra.get_or_insert_with(|| Box::new(StackData::default()));
        data.container.extend(worn);
    }
    // Its extension parts ride in one stack's own container: there is no room for nine more slots.
    let parts: Vec<(u8, ItemStack)> =
        k.extensions.iter().enumerate().filter_map(|(i, s)| Some((i as u8, s.clone()?))).collect();
    if !parts.is_empty() {
        let mut holder = ItemStack::new("minecraft:paper", 1);
        holder.extra = Some(Box::new(StackData { container: parts, ..StackData::default() }));
        let data = item.extra.get_or_insert_with(|| Box::new(StackData::default()));
        data.container.push((EXTENSIONS_IN_ITEM, holder));
    }
    if k.favour > 0 {
        let data = item.extra.get_or_insert_with(|| Box::new(StackData::default()));
        data.container.push((FAVOUR_IN_ITEM, favour_marker(k.favour, k.form_level)));
    }
    if k.tag != 0 {
        let mut marker = ItemStack::new("minecraft:paper", 1);
        marker.extra = Some(Box::new(StackData { custom_name: Some(Tag::String(format!("id:{:x}", k.tag).as_str().into())), ..StackData::default() }));
        let data = item.extra.get_or_insert_with(|| Box::new(StackData::default()));
        data.container.push((TAG_IN_ITEM, marker));
    }
    if !k.nickname.is_empty() && nameable(k.doll) {
        let mut marker = ItemStack::new("minecraft:paper", 1);
        marker.extra = Some(Box::new(StackData {
            custom_name: Some(Tag::String(format!("name:{}", k.nickname).as_str().into())),
            ..StackData::default()
        }));
        let data = item.extra.get_or_insert_with(|| Box::new(StackData::default()));
        data.container.push((NAME_IN_ITEM, marker));
        data.custom_name = Some(Tag::String(titled(k.doll.name, &k.nickname).as_str().into()));
    }
    if let Some(holder) = filter_holder(&k.filter, k.whitelist) {
        let data = item.extra.get_or_insert_with(|| Box::new(StackData::default()));
        data.container.push((FILTER_IN_ITEM, holder));
    }
    let trades = joon::trades_to_item(&k.trades);
    if !trades.is_empty() {
        let data = item.extra.get_or_insert_with(|| Box::new(StackData::default()));
        data.container.extend(trades);
    }
    vec![item]
}

/// Where a doll item keeps its doll's favour, in its container: a named marker past its baubles.
const FAVOUR_IN_ITEM: u8 = 250;
const TAG_IN_ITEM: u8 = 252;

fn tag_in(stack: &ItemStack) -> Option<u64> {
    stack.container().iter().find(|(i, _)| *i == TAG_IN_ITEM).and_then(|(_, s)| match s.extra.as_deref()?.custom_name.as_ref()? {
        Tag::String(n) => u64::from_str_radix(n.to_string_lossy().strip_prefix("id:")?, 16).ok().filter(|t| *t != 0),
        _ => None,
    })
}

/// Where a doll item keeps its doll's void filter: one stack holding its cells in its own
/// container, its count 2 for a whitelist (1 for a blacklist).
const FILTER_IN_ITEM: u8 = 248;

/// The stack that keeps a void filter in a doll item; None for an empty blacklist, the default.
fn filter_holder(filter: &[Option<ItemStack>], whitelist: bool) -> Option<ItemStack> {
    let cells: Vec<(u8, ItemStack)> =
        filter.iter().enumerate().filter_map(|(i, s)| Some((u8::try_from(i).ok()?, s.clone()?))).collect();
    if cells.is_empty() && !whitelist {
        return None;
    }
    let mut holder = ItemStack::new("minecraft:paper", if whitelist { 2 } else { 1 });
    holder.extra = Some(Box::new(StackData { container: cells, ..StackData::default() }));
    Some(holder)
}

/// The void filter a doll item carries, and whether it is a whitelist.
fn filter_in(stack: &ItemStack) -> (Vec<Option<ItemStack>>, bool) {
    let mut filter = vec![None; filter::CELLS];
    let mut whitelist = false;
    for (_, holder) in stack.container().iter().filter(|(i, _)| *i == FILTER_IN_ITEM) {
        whitelist = holder.count >= 2;
        for (i, s) in holder.container() {
            if let Some(cell) = filter.get_mut(usize::from(*i)) {
                *cell = Some(s.clone());
            }
        }
    }
    (filter, whitelist)
}

fn favour_marker(favour: u32, form_level: u32) -> ItemStack {
    let mut s = ItemStack::new("minecraft:paper", 1);
    s.extra = Some(Box::new(StackData {
        custom_name: Some(Tag::String(format!("favour:{favour}:{form_level}").as_str().into())),
        ..StackData::default()
    }));
    s
}

/// The favour points and form level a doll item carries.
fn favour_in(stack: &ItemStack) -> (u32, u32) {
    for (i, s) in stack.container() {
        if *i != FAVOUR_IN_ITEM {
            continue;
        }
        if let Some(Tag::String(name)) = s.extra.as_deref().and_then(|d| d.custom_name.as_ref()) {
            let name = name.to_string_lossy();
            let mut parts = name.strip_prefix("favour:").unwrap_or("").split(':');
            let favour = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
            let form = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
            return (favour, form);
        }
    }
    (0, 0)
}

// ---- Favour ----

/// Each doll's favour as its name tag shows it: level, points into it, points it takes. Written by
/// the server's tick and read by the client's (single player shares the process).
/// With them, its health and max health, rounded up and to the nearest.
static FAVOUR_SHOWN: LazyLock<Mutex<HashMap<u32, Shown>>> = LazyLock::new(Default::default);

/// A doll's level, points into it, points it takes, health and max health.
type Shown = (u32, u32, u32, u32, u32);

/// The most letters a doll's name keeps.
pub(crate) const NICKNAME_MAX: usize = 32;

/// Whether `doll` takes a name: the small dolls (the base model's) and the Goliaths, not the
/// character dolls.
pub(crate) fn nameable(doll: &Doll) -> bool {
    matches!(doll.look, model::Look::Base) || doll.name == goals::GOLIATH || doll.name == goals::NETHERITE_GOLIATH
}

/// A name as kept: trimmed, without quotes, no longer than `NICKNAME_MAX`.
fn clean_nickname(name: &str) -> String {
    name.trim().trim_matches('"').trim().chars().filter(|c| !c.is_control()).take(NICKNAME_MAX).collect()
}

/// A doll's title: its kind, and its name after it in quotes when it has one: `Shanghai Doll "Bob"`.
pub(crate) fn titled(kind: &str, nickname: &str) -> String {
    if nickname.is_empty() { kind.to_owned() } else { format!("{kind} \"{nickname}\"") }
}

/// The text a name tag was renamed to in an anvil; None for a plain one.
fn tag_text(stack: &ItemStack) -> Option<String> {
    let text = match stack.extra.as_deref()?.custom_name.as_ref()? {
        Tag::String(s) => s.to_string_lossy().to_string(),
        Tag::Compound(c) => match c.get(&"text".into()) {
            Some(Tag::String(s)) => s.to_string_lossy().to_string(),
            _ => return None,
        },
        _ => return None,
    };
    let name = clean_nickname(&text);
    (!name.is_empty()).then_some(name)
}

/// Where a doll item keeps its doll's name, in its container: a named marker.
const NAME_IN_ITEM: u8 = 249;

/// The name a doll item carries: its marker's, else (for a doll item renamed in an anvil) the
/// item's own name, past its title if it starts with it. "" for none, or a doll that takes none.
fn name_in(doll: &Doll, stack: &ItemStack) -> String {
    if !nameable(doll) {
        return String::new();
    }
    for (i, s) in stack.container() {
        if *i == NAME_IN_ITEM
            && let Some(Tag::String(n)) = s.extra.as_deref().and_then(|d| d.custom_name.as_ref())
        {
            return clean_nickname(n.to_string_lossy().strip_prefix("name:").unwrap_or(""));
        }
    }
    match tag_text(stack) {
        Some(n) if n == doll.name => String::new(),
        Some(n) => clean_nickname(n.strip_prefix(doll.name).unwrap_or(&n)),
        None => String::new(),
    }
}

/// Its name with its favour level and a bar of how far it is into the next: "Shanghai Doll  Lv 2
/// ■■■■□□□□□□ 41%".
fn favour_tag(name: &str, level: u32, into: u32, need: u32) -> String {
    let fraction = if need == 0 { 0.0 } else { f64::from(into) / f64::from(need) };
    let filled = ((fraction * 10.0).floor() as usize).min(10);
    let bar: String = "■".repeat(filled) + &"□".repeat(10 - filled);
    format!("{name}  Lv {level} {bar} {}%", (fraction * 100.0).floor() as u32)
}

/// Its health after its love meter, "  HP 41/72"; nothing when its max health isn't known.
fn health_tag(health: u32, max: u32) -> String {
    if max == 0 { String::new() } else { format!("  HP {}/{max}", health.min(max)) }
}

/// Points to reach level 1; each level after takes three quarters more than the one before.
const FAVOUR_FIRST: f64 = 100.0;
const FAVOUR_GROWTH: f64 = 1.75;
/// What one Point item is worth.
const POINT_FAVOUR: u32 = 15;
/// A Max Doll Point (Touhou Items) is four Point items in one, and worth all four.
const MAX_POINT_FAVOUR: u32 = POINT_FAVOUR * 4;
/// What Russia and Moscow earn for each stack they pick up, and for each quarter hour they follow
/// the doll they're bound to.
const RUSSIA_FAVOUR: u32 = 3;
const FOLLOW_FAVOUR_SECONDS: u32 = 15 * 60;

/// Whether `bauble` turns away harm of `damage_type` (Touhou Little Maid's `onInjured`): from the
/// doll wearing it, and from its owner while it rides on their head.
fn bauble_guards(bauble: &str, damage_type: &str) -> bool {
    let ty = damage_type.strip_prefix("minecraft:").unwrap_or(damage_type);
    let projectile = matches!(
        ty,
        "arrow" | "trident" | "mob_projectile" | "fireball" | "unattributed_fireball" | "wither_skull" | "thrown" | "spit" | "wind_charge" | "fireworks"
    );
    match bauble {
        FIRE_BAUBLE | FIRE_CHIP => {
            matches!(ty, "in_fire" | "on_fire" | "lava" | "hot_floor" | "campfire" | "fireball" | "unattributed_fireball")
        }
        "alice_dolls:explosion_protect_bauble" => matches!(ty, "explosion" | "player_explosion" | "fireworks" | "bad_respawn_point"),
        "alice_dolls:projectile_protect_bauble" => projectile,
        "alice_dolls:magic_protect_bauble" => matches!(ty, "magic" | "indirect_magic" | "wither" | "dragon_breath" | "sonic_boom"),
        "alice_dolls:fall_protect_bauble" => matches!(ty, "fall" | "stalagmite"),
        // NimbleFabricBauble: a shot it dodges by teleporting.
        "alice_dolls:nimble_fabric" => projectile,
        _ => false,
    }
}

/// What the dolls with a Fire Chip set alight, for the end of the tick, and the blows each has struck.
static BURN: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static BLOWS: LazyLock<Mutex<HashMap<u32, u8>>> = LazyLock::new(Default::default);
/// Four seconds alight, as a level of Fire Aspect.
const BURN_TICKS: i32 = 80;

fn third_blow(struck: &mut u8) -> bool {
    *struck = (*struck + 1) % 3;
    *struck == 0
}

/// Each doll riding on a head: the entity id of the player it sits on, for the damage hook, which
/// only knows entity ids, and the tick (`worn::TICKS`) the doll was last seen there. A doll that is
/// gone (put on its owner's back, killed or unloaded) stops being seen, so its baubles stop guarding
/// the player within a few ticks.
static HEAD_RIDERS: LazyLock<Mutex<HashMap<u32, (i32, u32)>>> = LazyLock::new(Default::default);
/// How many ticks a head rider's baubles keep guarding after its doll was last seen.
const RIDER_FRESH: u32 = 10;

/// Whether a head rider last seen at tick `seen` still counts at tick `now`.
fn rider_fresh(now: u32, seen: u32) -> bool {
    now.wrapping_sub(seen) <= RIDER_FRESH
}
static RIDER_CHECK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn cooked(item: &str) -> Option<&'static str> {
    let short = item.strip_prefix("minecraft:")?;
    Some(match short {
        "beef" => "minecraft:cooked_beef",
        "porkchop" => "minecraft:cooked_porkchop",
        "chicken" => "minecraft:cooked_chicken",
        "mutton" => "minecraft:cooked_mutton",
        "rabbit" => "minecraft:cooked_rabbit",
        "cod" => "minecraft:cooked_cod",
        "salmon" => "minecraft:cooked_salmon",
        "potato" => "minecraft:baked_potato",
        "kelp" => "minecraft:dried_kelp",
        "chorus_fruit" => "minecraft:popped_chorus_fruit",
        "iron_ore" | "deepslate_iron_ore" | "raw_iron" => "minecraft:iron_ingot",
        "gold_ore" | "deepslate_gold_ore" | "nether_gold_ore" | "raw_gold" => "minecraft:gold_ingot",
        "copper_ore" | "deepslate_copper_ore" | "raw_copper" => "minecraft:copper_ingot",
        "coal_ore" | "deepslate_coal_ore" => "minecraft:coal",
        "diamond_ore" | "deepslate_diamond_ore" => "minecraft:diamond",
        "emerald_ore" | "deepslate_emerald_ore" => "minecraft:emerald",
        "lapis_ore" | "deepslate_lapis_ore" => "minecraft:lapis_lazuli",
        "redstone_ore" | "deepslate_redstone_ore" => "minecraft:redstone",
        "nether_quartz_ore" => "minecraft:quartz",
        "ancient_debris" => "minecraft:netherite_scrap",
        "sand" | "red_sand" => "minecraft:glass",
        "cobblestone" => "minecraft:stone",
        "stone" => "minecraft:smooth_stone",
        "cobbled_deepslate" => "minecraft:deepslate",
        "stone_bricks" => "minecraft:cracked_stone_bricks",
        "deepslate_bricks" => "minecraft:cracked_deepslate_bricks",
        "deepslate_tiles" => "minecraft:cracked_deepslate_tiles",
        "nether_bricks" => "minecraft:cracked_nether_bricks",
        "polished_blackstone_bricks" => "minecraft:cracked_polished_blackstone_bricks",
        "sandstone" => "minecraft:smooth_sandstone",
        "red_sandstone" => "minecraft:smooth_red_sandstone",
        "quartz_block" => "minecraft:smooth_quartz",
        "basalt" => "minecraft:smooth_basalt",
        "clay_ball" => "minecraft:brick",
        "clay" => "minecraft:terracotta",
        "netherrack" => "minecraft:nether_brick",
        "cactus" => "minecraft:green_dye",
        "sea_pickle" => "minecraft:lime_dye",
        "wet_sponge" => "minecraft:sponge",
        "chorus_flower" => "minecraft:popped_chorus_fruit",
        "resin_clump" => "minecraft:resin_brick",
        s if s.ends_with("_log") || s.ends_with("_wood") || s.ends_with("_stem") || s.ends_with("_hyphae") => {
            "minecraft:charcoal"
        }
        s if s.ends_with("_terracotta") && !s.ends_with("glazed_terracotta") && s != "terracotta" => {
            return glazed(s);
        }
        _ => return None,
    })
}

/// A coloured terracotta's glazed kind.
fn glazed(short: &str) -> Option<&'static str> {
    const COLOURS: [&str; 16] = [
        "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple",
        "blue", "brown", "green", "red", "black",
    ];
    const GLAZED: [&str; 16] = [
        "minecraft:white_glazed_terracotta", "minecraft:orange_glazed_terracotta", "minecraft:magenta_glazed_terracotta",
        "minecraft:light_blue_glazed_terracotta", "minecraft:yellow_glazed_terracotta", "minecraft:lime_glazed_terracotta",
        "minecraft:pink_glazed_terracotta", "minecraft:gray_glazed_terracotta", "minecraft:light_gray_glazed_terracotta",
        "minecraft:cyan_glazed_terracotta", "minecraft:purple_glazed_terracotta", "minecraft:blue_glazed_terracotta",
        "minecraft:brown_glazed_terracotta", "minecraft:green_glazed_terracotta", "minecraft:red_glazed_terracotta",
        "minecraft:black_glazed_terracotta",
    ];
    let colour = short.strip_suffix("_terracotta")?;
    COLOURS.iter().position(|c| *c == colour).map(|i| GLAZED[i])
}

/// Within this of the camera, a doll riding on a head is not drawn (first person); in third person
/// the camera is further off and it is.
const RIDE_HIDE_RANGE: f64 = 1.5;

/// What one of `stack` smelts into: the game's furnace recipe for it, else the original's list.
fn smelted(host: &mut dyn ServerHost, id: u32, stack: &ItemStack) -> Option<ItemStack> {
    let mut one = stack.clone();
    one.count = 1;
    let found = one.to_game(host).and_then(|one| {
        let level = host.entity(id)?.level(host)?;
        let smelting = mod_api::Identifier::parse("minecraft:smelting").ok()?;
        let recipe = level.recipe_for(host, &smelting, &mod_api::RecipeInput::Single(one)).ok()??;
        ItemStack::from_game(host, &recipe.output)
    });
    found.or_else(|| stack.extra.is_none().then(|| cooked(&stack.item)).flatten().map(|out| ItemStack::new(out, 1)))
}

const COOK_TICKS: u32 = 200;
static COOK_TICKS_LEFT: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);

fn cook(host: &mut dyn ServerHost, id: u32) {
    let due = COOK_TICKS_LEFT.lock().is_ok_and(|mut t| {
        let n = t.entry(id).or_default();
        *n = (*n + 1) % COOK_TICKS;
        *n == 0
    });
    if !due {
        return;
    }
    let holder = Holder::Entity(id);
    let mut data = DOLL.get(host, holder).unwrap_or_default();
    // Open, what she carries is the screen's: she smelts on, and the screen shows it.
    let open = goals::chest_open() == Some(id);
    let mut items = if open { data.items.clone() } else { goals::inventory(id).unwrap_or_else(|| data.items.clone()) };
    if items.len() < GUIGNOL_SLOTS {
        if open {
            return;
        }
        grow_items(&mut items, GUIGNOL_SLOTS);
    }
    let n = items.len();
    // The first thing she can smelt whose result has room in the output row.
    let mut found = None;
    for i in (0..goals::shield_slot(n)).filter(|i| !GUIGNOL_OUT.contains(i)) {
        let Some(s) = items[i].as_ref().filter(|s| s.count > 0) else { continue };
        let Some(out) = smelted(host, id, s) else { continue };
        let max = cook_stack(host, &data, &out.item);
        if room_for(&items[GUIGNOL_OUT], &out, max) >= out.count {
            found = Some((i, out, max));
            break;
        }
    }
    let Some((slot, out, max)) = found else { return };
    if let Some(s) = items[slot].as_mut() {
        s.count -= 1;
        if s.count == 0 {
            items[slot] = None;
        }
    }
    store_some(&mut items[GUIGNOL_OUT], &out, max);
    data.items = items;
    goals::put_inventory(id, data.items.clone());
    if let Some(doll) = doll_of(host, id) {
        remember(id, doll, &data);
    }
    if let Some(at) = host.entity(id).and_then(|e| e.position(host)) {
        doll_sound(host, id, "minecraft:block.furnace.fire_crackle", at, 0.5, 1.0);
    }
    let _ = DOLL.set(host, holder, data);
}

/// How many of `item` a slot of Grand Guignol's holds.
fn cook_stack(host: &dyn Host, data: &DollData, item: &str) -> u32 {
    slot_max(host, goals::GRAND_GUIGNOL, data, item)
}

/// The head a mob of `kind` leaves when a doll kills it: only the mobs that have one in the game.
fn mob_head(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "minecraft:zombie" => "minecraft:zombie_head",
        "minecraft:skeleton" => "minecraft:skeleton_skull",
        "minecraft:creeper" => "minecraft:creeper_head",
        "minecraft:wither_skeleton" => "minecraft:wither_skeleton_skull",
        "minecraft:piglin" => "minecraft:piglin_head",
        "minecraft:ender_dragon" => "minecraft:dragon_head",
        _ => return None,
    })
}

/// The favour each Touhou point or power item is worth to a doll.
fn point_favour(item: &str) -> Option<u32> {
    Some(match item.strip_prefix("thkaguyamod:")? {
        "point_item" => POINT_FAVOUR,
        "max_doll_point" => MAX_POINT_FAVOUR,
        "small_power_item" => 3,
        "star_item" | "faith_item" | "cherry_item" => 8,
        "ufo_red" | "ufo_blue" | "ufo_green" => 10,
        "big_power_item" => 15,
        "full_power_item" => 40,
        _ => return None,
    })
}
/// How many levels a Horai or Goliath takes to grow into its next form.
const LEVELS_PER_FORM: u32 = 3;

/// The points the step from `level` to `level + 1` takes.
fn favour_step(level: u32) -> u32 {
    (FAVOUR_FIRST * FAVOUR_GROWTH.powi(level.min(60) as i32)).round().min(u32::MAX as f64) as u32
}

/// The level `favour` points make, the points into it, and the points the next one takes.
fn favour_level(favour: u32) -> (u32, u32, u32) {
    let (mut level, mut left) = (0, favour);
    loop {
        let step = favour_step(level);
        if left < step {
            return (level, left, step);
        }
        left -= step;
        level += 1;
    }
}

/// The points that make `level`.
pub(crate) fn favour_for(level: u32) -> u32 {
    (0..level).fold(0, |all: u32, l| all.saturating_add(favour_step(l)))
}

pub(crate) const PACIFIER_ITEM: &str = goals::PACIFIER;
/// Its flat picture, drawn on a doll's mouth.
pub(crate) const PACIFIER_SPRITE: &str = "alice_dolls:entity/pacifier";

/// The forms a doll grew out of, the latest first: the ones her Pacifier lets her take.
pub(crate) fn earlier_forms(name: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut now = name;
    while let Some(before) = DOLLS.iter().map(|d| d.name).find(|n| next_form(n) == Some(now)) {
        out.push(before);
        now = before;
    }
    out
}

pub(crate) fn wears_pacifier(data: &DollData) -> bool {
    data.baubles.iter().flatten().any(|s| s.item == goals::PACIFIER)
}

/// The earlier form she has taken, while she wears the Pacifier.
pub(crate) fn pacified_form(name: &str, data: &DollData) -> Option<&'static str> {
    if !wears_pacifier(data) || data.form.is_empty() {
        return None;
    }
    earlier_forms(name).into_iter().find(|f| *f == data.form)
}

/// Whether the pacifier is drawn on a doll that looks like `shown`: not on Eirin, Yukari or a Goliath.
pub(crate) fn pacifier_drawn(shown: &str) -> bool {
    !matches!(shown, goals::EIRIN | goals::YUKARI | goals::GOLIATH | goals::NETHERITE_GOLIATH)
}

/// Each doll in a Pacifier, as the server has it: the form she looks like and whether it is drawn.
static LOOKS_SHOWN: LazyLock<Mutex<HashMap<u32, (u8, bool)>>> = LazyLock::new(Default::default);

fn looks_shown(id: u32) -> Option<(u8, bool)> {
    with_fx(|fx, _| fx.looks.iter().find(|l| l.0 == id).map(|l| (l.1, l.2)))
        .flatten()
        .or_else(|| LOOKS_SHOWN.lock().ok().and_then(|s| s.get(&id).copied()))
}

/// The form `back` steps before `name`, if she has one.
fn form_back(name: &str, back: u8) -> Option<&'static str> {
    (back > 0).then(|| earlier_forms(name).get(usize::from(back) - 1).copied()).flatten()
}

pub(crate) fn pacifier_on(id: u32) -> bool {
    if id == u32::MAX {
        return WORN_PACIFIER_NOW.load(std::sync::atomic::Ordering::Relaxed);
    }
    looks_shown(id).is_some_and(|l| l.1)
}

/// Put after a worn doll's item id when she wears the Pacifier, for clients to draw it on her back.
pub(crate) const WORN_PACIFIED: &str = "#pacifier";
/// Whether the worn doll being drawn now wears it (drawn with no entity of her own).
pub(crate) static WORN_PACIFIER_NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static CLIENT_WORN_PACIFIED: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Default::default);

/// The form a doll grows into, if it has one.
fn next_form(name: &str) -> Option<&'static str> {
    match name {
        goals::HORAI => Some(goals::DIAMOND_HORAI),
        goals::DIAMOND_HORAI => Some(goals::NETHERITE_HORAI),
        goals::SHANGHAI => Some(goals::GOLIATH),
        goals::GOLIATH => Some(goals::NETHERITE_GOLIATH),
        goals::RUSSIA => Some(goals::MOSCOW),
        _ => None,
    }
}

/// `doll`'s item with `items` inside it, slot by slot (`minecraft:container`, a shulker box's).
fn doll_item(doll: &Doll, items: &[Option<ItemStack>]) -> ItemStack {
    let mut stack = ItemStack::new(doll.item, 1);
    let container: Vec<(u8, ItemStack)> = split_big(items)
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((u8::try_from(i).ok()?, s.clone()?)))
        .collect();
    if !container.is_empty() {
        stack.extra = Some(Box::new(StackData { container, ..StackData::default() }));
    }
    stack
}

/// What a doll item carries, as `slots` slots: a stack in a slot past them takes the first empty one,
/// and is lost only when none is.
/// Where a doll item keeps its doll's baubles, in its container.
const BAUBLES_IN_ITEM: usize = 200;

/// The baubles a doll item carries.
pub(crate) fn baubles_in(stack: &ItemStack) -> Vec<Option<ItemStack>> {
    let mut b = vec![None; goals::BAUBLE_SLOTS];
    for (i, s) in stack.container() {
        if let Some(slot) = usize::from(*i).checked_sub(BAUBLES_IN_ITEM).and_then(|j| b.get_mut(j)) {
            *slot = Some(s.clone());
        }
    }
    b
}

/// Where a doll item keeps its doll's extension parts: past Joon's trades, short of the favour.
const EXTENSIONS_IN_ITEM: u8 = 247;

/// The extension parts a doll item carries.
pub(crate) fn extensions_in(stack: &ItemStack) -> Vec<Option<ItemStack>> {
    let mut parts = vec![None; remote::SLOTS];
    for (_, holder) in stack.container().iter().filter(|(i, _)| *i == EXTENSIONS_IN_ITEM) {
        for (i, s) in holder.container() {
            if let Some(slot) = parts.get_mut(usize::from(*i)) {
                *slot = Some(s.clone());
            }
        }
    }
    parts
}

fn items_in(stack: &ItemStack, slots: usize) -> Vec<Option<ItemStack>> {
    let mut raw = vec![None; BAUBLES_IN_ITEM];
    for (i, s) in stack.container() {
        if usize::from(*i) < BAUBLES_IN_ITEM {
            raw[usize::from(*i)] = Some(s.clone());
        }
    }
    let mut items = merge_big(raw);
    let over: Vec<ItemStack> =
        if items.len() > slots { items.split_off(slots).into_iter().flatten().collect() } else { Vec::new() };
    items.resize(slots, None);
    for s in over {
        if let Some(slot) = items.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(s);
        }
    }
    items
}

/// Item NBT keeps a count only up to 99: a bigger stack (a Moscow doll's) is saved as 99 in its slot
/// and the rest in 99s from `EXTRA_SLOT` on, past every doll's slots, and put together when read.
const EXTRA_SLOT: usize = 64;

fn split_big(items: &[Option<ItemStack>]) -> Vec<Option<ItemStack>> {
    let mut out: Vec<Option<ItemStack>> = items
        .iter()
        .map(|s| {
            s.clone().map(|mut s| {
                s.count = s.count.min(99);
                s
            })
        })
        .collect();
    let mut extra = Vec::new();
    for s in items.iter().flatten() {
        let mut left = s.count.saturating_sub(99);
        while left > 0 {
            let mut e = s.clone();
            e.count = left.min(99);
            left -= e.count;
            extra.push(Some(e));
        }
    }
    if !extra.is_empty() {
        out.resize(EXTRA_SLOT.max(out.len()), None);
        out.extend(extra);
        // Each big stack's own count, so it comes back to its own slot: the 99s past the slots
        // only say how many there were of an item, not whose they were.
        let counts: Vec<String> =
            items.iter().enumerate().filter_map(|(i, s)| s.as_ref().filter(|s| s.count > 99).map(|s| format!("{i}={}", s.count))).collect();
        out.resize(COUNTS_SLOT, None);
        out.push(Some(counts_marker(&counts.join(","))));
    }
    out.truncate(256);
    out
}

/// Where a doll's saved inventory keeps the counts of its stacks over 99: past every 99 of them,
/// short of a doll item's baubles.
const COUNTS_SLOT: usize = BAUBLES_IN_ITEM - 1;

fn counts_marker(counts: &str) -> ItemStack {
    let mut s = ItemStack::new("minecraft:paper", 1);
    s.extra = Some(Box::new(StackData {
        custom_name: Some(Tag::String(format!("counts:{counts}").as_str().into())),
        ..StackData::default()
    }));
    s
}

/// The counts a counts marker carries, by slot.
fn counts_in(stack: &ItemStack) -> Option<Vec<(usize, u32)>> {
    let Some(Tag::String(name)) = stack.extra.as_deref().and_then(|d| d.custom_name.as_ref()) else { return None };
    let name = name.to_string_lossy();
    let list = name.strip_prefix("counts:")?;
    Some(
        list.split(',')
            .filter_map(|p| {
                let (i, c) = p.split_once('=')?;
                Some((i.parse().ok()?, c.parse().ok()?))
            })
            .collect(),
    )
}

fn merge_big(mut items: Vec<Option<ItemStack>>) -> Vec<Option<ItemStack>> {
    // Saved with each big stack's count: those, and the 99s past the slots are not needed.
    if let Some(counts) = items.get(COUNTS_SLOT).and_then(Option::as_ref).and_then(counts_in) {
        items.truncate(EXTRA_SLOT);
        for (i, c) in counts {
            if let Some(Some(s)) = items.get_mut(i) {
                s.count = c;
            }
        }
        while items.len() > INVENTORY && items.last().is_some_and(Option::is_none) {
            items.pop();
        }
        return items;
    }
    let extra: Vec<ItemStack> =
        if items.len() > EXTRA_SLOT { items.split_off(EXTRA_SLOT).into_iter().flatten().collect() } else { Vec::new() };
    for e in extra {
        if let Some(s) = items.iter_mut().flatten().find(|s| same_kind(s, &e)) {
            s.count += e.count;
        } else if let Some(slot) = items.iter_mut().find(|s| s.is_none()) {
            *slot = Some(e);
        }
    }
    while items.len() > INVENTORY && items.last().is_some_and(Option::is_none) {
        items.pop();
    }
    items
}

/// Consume the original game stack from the acting hand. Re-encoding it
/// through the doll's inventory view can drop components and break equality.
fn take_placed(
    host: &mut dyn ServerHost,
    player: u128,
    hand: mod_api::Hand,
    expected: &mod_api::ItemStack,
) -> bool {
    use mod_api::{HostTransaction, ItemPlace, ItemResource};
    let resource = ItemResource::of(expected);
    let place = ItemPlace::PlayerHand { player, hand };
    let id = expected.item().id(host);
    if place.stack(host).is_some_and(|c| c.same_item(expected) && c.same_components(expected))
        && let Some(taken) = take_one_creative(host, player, hand, &id)
    {
        return taken;
    }
    host.transaction(|host, tx| {
        let current = place.stack(host).ok_or(())?;
        if current.same_item(expected)
            && current.same_components(expected)
            && place.extract(host, tx, &resource, 1) == 1
        {
            Ok(())
        } else {
            Err(())
        }
    }).is_ok()
}

/// Doll items placed by creative players, to take from their hand on the next tick.
static CREATIVE_TAKE: Mutex<Vec<(u128, mod_api::Hand, String, u32)>> = Mutex::new(Vec::new());

/// A creative player's own client puts a placed doll back in their hand: refused for a while.
static CREATIVE_PLACED: LazyLock<Mutex<HashMap<u128, (String, std::time::Instant)>>> =
    LazyLock::new(Default::default);
const CREATIVE_REFUSE: std::time::Duration = std::time::Duration::from_secs(2);

fn refuses_creative_slot(player: u128, slot: i32, item: &str, count: i32) -> bool {
    if !(36..=45).contains(&slot) || count <= 0 {
        return false;
    }
    let Ok(mut placed) = CREATIVE_PLACED.lock() else { return false };
    placed.retain(|_, (_, at)| at.elapsed() < CREATIVE_REFUSE);
    placed.get(&player).is_some_and(|(placed, _)| placed == item)
}

/// A creative player's hand gives nothing to an extract (the engine's infinite materials), so one is
/// taken from it by writing the hand directly.
fn take_one_creative(host: &mut dyn ServerHost, player: u128, hand: mod_api::Hand, item: &str) -> Option<bool> {
    let p = host.player(player)?;
    if p.is_creative(host) != Some(true) {
        return None;
    }
    let living = host.living(p.entity())?;
    let place = mod_api::ItemPlace::PlayerHand { player, hand };
    let Some(current) = place.stack(host) else { return Some(false) };
    if current.item().id(host) != item || current.count() == 0 {
        return Some(false);
    }
    let left = current.shrink(1);
    Some(living.set_hand_item(host, hand, left).unwrap_or(false))
}

/// Takes one `item` from a player's hand, whatever else the stack carries.
fn take_one_of(host: &mut dyn ServerHost, player: u128, hand: mod_api::Hand, item: &str) -> bool {
    use mod_api::{HostTransaction, ItemPlace, ItemResource};
    if let Some(taken) = take_one_creative(host, player, hand, item) {
        return taken;
    }
    let place = ItemPlace::PlayerHand { player, hand };
    host.transaction(|host, tx| {
        let current = place.stack(host).ok_or(())?;
        if current.item().id(host) != item {
            return Err(());
        }
        let resource = ItemResource::of(&current);
        if place.extract(host, tx, &resource, 1) == 1 { Ok(()) } else { Err(()) }
    })
    .is_ok()
}

/// `minecraft:iron_ingot` as "Iron Ingot", for a doll item's tooltip.
fn item_label(item: &str) -> String {
    let path = item.rsplit(':').next().unwrap_or(item);
    path.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// How many of a doll item's stacks its tooltip lists, as a shulker box's lists five.
const TOOLTIP_STACKS: usize = 5;

/// A line in `alice_dolls-debug.log` in the game folder: what happened when a doll item was used,
/// to find out why some will not place.
fn debug(host: &(impl Host + ?Sized), line: &str) {
    use std::io::Write;
    let path = host.instance_dir().join("alice_dolls-debug.log");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let _ = writeln!(file, "{secs} {line}");
    }
}

/// Mobs already written to the debug log, so each shows once a session.
static RENDER_SEEN: LazyLock<Mutex<std::collections::HashSet<u32>>> = LazyLock::new(Default::default);
static TICK_SEEN: LazyLock<Mutex<std::collections::HashSet<u32>>> = LazyLock::new(Default::default);

fn first_time(seen: &Mutex<std::collections::HashSet<u32>>, id: u32) -> bool {
    seen.lock().is_ok_and(|mut seen| seen.insert(id))
}

/// The data a doll is summoned with.
fn doll_nbt(doll: &Doll) -> Compound {
    let max_health: Compound = [
        ("id".into(), Tag::String("minecraft:max_health".into())),
        ("base".into(), Tag::Double(f64::from(health_of(doll)).to_bits())),
    ]
    .into();
    [
        ("CustomName".into(), Tag::String(doll.name.into())),
        ("Silent".into(), Tag::Byte(1)),
        ("PersistenceRequired".into(), Tag::Byte(1)),
        ("Health".into(), Tag::Float(health_of(doll).to_bits())),
        ("attributes".into(), Tag::List(vec![Tag::Compound(max_health)])),
    ]
    .into()
}

// ---- Inventories ----

/// The doll inventory each player has open: the doll, and the menu's window id.
static OPEN: LazyLock<Mutex<HashMap<u128, (u32, i32)>>> = LazyLock::new(Default::default);

/// Moscow's screens: her shown slots holding more than an item's stack, for each viewer's client to
/// draw the real counts.
fn count_big(host: &mut dyn ServerHost) {
    let viewers: Vec<u128> = MENU_VIEWS.lock().map(|v| v.keys().copied().collect()).unwrap_or_default();
    for player in viewers {
        let Some((doll, _)) = OPEN.lock().ok().and_then(|o| o.get(&player).copied()) else { continue };
        let Some((offset, view)) = GRID_OPEN.lock().ok().and_then(|g| g.get(&player).copied()) else { continue };
        let Some(name) = doll_of(host, doll).map(|d| d.name) else { continue };
        let Ok(data) = DOLL.get(host, Holder::Entity(doll)) else { continue };
        let deep = stack_limit(name, &data).is_some();
        let h: &dyn Host = host;
        let big: Vec<(u16, String, u32)> = (0..view)
            .filter_map(|i| {
                let s = data.items.get(offset + i)?.as_ref()?;
                (s.count > max_stack_size(h, &s.item).unwrap_or(64)).then(|| (i as u16, s.item.clone(), s.count))
            })
            .collect();
        if let Ok(mut views) = MENU_VIEWS.lock()
            && let Some(v) = views.get_mut(&player)
            && v.title != doll_menu::ENDER_TITLE
        {
            v.big = big;
            v.deep = deep;
        }
    }
}

/// A count as the slot shows it: up to 999 in full, then in thousands.
fn short_count(count: u32) -> String {
    match count {
        0..=999 => count.to_string(),
        _ => format!("{}k", count / 1000),
    }
}

fn same_kind(a: &ItemStack, b: &ItemStack) -> bool {
    // Empty extra data is none: a stack that has been through a menu may carry it.
    fn data(s: &ItemStack) -> Option<&StackData> {
        s.extra.as_deref().filter(|d| **d != StackData::default())
    }
    a.item == b.item && a.damage == b.damage && data(a) == data(b)
}

/// How many of `stack` would fit into `items`.
fn room_for(items: &[Option<ItemStack>], stack: &ItemStack, max: u32) -> u32 {
    items
        .iter()
        .map(|slot| match slot {
            None => max,
            Some(s) if same_kind(s, stack) => max.saturating_sub(s.count),
            Some(_) => 0,
        })
        .sum()
}

/// Puts as much of `stack` into `items` as fits: how many are left over.
fn store_some(items: &mut [Option<ItemStack>], stack: &ItemStack, max: u32) -> u32 {
    let mut left = stack.count;
    for slot in items.iter_mut().filter(|s| s.is_some()) {
        if let Some(s) = slot
            && same_kind(s, stack)
        {
            let add = left.min(max.saturating_sub(s.count));
            s.count += add;
            left -= add;
        }
    }
    for slot in items.iter_mut() {
        if left == 0 {
            break;
        }
        if slot.is_none() {
            let mut s = stack.clone();
            s.count = left.min(max);
            left -= s.count;
            *slot = Some(s);
        }
    }
    left
}

/// The Goliath (either kind) the player is looking at within five blocks: the body it draws, a
/// block across and 2.75 tall, not the small box it stands on.
/// Whether `player` wears an Eirin doll on their head, its AI on.
fn wears_eirin(player: u128) -> bool {
    if worn::wears(player, goals::EIRIN) {
        return true;
    }
    goals::riders().into_iter().any(|id| known(id).is_some_and(|k| k.owner == player && k.doll.name == goals::EIRIN))
}

fn add_riding_effect(host: &mut dyn ServerHost, owner: u128, effect: &str, amplifier: i32) {
    // The mod's own effects show their icon, as nothing else tells of them. Each stacks with the
    // same effect from a beacon, a potion or anything else.
    let icon = effect.starts_with("alice_dolls_native:");
    stacking::give(host, owner, effect, amplifier, icon);
}

fn entity_in_level(host: &dyn Host, dimension: &str, id: u32) -> Option<mod_api::EntityRef> {
    let entity = host.entity(id)?;
    (entity.level(host)?.dimension_id() == dimension).then_some(entity)
}

pub(crate) fn teleport_mob(host: &mut dyn ServerHost, dimension: &str, id: u32, at: [f64; 3]) -> bool {
    entity_in_level(host, dimension, id).is_some_and(|entity| entity.teleport_to_level(host, dimension, at, None))
}

fn remove_entity(host: &mut dyn ServerHost, dimension: &str, id: u32) -> bool {
    entity_in_level(host, dimension, id).is_some_and(|entity| entity.remove(host, mod_api::RemovalReason::Discarded))
}

fn set_health(host: &mut dyn ServerHost, dimension: &str, id: u32, health: f32) -> bool {
    entity_in_level(host, dimension, id)
        .and_then(|entity| host.living(entity))
        .is_some_and(|living| living.set_health(host, health))
}

fn goliath_in_sight(host: &mut dyn ServerHost, player: &PlayerView) -> Option<u32> {
    let (yaw, pitch) = (f64::from(player.yaw).to_radians(), f64::from(player.pitch).to_radians());
    let dir = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
    let eye = [player.position[0], player.position[1] + f64::from(player.eye_height), player.position[2]];
    let mut best: Option<(f64, u32)> = None;
    let level = host.level(&player.dimension)?;
    for entity in level.entities_in(host, player.position.map(|x| x - 8.0), player.position.map(|x| x + 8.0)).unwrap_or_default() {
        // A doll's type has no key the engine resolves (it is data-defined): its doll data says.
        let Some(at) = entity.position(host) else { continue };
        let id = entity.id();
        if goals::acts_as(id).is_some() || !doll_of(host, id).is_some_and(|d| d.name == goals::GOLIATH || d.name == goals::NETHERITE_GOLIATH) {
            continue;
        }
        let lo = [at[0] - 0.6, at[1], at[2] - 0.6];
        let hi = [at[0] + 0.6, at[1] + 2.75, at[2] + 0.6];
        let (mut near, mut far) = (0.0f64, 5.0f64);
        let mut hit = true;
        for k in 0..3 {
            if dir[k].abs() < 1e-9 {
                if eye[k] < lo[k] || eye[k] > hi[k] {
                    hit = false;
                }
            } else {
                let (t0, t1) = ((lo[k] - eye[k]) / dir[k], (hi[k] - eye[k]) / dir[k]);
                near = near.max(t0.min(t1));
                far = far.min(t0.max(t1));
            }
        }
        if hit && near <= far && best.is_none_or(|(d, _)| near < d) {
            best = Some((near, id));
        }
    }
    best.map(|(_, id)| id)
}

/// Inventories asked for with a chest, to open on the next tick: a menu can't be opened while the
/// server is in the middle of the player's own click (single player is an integrated server too).
static PENDING: Mutex<Vec<(u128, u32)>> = Mutex::new(Vec::new());

/// The bauble items in a doll's grid, by name.
fn worn_names(data: &DollData) -> Vec<std::sync::Arc<str>> {
    let chips = data.extensions.iter().flatten().filter(|s| s.item == FIRE_CHIP);
    data.baubles.iter().flatten().filter(|s| goals::is_bauble(&s.item)).chain(chips).map(|s| std::sync::Arc::from(s.item.as_str())).collect()
}

/// The four rows of the bauble grid in a chest screen: its baubles in the middle four columns, panes
/// around them that can't be taken.
fn bauble_block(baubles: &[Option<ItemStack>]) -> Vec<Option<ItemStack>> {
    let mut pane = ItemStack::new("minecraft:gray_stained_glass_pane", 1);
    pane.extra = Some(Box::new(StackData { custom_name: Some(Tag::String(" ".into())), ..StackData::default() }));
    (0..goals::BAUBLE_CELLS)
        .map(|i| match goals::bauble_cell(i, 0) {
            Some(Some(n)) => baubles.get(n).cloned().flatten(),
            _ => Some(pane.clone()),
        })
        .collect()
}

/// Bauble screens asked for (a doll right-clicked with a bauble), to open next tick; those open, by
/// player; and the grids that closed, to save.
static PENDING_BAUBLES: Mutex<Vec<(u128, u32)>> = Mutex::new(Vec::new());
/// Players whose open doll screen has the bauble grid under the inventory: which of the doll's
/// slots it shows, from where.
static GRID_OPEN: LazyLock<Mutex<HashMap<u128, (usize, usize)>>> = LazyLock::new(Default::default);
/// Where each player has scrolled a long doll inventory to, in rows; and wheel turns to act on.
static SCROLL: LazyLock<Mutex<HashMap<u128, usize>>> = LazyLock::new(Default::default);
static SWITCHED: std::sync::LazyLock<Mutex<HashMap<u128, i32>>> = std::sync::LazyLock::new(Mutex::default);
static CLIENT_SWITCH: Mutex<Option<i32>> = Mutex::new(None);
/// Buttons of a doll's menu clicked on this client, not yet sent: (button, shift).
static CLIENT_PANEL: Mutex<Vec<(u8, bool, bool)>> = Mutex::new(Vec::new());
/// Has `player`'s client ask Yukari Gaps for its travel screen from Yukari `id`.
pub(crate) fn ask_gaps(host: &mut dyn ServerHost, player: u128, id: u32) {
    if let Some(p) = host.player(player) {
        if tend::worn_by(player) {
            p.entity().add_tag(host, net::GAPS_ALL_TAG);
        } else {
            p.entity().remove_tag(host, net::GAPS_ALL_TAG);
        }
    }
    send_doll_packet(host, player, net::GAPS, &id.to_le_bytes());
}

/// A Yukari Doll the server asked this client to have Yukari Gaps open the travel screen from.
static CLIENT_GAPS: Mutex<Option<u32>> = Mutex::new(None);
/// The ender chest tab clicked on Moscow's screen: to the server on the next client tick.
static CLIENT_ENDER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Players who asked for their ender chest from Moscow's screen.
static ENDERS: Mutex<Vec<u128>> = Mutex::new(Vec::new());
/// Clicks on Moscow's screen for the server to do (`doll_menu::big_click`), by player; and this
/// client's, to send on its next tick.
static BIG_CLICKS: Mutex<Vec<(u128, usize, bool, bool)>> = Mutex::new(Vec::new());
static CLIENT_BIG: Mutex<Vec<(usize, bool, bool)>> = Mutex::new(Vec::new());
static SCROLLED: Mutex<Vec<(u128, i32)>> = Mutex::new(Vec::new());
/// Scrolled screens to open again, with how many ticks they have waited for the old one to close.
static REOPEN: Mutex<Vec<(u128, u32, u8)>> = Mutex::new(Vec::new());
static BAUBLE_OPEN: LazyLock<Mutex<HashMap<u128, (u32, i32)>>> = LazyLock::new(Default::default);



/// Panels of players to choose from, asked for and open (the doll, the window, each slot's player).
static PENDING_GUIGNOL: Mutex<Vec<(u128, u32)>> = Mutex::new(Vec::new());
static PICKING: LazyLock<Mutex<HashMap<u128, (u32, i32, Vec<(u128, String)>)>>> = LazyLock::new(Default::default);
static MISSIONS: LazyLock<Mutex<HashMap<u32, Mission>>> = LazyLock::new(Default::default);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// Invisible, a few blocks behind them, following.
    Stalk,
    /// Running at them.
    Charge,
    /// Gone off: a moment on, once the blast is over, the skeletons come and it goes home.
    Done,
}

#[derive(Clone, Copy, Debug)]
struct Mission {
    owner: u128,
    target: u128,
    ticks: u32,
    phase: Phase,
}

const GUIGNOL_SOUND: &str = "alice_dolls:guignol_visit";
const SOUND_HOSTILE: mod_api::SoundSource = mod_api::SoundSource::Hostile;

/// How long it stalks, how long it may take to reach them, how near it goes off, and how long after
/// it goes home.
const STALK_TICKS: u32 = 60;
const CHARGE_TICKS: u32 = 60;
const CHARGE_STEP: f64 = 0.7;
const BURST_REACH: f64 = 1.6;
/// Ticks after it goes off before the skeletons come and it is home: the blast comes on the doll's
/// next tick, so they never feel it.
const HOME_AFTER: u32 = 2;

/// A skeleton in diamond armour, with a bow or an iron sword.
fn armoured_skeleton(weapon: &str) -> Compound {
    let item = |id: &str| Tag::Compound([("id".into(), Tag::String(id.into())), ("count".into(), Tag::Int(1))].into());
    let equipment: Compound = [
        ("head".into(), item("minecraft:diamond_helmet")),
        ("chest".into(), item("minecraft:diamond_chestplate")),
        ("legs".into(), item("minecraft:diamond_leggings")),
        ("feet".into(), item("minecraft:diamond_boots")),
        ("mainhand".into(), item(weapon)),
    ]
    .into();
    [("equipment".into(), Tag::Compound(equipment))].into()
}

impl Mod {
    /// The panel: a head for each other player on the server or the LAN.
    fn open_guignol_panel(&self, host: &mut dyn ServerHost, owner: u128, doll: u32) {
        // Every player but spectators, its owner first (marked).
        let mut players: Vec<(u128, String)> = host
            .server_players()
            .into_iter()
            .filter(|p| p.game_mode != 3)
            .map(|p| if p.uuid == owner { (p.uuid, format!("{} (you)", p.name)) } else { (p.uuid, p.name) })
            .collect();
        players.sort_by_key(|(u, _)| *u != owner);
        if players.is_empty() {
            host.action_bar(owner, Text::literal("Grand Guignol: there's no one here to visit"));
            return;
        }
        let shown: Vec<Option<ItemStack>> = players
            .iter()
            .take(54)
            .map(|(_, name)| {
                let mut head = ItemStack::new("minecraft:player_head", 1);
                head.extra = Some(Box::new(StackData { custom_name: Some(Tag::String(name.as_str().into())), ..StackData::default() }));
                Some(head)
            })
            .collect();
        let rows = shown.len().div_ceil(9).clamp(1, 6) as u8;
        let Some(window) = host.open_doll_view(owner, rows, Text::literal("Grand Guignol: who shall I visit?"), shown) else { return };
        PICKING.lock().ok().map(|mut p| p.insert(owner, (doll, window, players)));
    }

    fn mission_tick(&self, host: &mut dyn ServerHost, doll: u32) {
        let Some(mut mission) = MISSIONS.lock().ok().and_then(|m| m.get(&doll).copied()) else { return };
        let players = host.server_players();
        let Some(entity) = host.entity(doll) else { return };
        let (Some(at), Some(level)) = (entity.position(host), entity.level(host)) else { return };
        let dimension = level.dimension_id().to_owned();
        let target = players.iter().find(|p| p.uuid == mission.target && p.dimension == dimension);
        mission.ticks += 1;
        let done = |host: &mut dyn ServerHost, doll: u32, owner: u128, players: &[PlayerView]| {
            MISSIONS.lock().ok().map(|mut m| m.remove(&doll));
            goals::set_mission(doll, false);
            // Straight back to its owner, or, with them in another dimension, to its anchor.
            let to_owner = players
                .iter()
                .find(|p| p.uuid == owner && p.dimension == dimension)
                .map(|o| [o.position[0] + 1.0, o.position[1], o.position[2] + 1.0]);
            let to_anchor = DOLL
                .get(host, Holder::Entity(doll))
                .ok()
                .and_then(|d| d.anchor)
                .map(|a| [f64::from(a[0]) + 0.5, f64::from(a[1]) + 1.0, f64::from(a[2]) + 0.5]);
            if let Some(home) = to_owner.or(to_anchor) {
                teleport_mob(host, &dimension, doll, home);
            }
        };
        let Some(t) = target else {
            // Gone, or in another dimension: it comes home.
            if mission.phase != Phase::Done {
                host.action_bar(mission.owner, Text::literal("Grand Guignol couldn't reach them, and came back"));
            }
            done(host, doll, mission.owner, &players);
            return;
        };
        let to = t.position;
        let (dx, dz) = (to[0] - at[0], to[2] - at[2]);
        let near = (dx * dx + dz * dz + (to[1] - at[1]).powi(2)).sqrt();
        match mission.phase {
            Phase::Stalk => {
                // Four blocks behind them, where they aren't looking.
                if mission.ticks % 5 == 1 {
                    let yaw = f64::from(t.yaw).to_radians();
                    let behind = [to[0] + yaw.sin() * 4.0, to[1], to[2] - yaw.cos() * 4.0];
                    teleport_mob(host, &dimension, doll, behind);
                }
                if mission.ticks >= STALK_TICKS {
                    mission.phase = Phase::Charge;
                    mission.ticks = 0;
                    level.play_sound(host, "minecraft:entity.creeper.primed", at, SOUND_HOSTILE, 1.0, 0.5);
                }
            }
            Phase::Charge => {
                if near <= BURST_REACH || mission.ticks >= CHARGE_TICKS {
                    goals::burst(doll);
                    // Its own sound for everyone near, and a word for the one it visited.
                    level.play_sound(host, GUIGNOL_SOUND, at, SOUND_HOSTILE, 3.0, 1.0);
                    host.tell(t.uuid, Text::literal("You have been visited by the Grand Guignol"));
                    mission.phase = Phase::Done;
                    mission.ticks = 0;
                } else {
                    let step = CHARGE_STEP.min(near);
                    let next = [at[0] + (to[0] - at[0]) / near * step, to[1], at[2] + (to[2] - at[2]) / near * step];
                    teleport_mob(host, &dimension, doll, next);
                }
            }
            Phase::Done => {
                if mission.ticks >= HOME_AFTER {
                    // The blast is over: now the skeletons, round whoever it visited. They spare its
                    // owner and their dolls.
                    for i in 0..6 {
                        let a = f64::from(i) * std::f64::consts::TAU / 6.0;
                        let spot = [to[0] + a.cos() * 2.5, to[1], to[2] + a.sin() * 2.5];
                        let weapon = if i % 2 == 0 { "minecraft:iron_sword" } else { "minecraft:bow" };
                        if let Some(id) = host.summon(&dimension, "minecraft:skeleton", spot, armoured_skeleton(weapon)) {
                            goals::guard(id, mission.owner);
                        }
                    }
                    done(host, doll, mission.owner, &players);
                    let data = DOLL.get(host, Holder::Entity(doll)).unwrap_or_default();
                    say(host, doll, &data, 1, "I'm back");
                    return;
                }
            }
        }
        MISSIONS.lock().ok().map(|mut m| m.insert(doll, mission));
    }
}

/// Aya's photo being taken, and the frames left drawn from her eyes: the screenshot is of the next
/// frame, and a few more cover a frame drawn late.
static AYA_POV: Mutex<Option<(goals::Photo, i32)>> = Mutex::new(None);
/// The HUD mode to go back to once her photo is taken.
static AYA_HUD: Mutex<Option<HudMode>> = Mutex::new(None);
const AYA_POV_FRAMES: i32 = 4;

/// The doll inventory screen each player has open (server side): its title, the doll's slot count,
/// which slots it shows from where, and which of those are empty. Sent to the player's client
/// (`net::MENU`) whenever it changes.
static MENU_VIEWS: LazyLock<Mutex<HashMap<u128, net::Menu>>> = LazyLock::new(Default::default);
/// What each player's client was last told of their doll screen.
static MENU_SENT: LazyLock<Mutex<HashMap<u128, Vec<u8>>>> = LazyLock::new(Default::default);
/// The doll screen open on this client, as the server last said (client side).
static CLIENT_MENU: Mutex<Option<net::Menu>> = Mutex::new(None);
/// The last mouse press on a doll screen, and how soon after it the next is a double-click.
static LAST_PRESS: Mutex<Option<Instant>> = Mutex::new(None);
const DOUBLE_CLICK: Duration = Duration::from_millis(260);

/// A click on Moscow's screen for the server to do, past the game's slots: a plain click on one of
/// her storage slots, or a shift-click on the player's inventory (into her). The screen's slot,
/// the button, and shift. A shift-click on her slots stays the game's: it hands out a stack.
fn moscow_click(view: &net::Menu, screen: &mod_api::ScreenView<'_>, right: bool, shift: bool) -> Option<(usize, bool, bool)> {
    let [rx, ry, _, _] = screen.rect;
    let over = |x: f32, y: f32| (x..x + 16.0).contains(&(screen.mouse[0] - rx)) && (y..y + 16.0).contains(&(screen.mouse[1] - ry));
    if !shift {
        return (0..view.view)
            .filter(|&i| doll_menu::plain_slot(view.total, view.offset + i))
            .find(|&i| over(8.0 + 18.0 * (i % 9) as f32, 18.0 + 18.0 * (i / 9) as f32))
            .map(|i| (i, right, false));
    }
    let rows: usize = screen.menu?.strip_prefix("alice_dolls_native:inventory_")?.parse().ok()?;
    let inventory_y = 31.0 + 18.0 * rows as f32;
    (0..36)
        .find(|&k| match k {
            0..27 => over(8.0 + 18.0 * (k % 9) as f32, inventory_y + 18.0 * (k / 9) as f32),
            _ => over(8.0 + 18.0 * (k - 27) as f32, inventory_y + 58.0),
        })
        .map(|k| (rows * 9 + k, false, true))
}

/// Whether `screen` is a doll's inventory screen (not its bauble screen or the panels).
fn on_doll_screen(host: &dyn ClientHost, screen: &mod_api::ScreenView<'_>) -> bool {
    let Some(view) = CLIENT_MENU.lock().ok().and_then(|v| v.clone()) else { return false };
    screen.menu.is_some_and(|menu| menu.starts_with("alice_dolls_native:inventory_"))
        && screen.title.is_some_and(|t| host.text_string(t).ok().as_deref() == Some(view.title.as_str()))
}
/// The key that opens the storage doll on your back.
const BACK_KEY: &str = "open_back";
/// The key that opens the doll on your back, whatever else is there.
const DOLL_KEY: &str = "open_doll";
/// Asked of a server by `DOLL_KEY` and the swap button: the doll, and not the backpack beside her.
const DOLL_ONLY: u8 = 1;
/// The swap button pressed on this client: to the doll on their back, or to the backpack.
static CLIENT_SWAP: Mutex<Option<bool>> = Mutex::new(None);
/// The Backpacks mod's screen.
const BACKPACK_MENU: &str = "horizon_backpacks:backpack";

/// The button that swaps between a doll's own menu and the backpack worn beside her: where it is on
/// `screen`, what it says, and whether it goes to the doll.
fn swap_button(host: &dyn ClientHost, screen: &mod_api::ScreenView<'_>) -> Option<([f32; 4], &'static str, bool)> {
    let me = host.local_player()?;
    let name = me.name(host)?;
    let worn = CLIENT_WORN.lock().ok()?.get(&name)?.clone();
    if !worn.iter().any(Option::is_none) {
        return None;
    }
    let has = |doll: &str| worn.iter().flatten().any(|d| d.name == doll);
    let [x, y, w, _] = screen.rect;
    if screen.menu == Some(BACKPACK_MENU) {
        let menu = tend::wearer(me.entity().id()) || worn.iter().flatten().any(|d| worn::opens(d.name));
        return menu.then_some(([x + w - 64.0, y - 14.0, 64.0, 13.0], "Doll menu", true));
    }
    if on_doll_screen(host, screen) {
        let title = screen.title.and_then(|t| host.text_string(t).ok())?;
        let hers = title.starts_with(tend_ui::PACK_TITLE) || worn.iter().flatten().any(|d| worn::opens(d.name) && title.starts_with(d.name));
        return hers.then_some(([x + w - 64.0, y - 14.0, 64.0, 13.0], "Backpack", false));
    }
    let own = (satori_ui::ours(host, screen.id) && has(goals::SATORI))
        || (joon_ui::ours(host, screen.id) && has(goals::JOON))
        || (screen.id == "mod" && host.mod_screen() == Some("yukari_gap_native") && has(goals::YUKARI));
    own.then_some(([x + w - 70.0, y + 4.0, 64.0, 13.0], "Backpack", false))
}

fn over(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

/// A doll item right-clicked on this client whose menu is to open: the menu's slot, not yet sent.
static CLIENT_ITEM: Mutex<Option<u16>> = Mutex::new(None);

/// The slot under the pointer, when it holds a doll whose menu a right-click opens: one with a
/// Shulk Chip in. A cursor with something on it is the game's.
fn doll_slot_under(host: &dyn ClientHost, screen: &mod_api::ScreenView<'_>) -> Option<u16> {
    let menu = host.local_player()?.container_menu(host)?;
    if menu.carried(host).flatten().is_some() {
        return None;
    }
    let slot = menu.slot_boxes(host)?.iter().position(|b| b.is_some_and(|b| over(b, screen.mouse)))?;
    let stack = ItemStack::from_game(host, &menu.slot(host, slot)??)?;
    let opens = doll_for_item(&stack.item).is_some()
        && !tend::is_hers(&stack)
        && (worn::has_shulk_chip(&stack) || tend::me_wearing(host));
    if opens { u16::try_from(slot).ok() } else { None }
}

fn draw_swap(host: &dyn ClientHost, draw: &mut dyn mod_api::DrawContext, screen: &mod_api::ScreenView<'_>) {
    if let Some((r, label, _)) = swap_button(host, screen) {
        tend_ui::button(draw, r, label, over(r, screen.mouse));
    }
}
/// What each player wears on their back, by the player's name, as the server last said: the dolls,
/// and none for a backpack beside one.
static CLIENT_WORN: LazyLock<Mutex<HashMap<String, Vec<Option<&'static Doll>>>>> = LazyLock::new(Default::default);

/// Whether the local player wears a backpack beside a worn doll (the worn list's empty places).
pub(crate) fn me_with_backpack(host: &dyn ClientHost) -> bool {
    let Some(name) = host.local_player().and_then(|p| p.name(host)) else { return false };
    CLIENT_WORN.lock().is_ok_and(|w| w.get(&name).is_some_and(|d| d.iter().any(Option::is_none)))
}
/// Wheel turns over a doll screen on this client, not yet sent to the server.
static CLIENT_SCROLL: Mutex<i32> = Mutex::new(0);

/// The dolls' effects round this client's player, as the server last sent them, and when.
static CLIENT_FX: Mutex<Option<(net::Fx, Instant)>> = Mutex::new(None);
/// How long the server's last effects stand: past this the client goes by its own (single player's).
const FX_FRESH: Duration = Duration::from_secs(1);
/// How far from a player the dolls whose effects they are sent may be.
const FX_RANGE: f64 = 160.0;
/// Players last sent no dolls' effects: not sent the empty list again until there are some.
static FX_QUIET: LazyLock<Mutex<std::collections::HashSet<u128>>> = LazyLock::new(Default::default);
/// Aya's photos the server sent this client to take.
static CLIENT_PHOTOS: Mutex<Vec<goals::Photo>> = Mutex::new(Vec::new());
/// Where each player stood last server tick, for how fast they move.
static LAST_AT: LazyLock<Mutex<HashMap<u128, [f64; 3]>>> = LazyLock::new(Default::default);

/// `f` on the server's last effects, while they are fresh, with their age.
fn with_fx<R>(f: impl FnOnce(&net::Fx, Duration) -> R) -> Option<R> {
    let g = CLIENT_FX.lock().ok()?;
    let (fx, at) = g.as_ref()?;
    let age = at.elapsed();
    (age < FX_FRESH).then(|| f(fx, age))
}

/// How far through its swing doll `id` is, 0 to 1: by the server's word, else this process's own.
pub(crate) fn swing_of(id: u32) -> f32 {
    with_fx(|fx, age| {
        fx.swings.iter().find(|s| s.0 == id && s.1 < goals::PULL_MARK).map_or(0.0, |s| {
            let p = s.1 + age.as_secs_f32() / 0.3;
            if p >= 1.0 { 0.0 } else { p }
        })
    })
    .unwrap_or_else(|| goals::swing_progress(id))
}

/// How far doll `id` has drawn her bow, 0 to 1, while she does: by the server's word, as `swing_of`.
pub(crate) fn pull_shown(id: u32) -> Option<f32> {
    with_fx(|fx, age| {
        let s = fx.swings.iter().find(|s| s.0 == id && s.1 >= goals::PULL_MARK)?;
        Some((s.1 - goals::PULL_MARK + age.as_secs_f32()).min(1.0))
    })
    .unwrap_or_else(|| goals::pull_of(id))
}

fn riding_shown(id: u32) -> bool {
    with_fx(|fx, _| fx.riders.contains(&id)).unwrap_or_else(|| goals::riding(id))
}

fn mission_shown(id: u32) -> bool {
    with_fx(|fx, _| fx.missions.contains(&id)).unwrap_or_else(|| goals::on_mission(id))
}

/// Each named doll's name, as its title shows it: written by the server's tick, read by the
/// client's (single player shares the process; a server sends it with the effects).
static NAMES_SHOWN: LazyLock<Mutex<HashMap<u32, String>>> = LazyLock::new(Default::default);

fn name_shown(id: u32) -> String {
    with_fx(|fx, _| fx.names.iter().find(|n| n.0 == id).map(|n| n.1.clone()))
        .flatten()
        .or_else(|| NAMES_SHOWN.lock().ok().and_then(|s| s.get(&id).cloned()))
        .unwrap_or_default()
}

fn favour_shown(id: u32) -> Option<Shown> {
    with_fx(|fx, _| fx.favour.iter().find(|f| f.0 == id).map(|f| (f.1, f.2, f.3, f.4, f.5)))
        .unwrap_or_else(|| FAVOUR_SHOWN.lock().ok().and_then(|s| s.get(&id).copied()))
}

fn shots_shown() -> Vec<(u8, [f64; 3], [f64; 3])> {
    with_fx(|fx, _| fx.shots.clone()).unwrap_or_else(goals::flying_shots)
}

fn beams_shown() -> Vec<([f64; 3], [f64; 3])> {
    with_fx(|fx, _| fx.beams.clone()).unwrap_or_else(goals::doll_beams)
}

/// Favour a doll earns for every [`goals::JOBS_PER_LOVE`] jobs done.
const WORK_FAVOUR: u32 = 10;
/// What a Netherite Horai earns, and all she earns by her work: five for each quarry dug to bedrock.
const QUARRY_FAVOUR: u32 = 5;
/// What a Diamond or Netherite Horai earns for each diamond (or ancient debris) she digs out.
const PRIZE_FAVOUR: u32 = 10;

/// The tag Yukari Gaps reads to know a Yukari Doll's owner: they alone use her as a gap.
/// Before the owner's UUID, on every doll that is theirs.
const OF_TAG: &str = "alice_dolls.of.";

fn owner_tag(owner: u128) -> String {
    format!("alice_dolls.owner.{owner:032x}")
}

// ---- The doll bell: pick which dolls it brings back ----

/// Players who rang the bell, for its picker to open on the next server tick.
static PENDING_BELL: Mutex<Vec<u128>> = Mutex::new(Vec::new());
/// Each player's bell picker open: its window and the dolls it lists, in order.
static BELL_OPEN: LazyLock<Mutex<HashMap<u128, (i32, Vec<u32>)>>> = LazyLock::new(Default::default);
/// The dolls each player has struck off their bell: every other doll of theirs answers it.
static BELL_LEFT: LazyLock<Mutex<HashMap<u128, std::collections::HashSet<u32>>>> = LazyLock::new(Default::default);
/// Most dolls the picker lists: five rows, with the row of buttons under them.
const BELL_MAX: usize = 45;

/// The bell picker's items: a doll's item for each doll, ticked if it comes, then the buttons.
fn bell_items(host: &dyn Host, ids: &[u32], left: &std::collections::HashSet<u32>) -> Vec<Option<ItemStack>> {
    let named = |item: &str, text: &str| {
        let mut s = ItemStack::new(item, 1);
        s.extra = Some(Box::new(StackData { custom_name: Some(Tag::String(text.into())), ..StackData::default() }));
        Some(s)
    };
    let rows = ids.len().div_ceil(9).max(1);
    let mut items: Vec<Option<ItemStack>> = vec![None; rows * 9];
    for (k, &id) in ids.iter().enumerate() {
        let Some(doll) = known(id).map(|k| k.doll).or_else(|| doll_of(host, id)) else { continue };
        let coming = !left.contains(&id);
        let text = if coming { format!("[x] {} : comes (shift-click: off the bell)", doll.name) } else { format!("[ ] {} : stays (shift-click: off the bell)", doll.name) };
        items[k] = named(if coming { doll.item } else { "minecraft:gray_dye" }, &text);
    }
    let mut row = vec![named("minecraft:gray_stained_glass_pane", " "); 9];
    row[BELL_ALL] = named("minecraft:lime_dye", "Select all");
    row[BELL_RING] = named("minecraft:bell", "Ring: bring the ticked dolls back");
    row[BELL_NONE] = named("minecraft:gray_dye", "Select none");
    items.extend(row);
    items
}
/// `owner`'s dolls in the world, in a steady order.
/// How many of a doll (a Horai counting all three forms as one) one owner may have out at once,
/// if there is a limit: one Horai, two each of Patchouli, Reimu, Marisa, Yuuka and Wakasagi.
fn doll_limit(name: &str) -> Option<(&'static str, usize)> {
    if is_horai(name) {
        return Some(("Horai Doll", 1));
    }
    [goals::PATCHOULI, goals::REIMU, goals::MARISA, goals::YUUKA, goals::WAKASAGI]
        .into_iter()
        .find(|n| *n == name)
        .map(|n| (n, 2))
}

/// The same limited doll as `name`: any Horai for a Horai, otherwise the same doll.
fn same_limited(a: &str, b: &str) -> bool {
    a == b || (is_horai(a) && is_horai(b))
}

/// How many dolls like `name` the owner has out: not their phantom clones, nor one only remembered.
fn active_like(owner: u128, name: &str) -> usize {
    KNOWN
        .lock()
        .map(|k| {
            k.iter()
                .filter(|(id, k)| k.owner == owner && same_limited(k.doll.name, name) && !tend::is_clone(**id) && !memory::is_memo(**id))
                .count()
        })
        .unwrap_or(0)
}

fn owned_dolls(owner: u128) -> Vec<u32> {
    let mut ids: Vec<u32> = KNOWN
        .lock()
        .map(|k| k.iter().filter(|(id, k)| k.owner == owner && !summons::is(**id)).map(|(id, _)| *id).collect())
        .unwrap_or_default();
    ids.sort_unstable();
    ids
}

const BELL_ALL: usize = 2;
/// `ClickType.QUICK_MOVE`: a shift-click.
const SHIFT_CLICK: i32 = 1;
const BELL_RING: usize = 4;
const BELL_NONE: usize = 6;

/// Where the keep-or-void switch is in a doll screen showing `view` of the doll's slots: under them
/// and the bauble grid, in the middle of its row.
fn switch_slot(view: usize) -> usize {
    view + goals::BAUBLE_CELLS + SWITCH_AT
}
/// Whether this screen's outlines were logged yet (once a screen, to the debug log).
static OUTLINES_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

// ---- Alice's panel: her owner's other dolls, from anywhere ----

/// Players who asked for their Alice's panel, and that Alice, for it to open on the next server tick.
static PENDING_ALICE: Mutex<Vec<(u128, u32)>> = Mutex::new(Vec::new());

/// A player's Alice panel: its window, the Alice it is hers, the dolls it lists in order, the ones
/// ticked, and whether the next doll clicked is the one the ticked dolls' items go to. In its
/// stored view it lists instead the dolls Alice carries (`posts`): their slots in her inventory,
/// and the ones ticked.
#[derive(Clone, Default)]
struct AlicePanel {
    window: i32,
    alice: u32,
    ids: Vec<u32>,
    ticked: std::collections::HashSet<u32>,
    sending: bool,
    stored_view: bool,
    stored: Vec<usize>,
    picked: std::collections::HashSet<usize>,
    /// It lists Alice herself, to be named.
    self_name: bool,
}

static ALICE_OPEN: LazyLock<Mutex<HashMap<u128, AlicePanel>>> = LazyLock::new(Default::default);

/// Most dolls the panel lists: four rows, with two rows of buttons under them.
const ALICE_MAX: usize = 36;

// The buttons, counted from the first button row: the orders, then the bell, the inventory and the
// item sending.
const A_ALL: usize = 0;
const A_STANDBY: usize = 1;
const A_PATROL: usize = 2;
const A_FOLLOW: usize = 3;
const A_RIDE: usize = 4;
const A_AI_ON: usize = 5;
const A_AI_OFF: usize = 6;
const A_NONE: usize = 8;
const A_BELL: usize = 9 + 1;
const A_OPEN: usize = 9 + 3;
const A_SEND: usize = 9 + 5;
const A_POCKET: usize = 9 + 6;
const A_REFRESH: usize = 9 + 7;
/// While sending: the one button, Cancel.
const A_CANCEL: usize = 9 + 4;
/// The ticked dolls go into Alice, each remembering her post.
const A_STORE: usize = 9;
/// To the stored view.
const A_STORED: usize = 9 + 8;
// The stored view's buttons: deploying the ticked dolls Alice carries, setting their posts, and
// back to the dolls out.
const S_ALL: usize = 0;
const S_TO_POST: usize = 1;
const S_HERE: usize = 2;
const S_HERE_PATROL: usize = 3;
const S_POST_HERE: usize = 4;
const S_NONE: usize = 8;
const S_BACK: usize = 9 + 4;

/// What a doll is doing, in a word or two, as Alice's panel shows it.
fn doing(mode: u8) -> &'static str {
    match goals::base_mode(mode) {
        goals::STANDBY => "Standby",
        goals::PATROL => "Patrol",
        goals::FOLLOW => "Follow",
        goals::RIDE => "Rideon",
        goals::GIGA => "Giga quarry",
        _ => "Busy",
    }
}

/// A panel item: `item`, named `text`, shining when `glint`.
fn panel_item(item: &str, text: &str, glint: bool) -> Option<ItemStack> {
    let mut s = ItemStack::new(item, 1);
    s.extra = Some(Box::new(StackData {
        custom_name: Some(Tag::String(text.into())),
        enchantments: if glint { vec![("minecraft:unbreaking".into(), 1)] } else { Vec::new() },
        ..StackData::default()
    }));
    Some(s)
}

/// The panel's items: each doll, with what it is doing, its love level and how far off it is
/// (shining if ticked), then the two rows of buttons.
fn alice_items(host: &mut dyn ServerHost, player: u128, panel: &AlicePanel) -> Vec<Option<ItemStack>> {
    if panel.stored_view {
        return posts::stored_items(host, panel.alice, &panel.stored, &panel.picked);
    }
    let me = host.server_players().into_iter().find(|p| p.uuid == player);
    let rows = panel.ids.len().div_ceil(9).max(1);
    let mut items: Vec<Option<ItemStack>> = vec![None; rows * 9];
    for (k, &id) in panel.ids.iter().enumerate() {
        // From what the doll was in its own last tick: its level may not be in place now.
        let Some(k_) = known(id) else { continue };
        let doll = k_.doll;
        let last = seen(id);
        let where_ = match &last {
            Some(s) if s.when.elapsed() < SEEN_FRESH => match &me {
                Some(p) if p.dimension == s.dimension => {
                    format!("{:.0} m", (0..3).map(|i| (s.at[i] - p.position[i]).powi(2)).sum::<f64>().sqrt())
                }
                _ => format!("in {}", s.dimension.trim_start_matches("minecraft:").replace('_', " ")),
            },
            _ => "far away".to_owned(),
        };
        let ticked = panel.ticked.contains(&id);
        let mut text = format!(
            "{} {} · {} · Lv {} · {where_}",
            if ticked { "[x]" } else { "[ ]" },
            titled(doll.name, &k_.nickname),
            last.as_ref().map_or("Not loaded", |s| doing(s.mode)),
            favour_level(k_.favour).0
        );
        if last.as_ref().is_some_and(|s| !s.enabled) {
            text.push_str(" · AI off");
        }
        items[k] = panel_item(doll.item, &text, ticked);
    }
    let pane = || panel_item("minecraft:gray_stained_glass_pane", " ", false);
    let mut buttons = vec![pane(); 18];
    if panel.sending {
        buttons[4] = panel_item("minecraft:hopper", "Click the doll the ticked dolls' items go to", true);
        buttons[A_CANCEL] = panel_item("minecraft:barrier", "Cancel", false);
    } else {
        buttons[A_ALL] = panel_item("minecraft:lime_dye", "Select all", false);
        buttons[A_STANDBY] = panel_item("minecraft:white_bed", "Standby", false);
        buttons[A_PATROL] = panel_item("minecraft:compass", "Patrol", false);
        buttons[A_FOLLOW] = panel_item("minecraft:lead", "Follow", false);
        buttons[A_RIDE] = panel_item("minecraft:saddle", "Rideon", false);
        buttons[A_AI_ON] = panel_item("minecraft:redstone_torch", "Work AI on", false);
        buttons[A_AI_OFF] = panel_item("minecraft:lever", "Work AI off", false);
        buttons[A_NONE] = panel_item("minecraft:gray_dye", "Select none", false);
        buttons[A_BELL] = panel_item("minecraft:bell", "Ring: bring the ticked dolls back", false);
        buttons[A_OPEN] = panel_item("minecraft:chest", "Open the first ticked doll's inventory", false);
        buttons[A_SEND] = panel_item("minecraft:hopper", "Send the ticked dolls' items to another doll", false);
        buttons[A_POCKET] = panel_item("minecraft:bundle", "Put the ticked dolls in your inventory (any that don't fit come to you)", false);
        buttons[A_REFRESH] = panel_item("minecraft:clock", "Refresh", false);
        buttons[A_STORE] = panel_item("minecraft:barrel", "Store the ticked dolls in Alice (each remembers her post)", false);
        let carried = posts::stored_slots(host, panel.alice).len();
        buttons[A_STORED] = panel_item("minecraft:chest_minecart", &format!("Dolls stored in Alice: {carried} (click to deploy them)"), false);
    }
    items.extend(buttons);
    items
}

/// `player`'s dolls out that Alice's panel lists: all but Alices.
fn alice_list(player: u128) -> Vec<u32> {
    owned_dolls(player)
        .into_iter()
        .filter(|&id| known(id).is_some_and(|k| k.doll.name != goals::ALICE))
        .take(ALICE_MAX)
        .collect()
}

/// Opens `panel` for `player`, in place of what they had open: a view's rows change with it.
fn show_alice(host: &mut dyn ServerHost, player: u128, mut panel: AlicePanel) {
    let items = alice_items(host, player, &panel);
    let rows = (items.len() / 9).clamp(1, 6) as u8;
    let title = if panel.stored_view { "Alice: the dolls she carries" } else { naming::ALICE_TITLE };
    let Some(window) = host.open_doll_view(player, rows, Text::literal(title), items) else { return };
    panel.window = window;
    ALICE_OPEN.lock().ok().map(|mut a| a.insert(player, panel));
}

impl Mod {
    /// Alice's panel, for `player`: their other dolls, wherever they are.
    fn open_alice(&self, host: &mut dyn ServerHost, player: u128, alice: u32) {
        let mut ids = alice_list(player);
        let axe = host.player_stacks(player).get(36).cloned().flatten().is_some_and(|s| s.item == "minecraft:wooden_axe" && s.count > 0);
        let self_name = axe && host.entity(alice).and_then(|e| e.position(host)).is_some_and(tend::on_spot);
        if self_name {
            ids.insert(0, alice);
        }
        let stored = posts::stored_slots(host, alice);
        if ids.is_empty() && stored.is_empty() {
            host.action_bar(player, Text::literal("Alice Doll : you have no other dolls out, and she carries none"));
            return;
        }
        // With none out, she opens on the dolls she carries.
        let panel = AlicePanel { alice, ids, stored_view: false, self_name, ..AlicePanel::default() };
        let panel = if panel.ids.is_empty() { AlicePanel { stored_view: true, stored, ..panel } } else { panel };
        show_alice(host, player, panel);
    }

    /// A click in Alice's panel: a doll ticked (or, while sending, chosen), or a button.
    fn alice_clicked(&self, host: &mut dyn ServerHost, player: u128, slot: i32) {
        let Some(mut panel) = ALICE_OPEN.lock().ok().and_then(|a| a.get(&player).cloned()) else { return };
        let Ok(slot) = usize::try_from(slot) else { return };
        if panel.stored_view {
            self.stored_clicked(host, player, panel, slot);
            return;
        }
        let first_button = panel.ids.len().div_ceil(9).max(1) * 9;
        let ticked: Vec<u32> = panel.ids.iter().copied().filter(|id| panel.ticked.contains(id)).collect();
        let tell = |host: &mut dyn ServerHost, text: &str| host.action_bar(player, Text::literal(text));
        if slot < panel.ids.len() {
            let id = panel.ids[slot];
            if panel.sending {
                panel.sending = false;
                let from: Vec<u32> = ticked.iter().copied().filter(|&t| t != id).collect();
                let text = self.send_items(host, &from, id);
                tell(host, &text);
            } else if !panel.ticked.remove(&id) {
                panel.ticked.insert(id);
            }
        } else if slot >= first_button {
            let button = slot - first_button;
            if panel.sending {
                if button != A_CANCEL {
                    return;
                }
                panel.sending = false;
            } else {
                let needs_ticked =
                    matches!(button, A_STANDBY | A_PATROL | A_FOLLOW | A_RIDE | A_AI_ON | A_AI_OFF | A_BELL | A_OPEN | A_SEND | A_POCKET | A_STORE);
                if needs_ticked && ticked.is_empty() {
                    tell(host, "Tick some dolls first");
                    return;
                }
                match button {
                    A_ALL => panel.ticked = panel.ids.iter().copied().collect(),
                    A_NONE => panel.ticked.clear(),
                    A_STANDBY => self.order(host, player, &ticked, goals::STANDBY),
                    A_PATROL => self.order(host, player, &ticked, goals::PATROL),
                    A_FOLLOW => self.order(host, player, &ticked, goals::FOLLOW),
                    A_RIDE => self.order(host, player, &ticked, goals::RIDE),
                    A_AI_ON | A_AI_OFF => self.switch_ai(host, player, &ticked, button == A_AI_ON),
                    A_BELL => {
                        ALICE_OPEN.lock().ok().map(|mut a| a.remove(&player));
                        host.close_menu(player);
                        if let Some(p) = host.server_players().into_iter().find(|p| p.uuid == player) {
                            self.recall(host, &p, ticked);
                        }
                        return;
                    }
                    A_OPEN => {
                        ALICE_OPEN.lock().ok().map(|mut a| a.remove(&player));
                        host.close_menu(player);
                        PENDING.lock().ok().map(|mut p| p.push((player, ticked[0])));
                        return;
                    }
                    A_POCKET => {
                        ALICE_OPEN.lock().ok().map(|mut a| a.remove(&player));
                        host.close_menu(player);
                        if let Some(p) = host.server_players().into_iter().find(|p| p.uuid == player) {
                            self.pocket(host, &p, &ticked);
                        }
                        return;
                    }
                    A_SEND => panel.sending = true,
                    A_REFRESH => {
                        // Dolls stored or placed since change the list, and so its rows.
                        let ids = alice_list(player);
                        let ticked = panel.ticked.iter().copied().filter(|id| ids.contains(id)).collect();
                        show_alice(host, player, AlicePanel { ids, ticked, ..panel });
                        return;
                    }
                    A_STORE => {
                        let text = self.store_in_alice(host, player, panel.alice, &ticked);
                        tell(host, &text);
                        panel.ticked.clear();
                    }
                    A_STORED => {
                        let stored = posts::stored_slots(host, panel.alice);
                        show_alice(host, player, AlicePanel { stored_view: true, stored, picked: Default::default(), ..panel });
                        return;
                    }
                    _ => return,
                }
            }
        } else {
            return;
        }
        let items = alice_items(host, player, &panel);
        host.update_doll_view(player, items);
        ALICE_OPEN.lock().ok().map(|mut a| a.insert(player, panel));
        if let Some(p) = host.server_players().into_iter().find(|p| p.uuid == player) {
            player_sound(host, &p.dimension, "minecraft:ui.button.click", p.position, 0.4, 1.2);
        }
    }

    /// Dolls `ids` of `owner`'s switch to `mode` (Standby, Patrol, Follow or Rideon), as a click on
    /// each would: a Goliath never rides, and Yukari only follows.
    fn order(&self, host: &mut dyn ServerHost, owner: u128, ids: &[u32], mode: u8) {
        let (mut done, mut cannot) = (0, 0);
        for &id in ids {
            let Some(k) = known(id) else { continue };
            let doll = k.doll;
            if k.owner != owner || (mode == goals::RIDE && is_goliath(doll.name)) {
                cannot += 1;
                continue;
            }
            self.at_doll(
                host,
                id,
                ORDER_WAIT,
                Box::new(move |_: &Mod, host: &mut dyn ServerHost| {
                    let holder = Holder::Entity(id);
                    if !DOLL.has(host, holder).unwrap_or(false) {
                        return;
                    }
                    let mut data = DOLL.get(host, holder).unwrap_or_default();
                    if data.owner != owner {
                        return;
                    }
                    if data.mode == goals::GIGA {
                        data.giga = None;
                    }
                    data.mode = mode;
                    if mode == goals::PATROL
                        && let Some(e) = host.entity(id)
                        && let (Some(at), Some(level)) = (e.position(host), e.level(host))
                    {
                        let dimension = level.dimension_id().to_owned();
                        data.anchor = nearest_anchor(&dimension, owner, at);
                    }
                    say(host, id, &data, 1, mode_name(mode));
                    click(host, id);
                    tell_state(id, &data);
                    let _ = DOLL.set(host, holder, data);
                }),
            );
            done += 1;
        }
        let mut text = format!("{done} {}: {}", if done == 1 { "doll" } else { "dolls" }, doing(mode));
        if cannot > 0 {
            text.push_str(&format!(" ({cannot} can't)"));
        }
        host.action_bar(owner, Text::literal(text));
    }

    /// Dolls `ids` of `owner`'s turn their work AI on or off, as a Doll Core would.
    /// Dolls `ids` of `player`'s come back as their items, with what they carry, into the player's
    /// inventory, as a sneaking empty-handed click on each would; a doll whose item doesn't fit is
    /// called to the player instead, as the bell calls it, so nothing is dropped.
    fn pocket(&self, host: &mut dyn ServerHost, player: &PlayerView, ids: &[u32]) {
        let (mut asked, mut waiting) = (0, 0);
        for &id in ids {
            if known(id).is_none_or(|k| k.owner != player.uuid) || goals::chest_open() == Some(id) || tend::is_clone(id) {
                continue;
            }
            asked += 1;
            if host.entity(id).is_none() {
                waiting += 1;
                // Left in a chunk that isn't loaded, it is loaded for her.
                posts::hold_for(host, id);
            }
            let (uuid, to, at) = (player.uuid, player.dimension.clone(), player.position);
            self.at_doll(
                host,
                id,
                ORDER_WAIT,
                Box::new(move |_: &Mod, host: &mut dyn ServerHost| {
                    let holder = Holder::Entity(id);
                    let Some(doll) = doll_of(host, id) else { return };
                    if !DOLL.has(host, holder).unwrap_or(false) || goals::chest_open() == Some(id) {
                        return;
                    }
                    let data = DOLL.get(host, holder).unwrap_or_default();
                    let Some(dimension) = host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned()) else {
                        return;
                    };
                    posts::let_go(host, id);
                    if data.owner != uuid {
                        return;
                    }
                    let k = Known {
                        doll,
                        owner: uuid,
                        items: goals::inventory(id).unwrap_or_else(|| data.items.clone()),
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
                    let post = posts::post_of(host, id, &data);
                    let Some(stack) = posts::belongings_at(&k, post.as_ref()).into_iter().next() else { return };
                    if host.give_doll_stack(uuid, stack).is_some() {
                        // No room: it comes to its owner instead, as the bell calls it.
                        if dimension == to && teleport_mob(host, &to, id, at) {
                            stand_by(host, id, &to, at);
                        }
                        return;
                    }
                    if data.xp > 0 {
                        host.give_experience(uuid, data.xp);
                    }
                    forget(id);
                    remove_entity(host, &dimension, id);
                }),
            );
        }
        let mut text = format!("{asked} {} to your inventory (any with no room come to you)", if asked == 1 { "doll" } else { "dolls" });
        if waiting > 0 {
            text.push_str(&format!(", {waiting} once loaded"));
        }
        host.action_bar(player.uuid, Text::literal(text));
    }

    fn switch_ai(&self, host: &mut dyn ServerHost, owner: u128, ids: &[u32], on: bool) {
        let mut done = 0;
        for &id in ids {
            if known(id).is_none_or(|k| k.owner != owner) {
                continue;
            }
            self.at_doll(
                host,
                id,
                ORDER_WAIT,
                Box::new(move |_: &Mod, host: &mut dyn ServerHost| {
                    let holder = Holder::Entity(id);
                    if !DOLL.has(host, holder).unwrap_or(false) {
                        return;
                    }
                    let mut data = DOLL.get(host, holder).unwrap_or_default();
                    if data.owner != owner {
                        return;
                    }
                    data.enabled = on;
                    say(host, id, &data, 1, if on { "Work AI ON" } else { "Work AI OFF" });
                    tell_state(id, &data);
                    let _ = DOLL.set(host, holder, data);
                }),
            );
            done += 1;
        }
        let text = format!("{done} {}: work AI {}", if done == 1 { "doll" } else { "dolls" }, if on { "on" } else { "off" });
        host.action_bar(owner, Text::literal(text));
    }

    /// What dolls `from` carry goes to doll `to`, however far apart they are: all but what a doll
    /// keeps when it empties itself into a chest (armour, shield, torches, its first stack of food)
    /// and any doll it carries, into `to`'s own slots (not its armour or shield). What it tells the
    /// owner.
    fn send_items(&self, host: &mut dyn ServerHost, from: &[u32], to: u32) -> String {
        let Some(k) = known(to) else { return "That doll is gone".to_owned() };
        let target = k.doll;
        let holder = Holder::Entity(to);
        if goals::chest_open() == Some(to) {
            return format!("{}'s inventory is open", target.name);
        }
        // Its level may not be in place: then what it was last known to have.
        let data = if DOLL.has(host, holder).unwrap_or(false) {
            DOLL.get(host, holder).unwrap_or_default()
        } else {
            DollData { items: k.items.clone(), favour: k.favour, form_level: k.form_level, ..DollData::default() }
        };
        let mut mine = goals::inventory(to).unwrap_or_else(|| data.items.clone());
        let n = mine.len();
        let general = if n > goals::ARMOUR_SLOTS { goals::shield_slot(n) } else { n };
        let (mut moved, mut full) = (0, false);
        for &source in from {
            if source == to || goals::chest_open() == Some(source) {
                continue;
            }
            let Some(mut theirs) = goals::inventory(source) else { continue };
            let count = theirs.len();
            let mut kept_food = false;
            let mut took = false;
            for (i, slot) in theirs.iter_mut().enumerate() {
                let Some(s) = slot.as_mut() else { continue };
                let first_food = !kept_food && goals::food_heal(&s.item).is_some();
                kept_food |= first_food;
                let kept = first_food
                    || kept_slot(count, i, &s.item)
                    || goals::armour_part(&s.item).is_some()
                    || &*s.item == "minecraft:shield"
                    || goals::is_doll_item(&s.item);
                if kept {
                    continue;
                }
                let max = slot_max(host, target.name, &data, &s.item);
                let left = if output_slot(target.name, n, GUIGNOL_OUT.start) { store_picked(target.name, &mut mine, s, max) } else { store_some(&mut mine[..general], s, max) };
                full |= left > 0;
                if left < s.count {
                    moved += 1;
                    took = true;
                    s.count = left;
                    if left == 0 {
                        *slot = None;
                    }
                }
            }
            if took {
                goals::put_inventory(source, theirs.clone());
                self.store_items(host, source, theirs, false);
            }
        }
        if moved > 0 {
            goals::put_inventory(to, mine.clone());
            self.store_items(host, to, mine, false);
            if let Some(at) = host.entity(to).and_then(|e| e.position(host)) {
                doll_sound(host, to, "minecraft:entity.item.pickup", at, 0.6, 1.0);
            }
        }
        match (moved, full) {
            (0, true) => format!("{} is full", target.name),
            (0, false) => "Nothing to send".to_owned(),
            (m, f) => format!("Sent {m} {} to {}{}", if m == 1 { "stack" } else { "stacks" }, target.name, if f { " (full now)" } else { "" }),
        }
    }
}

// ---- The doll anchor ----

const ANCHOR: &str = "alice_dolls:doll_anchor";
const ANCHORS_FILE: &str = "doll_anchors.txt";
/// Every doll anchor: its dimension, where it is, and whose.
static ANCHORS: Mutex<Vec<(String, [i32; 3], u128)>> = Mutex::new(Vec::new());
static ANCHORS_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ANCHORS_CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ANCHOR_TICKS: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);
/// How far a doll looks for its owner's anchor.
const ANCHOR_RANGE: f64 = 256.0;
/// An anchor's radius: how near it a doll must be, when placed or set to patrol, to be bound to it,
/// and how far a patrolling doll goes from it before heading back. Sneak and right-click an anchor
/// to raise it by ten, up to a hundred; past that it starts again at thirty.
const ANCHOR_RADIUS: u32 = 30;
const ANCHOR_RADIUS_MAX: u32 = 100;
static RADII: LazyLock<Mutex<HashMap<[i32; 3], u32>>> = LazyLock::new(Default::default);

fn radius_of(p: [i32; 3]) -> u32 {
    RADII.lock().ok().and_then(|r| r.get(&p).copied()).unwrap_or(ANCHOR_RADIUS)
}

/// The owner's nearest anchor whose radius `at` is within, in `dimension`.
fn nearest_anchor(dimension: &str, owner: u128, at: [f64; 3]) -> Option<[i32; 3]> {
    let d2 = |p: [i32; 3]| (f64::from(p[0]) + 0.5 - at[0]).powi(2) + (f64::from(p[1]) - at[1]).powi(2) + (f64::from(p[2]) + 0.5 - at[2]).powi(2);
    ANCHORS
        .lock()
        .ok()?
        .iter()
        .filter(|(d, p, o)| d == dimension && *o == owner && d2(*p) <= f64::from(radius_of(*p)).powi(2))
        .map(|(_, p, _)| *p)
        .min_by(|a, b| d2(*a).total_cmp(&d2(*b)))
}

/// On a fairy of Touhou Mobs or Arcadian Dream who is calm (Touhou Mobs' `friend`), and what she is
/// told of the anchor within [`FAIRY_RANGE`] of her, as `<x>.<y>.<z>`: one told to stay patrols it.
const CALM_FAIRY_TAG: &str = "thmobs.tame";
const FAIRY_ANCHOR_TAG: &str = "alice_dolls.anchor.";
const FAIRY_RANGE: f64 = 20.0;
const TELL_FAIRIES: u64 = 40;

fn is_fairy(kind: &str) -> bool {
    matches!(kind.split_once(':'), Some(("thmobs" | "arcadiandream", name)) if name == "fairy" || name.ends_with("_fairy"))
}

/// The nearest of `anchors` to `at` within `range`.
fn nearest_within(anchors: &[[i32; 3]], at: [f64; 3], range: f64) -> Option<[i32; 3]> {
    let d2 = |p: [i32; 3]| (0..3).map(|i| (f64::from(p[i]) + 0.5 - at[i]).powi(2)).sum::<f64>();
    anchors.iter().copied().filter(|p| d2(*p) <= range * range).min_by(|a, b| d2(*a).total_cmp(&d2(*b)))
}

/// Every two seconds: tells the calm fairies near an anchor that is on where it is, whosever it is.
fn tell_fairies(host: &mut dyn ServerHost) {
    let all = ANCHORS.lock().map(|a| a.clone()).unwrap_or_default();
    let mut dimensions: Vec<&str> = all.iter().map(|(d, _, _)| d.as_str()).collect();
    dimensions.sort_unstable();
    dimensions.dedup();
    for dimension in dimensions {
        let Some(level) = host.level(dimension) else { continue };
        let near: Vec<[i32; 3]> = all
            .iter()
            .filter(|(d, p, _)| d == dimension && level.is_loaded(host, *p))
            .filter(|(_, p, _)| level.block(host, *p).is_some_and(|b| b.id(host).starts_with(ANCHOR)) && level.best_neighbor_signal(host, *p) == Some(0))
            .map(|(_, p, _)| *p)
            .collect();
        if near.is_empty() {
            continue;
        }
        for entity in level.all_entities(host).unwrap_or_default() {
            if !entity.kind(host).is_some_and(|k| is_fairy(&k.id(host))) || !entity.tags(host).is_some_and(|t| t.iter().any(|t| t == CALM_FAIRY_TAG)) {
                continue;
            }
            if let Some([x, y, z]) = entity.position(host).and_then(|at| nearest_within(&near, at, FAIRY_RANGE)) {
                entity.add_tag(host, &format!("{FAIRY_ANCHOR_TAG}{x}.{y}.{z}"));
            }
        }
    }
}

#[cfg(test)]
mod fairy_tests {
    use super::*;

    #[test]
    fn a_fairy_keeps_to_the_nearest_anchor_in_range() {
        let anchors = [[0, 64, 0], [30, 64, 0]];
        assert_eq!(nearest_within(&anchors, [18.0, 64.5, 0.5], FAIRY_RANGE), Some([30, 64, 0]));
        assert_eq!(nearest_within(&anchors, [5.0, 64.5, 0.5], FAIRY_RANGE), Some([0, 64, 0]));
        assert_eq!(nearest_within(&anchors, [0.5, 90.0, 0.5], FAIRY_RANGE), None);
        assert!(is_fairy("arcadiandream:ice_fairy") && is_fairy("thmobs:fairy") && !is_fairy("thmobs:cirno"));
    }
}

/// Within this of its anchor, a doll empties what it carries into a chest beside or on it.
const DEPOSIT_RANGE_SQR: f64 = 16.0;

/// Where a chest beside an anchor, or on it, may be.
const CHEST_SIDES: [([i32; 3], Direction); 5] = [
    ([0, 1, 0], Direction::Down),
    ([1, 0, 0], Direction::West),
    ([-1, 0, 0], Direction::East),
    ([0, 0, 1], Direction::North),
    ([0, 0, -1], Direction::South),
];

/// Whether a slot of a doll's inventory is one it keeps when it empties itself: its armour and shield,
/// and a Russia doll's torches.
fn kept_slot(n: usize, i: usize, item: &str) -> bool {
    n > goals::ARMOUR_SLOTS && (i >= goals::shield_slot(n)) || item == "minecraft:torch"
}

impl Mod {
    /// Once a second: the Point, Power and Max Doll Point items a doll carries, it takes as favour,
    /// as if it were given them.
    fn use_points(&self, host: &mut dyn ServerHost, id: u32, data: &mut DollData) {
        if goals::chest_open() == Some(id) {
            return;
        }
        // A storage doll (Russia, Moscow) keeps the Point items it carries, for its owner to take.
        if known(id).is_some_and(|k| k.doll.name == goals::RUSSIA || k.doll.name == goals::MOSCOW) {
            return;
        }
        let mut items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        let mut worth = 0u32;
        for slot in items.iter_mut() {
            let w = slot.as_ref().and_then(|s| point_favour(&s.item).map(|w| w.saturating_mul(s.count)));
            if let Some(w) = w {
                worth = worth.saturating_add(w);
                *slot = None;
            }
        }
        if worth == 0 {
            return;
        }
        goals::put_inventory(id, items.clone());
        data.items = items;
        self.add_favour(host, id, data, worth);
        if let Some(doll) = doll_of(host, id) {
            remember(id, doll, data);
        }
        let _ = DOLL.set(host, Holder::Entity(id), data.clone());
    }

    /// Doll `rescuer` picks up `hurt`, a badly hurt doll of the same owner's whose owner is away: it
    /// goes into a free slot of the rescuer's as its item, with all it carries, as its owner would
    /// pick it up.
    fn rescue(&self, host: &mut dyn ServerHost, hurt: u32, rescuer: u32) {
        if goals::chest_open() == Some(hurt) || goals::chest_open() == Some(rescuer) {
            return;
        }
        let (Some(doll), Some(_)) = (doll_of(host, hurt), doll_of(host, rescuer)) else { return };
        let Some(dimension) = host.entity(hurt).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned()) else {
            return;
        };
        let (hurt_holder, holder) = (Holder::Entity(hurt), Holder::Entity(rescuer));
        if !DOLL.has(host, hurt_holder).unwrap_or(false) || !DOLL.has(host, holder).unwrap_or(false) {
            return;
        }
        let lost = DOLL.get(host, hurt_holder).unwrap_or_default();
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        if lost.owner == 0 || lost.owner != data.owner {
            return;
        }
        let mut items = goals::inventory(rescuer).unwrap_or_else(|| data.items.clone());
        let n = items.len();
        let Some(slot) = (0..n).find(|&i| items[i].is_none() && !kept_slot(n, i, "")) else { return };
        let k = Known {
            doll,
            owner: lost.owner,
            items: goals::inventory(hurt).unwrap_or_else(|| lost.items.clone()),
            baubles: lost.baubles.clone(),
            extensions: lost.extensions.clone(),
            favour: lost.favour,
            form_level: lost.form_level,
            trades: lost.trades.clone(),
            filter: lost.filter.clone(),
            whitelist: lost.whitelist,
            nickname: lost.nickname.clone(),
            tag: lost.tag,
        };
        let Some(stack) = belongings(&k).into_iter().next() else { return };
        if !remove_entity(host, &dimension, hurt) {
            return;
        }
        forget(hurt);
        items[slot] = Some(stack);
        data.xp = data.xp.saturating_add(lost.xp);
        goals::put_inventory(rescuer, items.clone());
        data.items = items;
        if let Some(d) = doll_of(host, rescuer) {
            remember(rescuer, d, &data);
        }
        let _ = DOLL.set(host, holder, data.clone());
        say(host, rescuer, &data, 1, &format!("Picked up {} to keep it safe", doll.name));
    }

    /// Once a second for each doll: which anchor it keeps to, and emptying itself into the chest
    /// there when it is close.
    fn anchor_work(&self, host: &mut dyn ServerHost, id: u32, data: &mut DollData) {
        let Some(entity) = host.entity(id) else { return };
        let (Some(at), Some(level)) = (entity.position(host), entity.level(host)) else { return };
        let dimension = level.dimension_id().to_owned();
        let d2 = |p: [i32; 3]| (f64::from(p[0]) + 0.5 - at[0]).powi(2) + (f64::from(p[1]) - at[1]).powi(2) + (f64::from(p[2]) + 0.5 - at[2]).powi(2);
        // Its own anchor, the one it was bound to: still there, in this dimension, and on.
        let listed = |p: [i32; 3]| ANCHORS.lock().is_ok_and(|a| a.iter().any(|(d, q, _)| *d == dimension && *q == p));
        let mut anchor = data.anchor.filter(|&p| listed(p));
        if let Some(p) = anchor
            && level.block(host, p).map(|key| key.id(host)).is_some_and(|b| !b.starts_with(ANCHOR))
        {
            // Gone (broken some way the loot hook didn't see): forgotten.
            if let Ok(mut a) = ANCHORS.lock() {
                a.retain(|x| x.1 != p);
            }
            ANCHORS_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
            data.anchor = None;
            anchor = None;
        }
        // A lever or any redstone signal on it switches it off.
        let anchor = anchor.filter(|&p| level.best_neighbor_signal(host, p).is_some_and(|signal| signal == 0) && d2(p) <= ANCHOR_RANGE * ANCHOR_RANGE);
        // Her Anchor Chip's spot goes before any anchor.
        let spot = chip_spot(data, &dimension, at);
        if spot != data.chip_at {
            if let Some((p, _)) = &spot {
                say(host, id, data, 1, &format!("Anchored here, at {} {} {}", p[0], p[1], p[2]));
            }
            data.chip_at = spot;
            let _ = DOLL.set(host, Holder::Entity(id), data.clone());
        }
        let chipped = data.chip_at.as_ref().map(|(p, _)| *p);
        let anchor = chipped.or(anchor);
        let patrol = data.enabled && goals::base_mode(data.mode) == goals::PATROL;
        let nitori = doll_of(host, id).is_some_and(|d| d.name == goals::NITORI);
        // Nitori's home is a Doll Charger beside her anchor, where there is one: she stands on it.
        let home = |host: &mut dyn ServerHost, p: [i32; 3]| {
            if !nitori {
                return p;
            }
            CHEST_SIDES[1..]
                .iter()
                .map(|(o, _)| [p[0] + o[0], p[1] + o[1], p[2] + o[2]])
                .find(|q| level.block(host, *q).map(|k| k.id(host)).as_deref() == Some(DOLL_CHARGER))
                .unwrap_or(p)
        };
        let homed = anchor.filter(|_| patrol).map(|p| (home(host, p), f64::from(radius_of(p))));
        goals::set_anchor(id, homed);
        let Some(anchor) = anchor else { return };
        let mut items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        let n = items.len();
        if !(patrol && d2(anchor) <= DEPOSIT_RANGE_SQR) || data.no_deposit {
            return;
        }
        if goals::chest_open() == Some(id) {
            return;
        }
        let chests: Vec<([i32; 3], Direction)> = CHEST_SIDES
            .iter()
            .map(|(o, face)| ([anchor[0] + o[0], anchor[1] + o[1], anchor[2] + o[2]], *face))
            .filter(|(p, _)| {
                level.block(host, *p).map(|key| key.id(host))
                    .is_some_and(|b| (b.contains("chest") || b.contains("barrel")) && !b.contains("ender_chest"))
            })
            .collect();
        if chests.is_empty() {
            return;
        }
        if nitori {
            // Nitori takes what she builds with out of the chest, instead of emptying into it.
            if nitori_pull(host, level, &chests, id, &mut items) {
                say(host, id, data, 3, "Took what I build with from the chest");
                goals::put_inventory(id, items.clone());
                data.items = items;
                if let Some(doll) = doll_of(host, id) {
                    remember(id, doll, data);
                }
                let _ = DOLL.set(host, Holder::Entity(id), data.clone());
            }
            return;
        }
        let mut moved = 0;
        // It keeps its first stack of food to eat from; only food past that goes in the chest.
        let mut kept_food = false;
        let name = doll_of(host, id).map_or("", |d| d.name);
        let mut back = HashMap::new();
        for (i, slot) in items.iter_mut().enumerate() {
            let Some(mut stack) = slot.take() else { continue };
            let first_food = !kept_food && goals::food_heal(&stack.item).is_some();
            kept_food |= first_food;
            // The dolls it carries (Alice's stored ones) stay with it, as when items are sent.
            if kept_slot(n, i, &stack.item) || first_food || goals::is_doll_item(&stack.item) {
                *slot = Some(stack);
                continue;
            }
            let held = holds_back(host, id, name, n, i, &stack, &mut back);
            if held >= stack.count {
                *slot = Some(stack);
                continue;
            }
            stack.count -= held;
            let keep = (held > 0).then(|| ItemStack { count: held, ..stack.clone() });
            let mut rest = Some(stack);
            for (p, face) in &chests {
                let Some(s) = rest.take() else { break };
                let count = s.count;
                rest = deposit(host, level, *p, *face, s);
                if rest.as_ref().is_none_or(|r| r.count < count) {
                    moved += 1;
                }
            }
            *slot = match (keep, rest) {
                (Some(k), Some(r)) => Some(ItemStack { count: k.count + r.count, ..r }),
                (k, r) => k.or(r),
            };
        }
        if moved == 0 {
            return;
        }
        say(host, id, data, 3, "Put my things in the chest");
        goals::put_inventory(id, items.clone());
        data.items = items;
        if let Some(doll) = doll_of(host, id) {
            remember(id, doll, data);
        }
        let _ = DOLL.set(host, Holder::Entity(id), data.clone());
    }
}

/// Where the switch sits in the row under a Horai's slots.
const SWITCH_AT: usize = 4;

/// The dolls whose inventory screen has the keep-or-void switch: the ones that quarry and hunt.
fn has_rock_switch(name: &str) -> bool {
    name == goals::DIAMOND_HORAI || name == goals::NETHERITE_HORAI
}

/// The row under a Horai's slots: the switch in the middle, glass panes around it.
fn switch_row(keep: bool) -> Vec<Option<ItemStack>> {
    let named = |item: &str, text: &str| {
        let mut s = ItemStack::new(item, 1);
        s.extra = Some(Box::new(StackData { custom_name: Some(Tag::String(text.into())), ..StackData::default() }));
        Some(s)
    };
    let mut row = vec![named("minecraft:gray_stained_glass_pane", " "); 9];
    row[SWITCH_AT] = if keep {
        named("minecraft:cobblestone", "Keeping stone and earth: click to void it")
    } else {
        named("minecraft:lava_bucket", "Voiding stone and earth: click to keep it")
    };
    row
}

/// Where the placed blocks are kept, in the mod's config folder.
const PLACED_FILE: &str = "player_placed_blocks.txt";
static PLACED_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PLACED_TICKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// For the shield's blocks.
static SHIELD_ROLL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x9E37_79B9);

/// The doll a Moscow doll was just set to follow, and when: it glows, with a marker over it.
static HIGHLIGHT: Mutex<Option<(u32, Instant)>> = Mutex::new(None);
const HIGHLIGHT_FOR: Duration = Duration::from_secs(4);

fn highlight(host: &mut dyn ServerHost, id: u32) {
    let old = HIGHLIGHT.lock().ok().and_then(|mut h| h.replace((id, Instant::now())));
    if let Some((old, _)) = old
        && old != id
    {
        set_glowing(host, old, false);
    }
    set_glowing(host, id, true);
}

fn set_glowing(host: &mut dyn ServerHost, id: u32, on: bool) {
    if let Some(entity) = host.entity(id) {
        entity.merge_nbt(host, [("Glowing".into(), Tag::Byte(i8::from(on)))].into());
    }
}

/// Stacks of the same item put together, up to `max` each: two 64s in a Moscow doll become one 128.
fn compact(items: &mut [Option<ItemStack>], max: u32) {
    for i in 0..items.len() {
        for j in (i + 1)..items.len() {
            let (a, b) = items.split_at_mut(j);
            if let (Some(x), Some(y)) = (a[i].as_mut(), b[0].as_mut())
                && same_kind(x, y)
                && x.count < max
            {
                let add = y.count.min(max - x.count);
                x.count += add;
                y.count -= add;
                if y.count == 0 {
                    b[0] = None;
                }
            }
        }
    }
}

/// The Moscow doll each player is binding with a lead.
static BINDING: LazyLock<Mutex<HashMap<u128, u32>>> = LazyLock::new(Default::default);
/// Each doll's entity id by its UUID, for a Moscow doll to find hers.
static UUIDS: LazyLock<Mutex<HashMap<u128, u32>>> = LazyLock::new(Default::default);

/// The doll with entity UUID `uuid`, if it is loaded.
fn doll_by_uuid(uuid: u128) -> Option<u32> {
    UUIDS.lock().ok()?.get(&uuid).copied()
}
/// Ticks of each Moscow doll's, between looks at her doll's inventory.
static MOSCOW_TICKS: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);
static FOLLOWED: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);

impl Mod {
    /// Gives doll `id` `points` of favour: on a new level it says so, heals to its new health, and
    /// a Horai or Goliath three levels into its form grows into the next. The caller saves `data`.
    fn add_favour(&self, host: &mut dyn ServerHost, id: u32, data: &mut DollData, points: u32) {
        // What a phantom clone earns is its original's.
        if tend::is_clone(id) {
            if let Some(of) = tend::original_of(id) {
                self.at_doll(
                    host,
                    of,
                    ORDER_WAIT,
                    Box::new(move |m: &Mod, host: &mut dyn ServerHost| {
                        let holder = Holder::Entity(of);
                        if DOLL.has(host, holder).unwrap_or(false) {
                            let mut data = DOLL.get(host, holder).unwrap_or_default();
                            m.add_favour(host, of, &mut data, points);
                            let _ = DOLL.set(host, holder, data);
                        }
                    }),
                );
            }
            return;
        }
        let before = favour_level(data.favour).0;
        data.favour = data.favour.saturating_add(points);
        let after = favour_level(data.favour).0;
        goals::set_level(id, after);
        if after <= before {
            return;
        }
        if let Some(at) = host.entity(id).and_then(|e| e.position(host)) {
            doll_sound(host, id, "minecraft:entity.player.levelup", at, 0.8, 1.2);
        }
        say(host, id, data, 1, &format!("Love level {after}!"));
        let Some(doll) = doll_of(host, id) else { return };
        // Moscow: a slot more, and two more to a stack. Her inventory, while it is shut.
        if doll.name == goals::MOSCOW && goals::chest_open() != Some(id) {
            let mut items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
            if grow_items(&mut items, slots_for(doll, data)) {
                data.items = items;
                goals::put_inventory(id, data.items.clone());
            }
            say(host, id, data, 1, &format!("{} slots, stacks of {}", data.items.len(), moscow_stack(data)));
        }
        if after.saturating_sub(data.form_level) < LEVELS_PER_FORM {
            remember(id, doll, data);
            return;
        }
        let Some(next) = next_form(doll.name).and_then(doll_named) else {
            remember(id, doll, data);
            return;
        };
        self.evolve(host, id, data, next, after);
    }

    /// Doll `id` becomes `next`: its name (which is its kind), its slots and its health.
    fn evolve(&self, host: &mut dyn ServerHost, id: u32, data: &mut DollData, next: &'static Doll, level: u32) {
        let Some(entity) = host.entity(id) else { return };
        entity.merge_nbt(host, [("CustomName".into(), Tag::String(next.name.into()))].into());
        data.form_level = level;
        let want = slots_for(next, data);
        if grow_items(&mut data.items, want) {
            goals::put_inventory(id, data.items.clone());
        }
        remember(id, next, data);
        tell_state(id, data);
        if let Some(at) = entity.position(host) {
            doll_sound(host, id, "minecraft:ui.toast.challenge_complete", at, 1.0, 1.0);
        }
        say(host, id, data, 1, &format!("I've become a {}!", next.name));
    }

    /// Takes the card in the hand and the one in the other hand, from the player's own slots (as the
    /// game holds them while they act); whether both were there.
    fn trade_up(&self, host: &mut dyn ServerHost, player: &PlayerView) -> bool {
        use mod_api::{HostTransaction, ItemPlace, ItemResource};
        let offhand = ItemPlace::PlayerHand { player: player.uuid, hand: mod_api::Hand::Off };
        let Some(other) = offhand.stack(host).filter(|other| other.item().id(host) == EXTEND) else { return false };
        if player.game_mode == 1 { return true; }
        let Some((slot, card)) = (0..36).find_map(|slot| {
            let place = ItemPlace::PlayerSlot { player: player.uuid, slot };
            let card = place.stack(host)?;
            (card.item().id(host) == STARDUST).then_some((place, card))
        }) else { return false };
        host.transaction(|host, tx| {
            if slot.extract(host, tx, &ItemResource::of(&card), 1) == 1
                && offhand.extract(host, tx, &ItemResource::of(&other), 1) == 1
            {
                Ok(())
            } else {
                Err(())
            }
        }).is_ok()
    }

    fn interact_doll(&self, host: &mut dyn ServerHost, id: u32, held: Option<&str>, stack: Option<&ItemStack>) -> Flow {
        let holder = Holder::Entity(id);
        if !DOLL.has(host, holder).unwrap_or(false) {
            return Flow::Continue;
        }
        let Some(player) = host.acting_player() else {
            return Flow::Continue;
        };
        if !fresh_click(player.uuid) {
            return Flow::Cancel;
        }
        if tend::is_phantom(id) {
            self.phantom_clicked(host, id, player.uuid);
            return Flow::Cancel;
        }
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        let name = doll_of(host, id).map_or("Doll", |d| d.name);
        // Joon out visiting: the one she is with gets her trade offer; no one else gets anything.
        if name == goals::JOON && let Some(target) = joon_play::visiting(id) {
            if player.uuid == target {
                joon_play::PENDING_JOON.lock().ok().map(|mut p| p.push((player.uuid, id, joon_play::View::Trade)));
            } else {
                host.action_bar(player.uuid, Text::literal(format!("{name} : I'm busy visiting someone")));
            }
            return Flow::Cancel;
        }
        // A doll takes orders from the player who made it, and no one else: not even with a Doll Core.
        if data.owner != player.uuid && data.owner != 0 && tend::worn_by(player.uuid) {
            panel::ask(player.uuid, id);
            return Flow::Cancel;
        }
        if data.owner != player.uuid {
            let text = format!("{name} : You are not my owner!");
            host.action_bar(player.uuid, Text::literal(text));
            return Flow::Cancel;
        }
        // Whether the player who clicked is sneaking (not whoever a doll last saw).
        let sneaking = player.sneaking;
        // Joon has no modes or armour: her owner's click opens her trades, but for her inventory
        // (a chest), her chat (a book), experience (a glass bottle), a bauble, favour, and picking
        // her up (sneaking, empty-handed).
        if name == goals::JOON
            && held.is_some()
            && !matches!(held, Some("minecraft:chest" | "minecraft:book" | "minecraft:glass_bottle" | "minecraft:name_tag"))
            && !held.is_some_and(goals::is_bauble)
            && !held.is_some_and(|h| point_favour(h).is_some())
        {
            joon_play::PENDING_JOON.lock().ok().map(|mut p| p.push((player.uuid, id, joon_play::View::Edit)));
            return Flow::Cancel;
        }
        if held == Some("minecraft:lead") && self.bind(host, id, &mut data, &player) {
            tell_state(id, &data);
            let _ = DOLL.set(host, holder, data);
            return Flow::Cancel;
        }
        if sneaking && held == Some("minecraft:crafting_table") && (name == goals::MOSCOW || name == goals::RUSSIA) {
            self.next_bound(host, id, &mut data, &player);
            tell_state(id, &data);
            let _ = DOLL.set(host, holder, data);
            return Flow::Cancel;
        }
        // Any Horai, sneak and right-clicked with a golden pickaxe: the giga quarry, a 20x20 pit
        // round where she stands, to bedrock. Again, and she stands by.
        if sneaking && held == Some(GIGA_PICKAXE) && is_horai(name) {
            if data.mode == goals::GIGA {
                data.mode = goals::STANDBY;
                data.giga = None;
            } else {
                let Some(at) = host.entity(id).and_then(|e| e.position(host)) else { return Flow::Cancel };
                data.mode = goals::GIGA;
                data.enabled = true;
                data.giga = Some(goals::giga_corner(at.map(|c| c.floor() as i32)));
            }
            say(host, id, &data, 1, mode_name(data.mode));
            click(host, id);
            tell_state(id, &data);
            let _ = DOLL.set(host, holder, data);
            return Flow::Cancel;
        }
        // Patchouli's other mode, and back to standby.
        if sneaking && held == Some("minecraft:ink_sac") && name == goals::PATCHOULI {
            data.mode = if data.mode == goals::SNIPE { goals::STANDBY } else { goals::SNIPE };
            data.enabled = true;
            say(host, id, &data, 1, mode_name(data.mode));
            click(host, id);
            tell_state(id, &data);
            let _ = DOLL.set(host, holder, data);
            return Flow::Cancel;
        }
        // Reimu's and Marisa's: patrol, and the head, at twice the strength.
        if sneaking && held == Some("minecraft:ink_sac") && let Some(strong) = strong_mode(name) {
            data.mode = if data.mode == strong { goals::STANDBY } else { strong };
            data.enabled = true;
            if data.mode == goals::STRONG_PATROL
                && let Some(at) = host.entity(id).and_then(|e| e.position(host))
            {
                data.anchor = nearest_anchor(&player.dimension, player.uuid, at);
            }
            say(host, id, &data, 1, mode_name(data.mode));
            click(host, id);
            tell_state(id, &data);
            let _ = DOLL.set(host, holder, data);
            return Flow::Cancel;
        }
        if sneaking && held == Some(BLOOM_ITEM) && name == goals::YUUKA {
            data.mode = if data.mode == goals::BLOOM { goals::STANDBY } else { goals::BLOOM };
            data.enabled = true;
            say(host, id, &data, 1, mode_name(data.mode));
            click(host, id);
            tell_state(id, &data);
            let _ = DOLL.set(host, holder, data);
            return Flow::Cancel;
        }
        if sneaking && let Some(bomb) = held.filter(|h| BOMBS.contains(h)) && let Some(card) = doll_card(name) {
            if player.game_mode != 1 && host.take_items(bomb, 1) != 1 {
                return Flow::Cancel;
            }
            drop_at_doll(host, id, card);
            click(host, id);
            return Flow::Cancel;
        }
        if sneaking && name == goals::MARISA && held == Some(STARDUST) && self.trade_up(host, &player) {
            drop_at_doll(host, id, SPARK);
            click(host, id);
            return Flow::Cancel;
        }
        if sneaking {
            // The Diamond and Netherite Horai's other modes, and back to standby.
            let seeker = goals::acts_as(id)
                .or_else(|| doll_of(host, id).map(|d| d.name))
                .is_some_and(|n| n == goals::DIAMOND_HORAI || n == goals::NETHERITE_HORAI);
            let glass = held == Some("minecraft:red_stained_glass");
            let to = if data.mode == goals::SECRET && glass {
                Some(goals::SECRET_ALL)
            } else if data.mode == goals::SECRET || data.mode == goals::SECRET_ALL {
                Some(goals::STANDBY)
            } else if seeker && glass {
                Some(goals::SECRET)
            } else {
                None
            };
            if let Some(mode) = to {
                data.mode = mode;
                say(host, id, &data, 1, mode_name(mode));
                click(host, id);
                tell_state(id, &data);
                let _ = DOLL.set(host, holder, data);
                return Flow::Cancel;
            }
        }
        if held.is_none() && sneaking {
            // Sneak and right-click with an empty hand: the doll comes back as its item, with what
            // it carries.
            self.pick_up(host, id, &data, &player);
            return Flow::Cancel;
        }
        // Right-click with an empty hand: her menu.
        if held.is_none() {
            panel::ask(player.uuid, id);
            return Flow::Cancel;
        }
        match held {
            // The original let a name tag rename a doll; here the name is what makes it one, and only
            // Alice names the small dolls and Goliaths (her panel's name box).
            Some("minecraft:name_tag") => {}
            // A Point or Power item, dropped by fairies and other Touhou mobs: favour. A right-click
            // gives the stack; sneak to give a little, one at a time.
            Some(item) if point_favour(item).is_some() => {
                let worth = point_favour(item).unwrap_or(POINT_FAVOUR);
                let held_count = stack.map_or(1, |s| s.count.max(1));
                let n = if sneaking { 1 } else { held_count };
                let given = if player.game_mode == 1 { n } else { host.take_items(item, n) };
                if given > 0 {
                    self.add_favour(host, id, &mut data, given * worth);
                    let (level, into, need) = favour_level(data.favour);
                    let text = format!("{name} : love level {level} ({into}/{need})");
                    host.action_bar(player.uuid, Text::literal(text));
                }
            }
            // Wakasagi and a fishing rod: she fishes with it from now on (its enchantments too), and
            // hands back the rod she had.
            Some("minecraft:fishing_rod") if name == goals::WAKASAGI => {
                if let Some(rod) = stack {
                    self.give_rod(host, id, &mut data, &player, rod);
                }
            }
            // A glass bottle: the experience it picked up comes out, all of it.
            Some("minecraft:glass_bottle") => {
                if data.xp == 0 {
                    say(host, id, &data, 1, "I have no experience to give");
                } else {
                    let xp = std::mem::take(&mut data.xp);
                    host.give_experience(player.uuid, xp);
                    say(host, id, &data, 1, &format!("Here are {xp} experience points"));
                }
            }
            Some(DOLL_CORE) => {
                data.enabled = !data.enabled;
                let text = if data.enabled { "Work AI ON" } else { "Work AI OFF" };
                say(host, id, &data, 1, text);
                click(host, id);
            }
            Some("minecraft:book") => {
                data.chat_level = (data.chat_level + 1) % 4;
                let text = format!("{name} : setChatLevel({})", data.chat_level);
                host.action_bar(data.owner, Text::literal(text));
                click(host, id);
            }
            Some("minecraft:chest") => {
                if let Ok(mut pending) = PENDING.lock() {
                    pending.push((player.uuid, id));
                }
                return Flow::Cancel;
            }
            // An extension part opens her screen, to put it in its row.
            Some(item) if remote::is_extension(item) => {
                if let Ok(mut pending) = PENDING.lock() {
                    pending.push((player.uuid, id));
                }
                return Flow::Cancel;
            }
            // The Remote Controller: her receiver answers it.
            Some(remote::CONTROLLER) => {
                remote::start(host, player.uuid, id);
                return Flow::Cancel;
            }
            // A doll puts on armour or a shield it is handed, taking off what it had there.
            Some(item) if goals::armour_part(item).is_some() || item == "minecraft:shield" => {
                self.equip(host, id, &mut data, &player, stack);
            }
            Some("minecraft:netherite_ingot") if name == goals::GRAND_GUIGNOL => {
                if goals::on_mission(id) {
                    say(host, id, &data, 1, "I'm busy");
                    return Flow::Cancel;
                }
                if player.game_mode != 1 && host.take_items("minecraft:netherite_ingot", 1) != 1 {
                    return Flow::Cancel;
                }
                if let Ok(mut p) = PENDING_GUIGNOL.lock() {
                    p.push((player.uuid, id));
                }
                return Flow::Cancel;
            }
            // A bauble opens its bauble screen.
            Some(item) if goals::is_bauble(item) => {
                if let Ok(mut p) = PENDING_BAUBLES.lock() {
                    p.push((player.uuid, id));
                }
                return Flow::Cancel;
            }
            // Any other item: her menu, as with an empty hand. A click no longer turns her
            // through her modes; her menu's mode button does that.
            _ => {
                panel::ask(player.uuid, id);
                return Flow::Cancel;
            }
        }
        tell_state(id, &data);
        let _ = DOLL.set(host, holder, data);
        Flow::Cancel
    }

    /// Doll `id` comes back to `player` as its item, with what it carries.
    /// A doll on patrol with no anchor that wandered past [`LOST_DISTANCE`] from where she began it
    /// (or into another dimension) is lost: she goes back to her owner's inventory, or with no room
    /// there comes to them and follows them. Lost again, she goes to Alice if they have her.
    fn lost_patrol(&self, host: &mut dyn ServerHost, id: u32, data: &mut DollData) -> bool {
        let Some(e) = host.entity(id) else { return false };
        let (Some(at), Some(level)) = (e.position(host), e.level(host)) else { return false };
        let dimension = level.dimension_id().to_owned();
        let from = patrol_spot(data, &dimension, at);
        if from != data.patrol_from {
            data.patrol_from = from;
            let _ = DOLL.set(host, Holder::Entity(id), data.clone());
        }
        if data.phantom || tend::is_clone(id) || data.owner == 0 || !data.patrol_from.as_ref().is_some_and(|f| strayed(f, &dimension, at)) {
            return false;
        }
        let Some(p) = host.server_players().into_iter().find(|p| p.uuid == data.owner) else { return false };
        let Some(doll) = doll_of(host, id) else { return false };
        let name = if data.nickname.is_empty() { doll.name.to_owned() } else { data.nickname.clone() };
        let strikes = LOST_STRIKES.lock().map(|mut l| {
            let n = l.entry(data.tag).or_insert(0);
            *n += 1;
            *n
        }).unwrap_or(1);
        let here = PlayerView {
            uuid: p.uuid,
            entity_id: p.entity_id,
            position: p.position,
            dimension: dimension.clone(),
            name: p.name.clone(),
            yaw: p.yaw,
            pitch: p.pitch,
            game_mode: p.game_mode,
            sneaking: p.sneaking,
            health: p.health,
            eye_height: p.eye_height,
        };
        if strikes >= 2 && tend::has_her(host, p.uuid) {
            let mut stacks = self.pocketed(host, id, data, &here);
            LOST_STRIKES.lock().ok().map(|mut l| l.remove(&data.tag));
            if !stacks.is_empty() {
                let first = stacks.remove(0);
                if let Err(back) = tend::stash(host, p.uuid, first) {
                    stacks.insert(0, back);
                }
            }
            give_or_drop(host, &p, stacks);
            host.action_bar(p.uuid, Text::literal(format!("{name} : I got lost again, I'm with Alice now")));
            return true;
        }
        let room = host.player_stacks(p.uuid).iter().take(36).any(Option::is_none);
        if room {
            let stacks = self.pocketed(host, id, data, &here);
            give_or_drop(host, &p, stacks);
            host.action_bar(p.uuid, Text::literal(format!("{name} : I went too far from my patrol, I'm back in your inventory")));
        } else {
            let to = [p.position[0], p.position[1], p.position[2]];
            if !e.teleport_to_level(host, &p.dimension, to, None) {
                return false;
            }
            data.mode = goals::FOLLOW;
            data.patrol_from = None;
            tell_state(id, data);
            let _ = DOLL.set(host, Holder::Entity(id), data.clone());
            host.action_bar(p.uuid, Text::literal(format!("{name} : I went too far from my patrol and you've no room for me, so I'm following you")));
        }
        true
    }

    /// Doll `id` taken out of the world as her item and belongings, for `player` (in her dimension).
    fn pocketed(&self, host: &mut dyn ServerHost, id: u32, data: &DollData, player: &PlayerView) -> Vec<ItemStack> {
        let Some(doll) = doll_of(host, id) else { return Vec::new() };
        let post = posts::post_of(host, id, data);
        if data.xp > 0 {
            host.give_experience(player.uuid, data.xp);
        }
        forget(id);
        remove_entity(host, &player.dimension, id);
        let items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        let k = Known {
            doll,
            owner: player.uuid,
            items,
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
        posts::belongings_at(&k, post.as_ref())
    }

    pub(crate) fn pick_up(&self, host: &mut dyn ServerHost, id: u32, data: &DollData, player: &PlayerView) {
        let Some(doll) = doll_of(host, id) else { return };
        let post = posts::post_of(host, id, data);
        if data.xp > 0 {
            host.give_experience(player.uuid, data.xp);
        }
        forget(id);
        remove_entity(host, &player.dimension, id);
        let items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        let k = Known {
            doll,
            owner: player.uuid,
            items,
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
        give_or_drop(host, player, posts::belongings_at(&k, post.as_ref()));
    }

    /// A doll puts on the armour piece `stack` from its owner's hand, in its own slot of the last
    /// four; what was in that slot goes back to them.
    fn equip(&self, host: &mut dyn ServerHost, id: u32, data: &mut DollData, player: &PlayerView, stack: Option<&ItemStack>) {
        let Some(stack) = stack else { return };
        let part = goals::armour_part(&stack.item);
        if part.is_none() && &*stack.item != "minecraft:shield" {
            return;
        }
        if goals::chest_open() == Some(id) {
            return;
        }
        let mut items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        if items.len() < goals::ARMOUR_SLOTS {
            return;
        }
        if player.game_mode != 1 && host.take_items(&stack.item, 1) != 1 {
            return;
        }
        let mut piece = stack.clone();
        piece.count = 1;
        // Into that part's own slot: whatever was there comes out.
        let at = match part {
            Some(part) => goals::armour_slot(items.len(), part),
            None => goals::shield_slot(items.len()),
        };
        let old = items[at].replace(piece);
        if let Some(old) = old {
            for left in give_to_owner(host, player.uuid, vec![old]) {
                if let Some(slot) = items.iter_mut().find(|s| s.is_none()) {
                    *slot = Some(left);
                } else {
                    give_or_drop(host, player, vec![left]);
                }
            }
        }
        let short = stack.item.rsplit(':').next().unwrap_or("armour").replace('_', " ");
        say(host, id, data, 1, &format!("Wearing the {short}"));
        if let Some(at) = host.entity(id).and_then(|e| e.position(host)) {
            doll_sound(host, id, "minecraft:item.armor.equip_iron", at, 1.0, 1.0);
        }
        goals::put_inventory(id, items.clone());
        data.items = items;
        if let Some(doll) = doll_of(host, id) {
            remember(id, doll, data);
        }
    }

    /// Wakasagi takes the rod `rod` from `player`'s hand into her inventory, where she fishes with
    /// the first rod she has: the rod she had before comes back to them.
    fn give_rod(&self, host: &mut dyn ServerHost, id: u32, data: &mut DollData, player: &PlayerView, rod: &ItemStack) {
        if goals::chest_open() == Some(id) {
            return;
        }
        let mut items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        let old_at = items.iter().position(|s| s.as_ref().is_some_and(|s| &*s.item == "minecraft:fishing_rod"));
        let at = match old_at.or_else(|| items.iter().position(Option::is_none)) {
            Some(at) => at,
            None => {
                say(host, id, data, 1, "My inventory is full");
                return;
            }
        };
        if player.game_mode != 1 && host.take_items("minecraft:fishing_rod", 1) != 1 {
            return;
        }
        let mut new = rod.clone();
        new.count = 1;
        if let Some(old) = items[at].replace(new) {
            give_or_drop(host, player, vec![old]);
        }
        say(host, id, data, 1, "I'll fish with this one");
        if let Some(at) = host.entity(id).and_then(|e| e.position(host)) {
            doll_sound(host, id, "minecraft:entity.fishing_bobber.throw", at, 0.8, 1.0);
        }
        goals::put_inventory(id, items.clone());
        data.items = items;
        if let Some(doll) = doll_of(host, id) {
            remember(id, doll, data);
        }
    }

    /// A lead binds a Moscow doll to another doll: sneak and right-click Moscow with it, then
    /// right-click the other doll. Sneak and right-click a bound Moscow with it to set her free.
    /// Whether the click was this.
    fn bind(&self, host: &mut dyn ServerHost, id: u32, data: &mut DollData, player: &PlayerView) -> bool {
        let name = doll_of(host, id).map_or("", |d| d.name);
        if (name == goals::MOSCOW || name == goals::RUSSIA) && player.sneaking {
            if data.bound != 0 {
                data.bound = 0;
                goals::set_bound(id, None);
                say(host, id, data, 1, "Unbound: back to looking after you");
            } else {
                if let Ok(mut b) = BINDING.lock() {
                    b.insert(player.uuid, id);
                }
                say(host, id, data, 1, "Right-click one of your dolls with the lead to bind me to it");
            }
            click(host, id);
            return true;
        }
        let Some(moscow) = BINDING.lock().ok().and_then(|mut b| b.remove(&player.uuid)) else { return false };
        if moscow == id {
            return true;
        }
        let Some(uuid) = host.entity(id).and_then(|e| e.uuid(host)) else { return true };
        let holder = Holder::Entity(moscow);
        if !DOLL.has(host, holder).unwrap_or(false) {
            return true;
        }
        let mut m = DOLL.get(host, holder).unwrap_or_default();
        if m.owner != player.uuid {
            return true;
        }
        m.bound = uuid;
        goals::set_bound(moscow, Some(id));
        say(host, moscow, &m, 1, &format!("Bound to {name}: I'll follow it and carry what it can't"));
        let _ = DOLL.set(host, holder, m);
        click(host, id);
        true
    }

    /// Sneak and right-click a Moscow doll with a crafting table: she moves on to the next of her
    /// owner's placed dolls, which glows for a few seconds, and follows it from then on.
    fn next_bound(&self, host: &mut dyn ServerHost, id: u32, data: &mut DollData, player: &PlayerView) {
        let mut ids: Vec<u32> = KNOWN
            .lock()
            .map(|k| {
                k.iter()
                    .filter(|(other, k)| **other != id && k.owner == player.uuid && k.doll.name != goals::MOSCOW)
                    .map(|(other, _)| *other)
                    .collect()
            })
            .unwrap_or_default();
        ids.retain(|&other| host.entity(other).is_some());
        ids.sort_unstable();
        if ids.is_empty() {
            say(host, id, data, 1, "You have no other dolls out for me to follow");
            return;
        }
        let now = UUIDS.lock().ok().and_then(|u| u.get(&data.bound).copied());
        let at = now.and_then(|n| ids.iter().position(|&o| o == n)).map_or(0, |i| (i + 1) % ids.len());
        let next = ids[at];
        let Some(uuid) = host.entity(next).and_then(|e| e.uuid(host)) else { return };
        data.bound = uuid;
        goals::set_bound(id, Some(next));
        highlight(host, next);
        let name = doll_of(host, next).map_or("Doll", |d| d.name);
        say(host, id, data, 1, &format!("Following {name} ({} of {})", at + 1, ids.len()));
        click(host, id);
    }

    /// The doll bell. Sneak and ring it: every one of the ringer's dolls teleports to them and stands
    /// by. Ring it: a screen of their dolls, to tick which come, and ring from there.
    fn ring_bell(&self, host: &mut dyn ServerHost) -> Flow {
        let Some(player) = host.acting_player() else { return Flow::Continue };
        if !fresh_click(player.uuid) {
            return Flow::Cancel;
        }
        if !player.sneaking {
            PENDING_BELL.lock().ok().map(|mut p| p.push(player.uuid));
            return Flow::Cancel;
        }
        let ids = owned_dolls(player.uuid);
        self.recall(host, &player, ids);
        Flow::Cancel
    }

    /// The bell picker, for `player`'s dolls.
    fn open_bell(&self, host: &mut dyn ServerHost, player: u128) {
        let mut ids = owned_dolls(player);
        ids.truncate(BELL_MAX);
        if ids.is_empty() {
            host.action_bar(player, Text::literal("You have no dolls out to ring for"));
            return;
        }
        let left = BELL_LEFT.lock().ok().and_then(|l| l.get(&player).cloned()).unwrap_or_default();
        let items = bell_items(host, &ids, &left);
        let rows = (items.len() / 9).clamp(1, 6) as u8;
        let Some(window) = host.open_doll_view(player, rows, Text::literal("Doll bell: which dolls come back?"), items) else { return };
        BELL_OPEN.lock().ok().map(|mut b| b.insert(player, (window, ids)));
    }

    /// A click in the bell picker: a doll ticked or not, all or none, or the bell rung.
    fn bell_clicked(&self, host: &mut dyn ServerHost, player: u128, ids: &[u32], slot: i32, mode: i32) {
        let Ok(slot) = usize::try_from(slot) else { return };
        let buttons = ids.len().div_ceil(9).max(1) * 9;
        // Shift-click: the doll comes off the bell. One that is still about is back on it with its
        // next tick, so only a doll that is gone for good (dead, or lost) stays off.
        if mode == SHIFT_CLICK && slot < ids.len() {
            let id = ids[slot];
            if known(id).is_some_and(|k| k.owner == player) {
                forget(id);
            }
            BELL_LEFT.lock().ok().map(|mut l| l.get_mut(&player).map(|left| left.remove(&id)));
            self.open_bell(host, player);
            return;
        }
        {
            let Ok(mut all) = BELL_LEFT.lock() else { return };
            let left = all.entry(player).or_default();
            if slot < ids.len() {
                let id = ids[slot];
                if !left.remove(&id) {
                    left.insert(id);
                }
            } else if slot == buttons + BELL_ALL {
                left.clear();
            } else if slot == buttons + BELL_NONE {
                left.extend(ids.iter().copied());
            } else if slot != buttons + BELL_RING {
                return;
            }
        }
        if slot == buttons + BELL_RING {
            BELL_OPEN.lock().ok().map(|mut b| b.remove(&player));
            host.close_menu(player);
            let left = BELL_LEFT.lock().ok().and_then(|l| l.get(&player).cloned()).unwrap_or_default();
            let chosen: Vec<u32> = ids.iter().copied().filter(|id| !left.contains(id)).collect();
            if let Some(p) = host.server_players().into_iter().find(|p| p.uuid == player) {
                self.recall(host, &p, chosen);
            }
            return;
        }
        let left = BELL_LEFT.lock().ok().and_then(|l| l.get(&player).cloned()).unwrap_or_default();
        host.update_doll_view(player, bell_items(host, ids, &left));
        if let Some(p) = host.server_players().into_iter().find(|p| p.uuid == player) {
            player_sound(host, &p.dimension, "minecraft:ui.button.click", p.position, 0.4, 1.2);
        }
    }

    fn send_fx(&self, host: &mut dyn ServerHost, players: &[PlayerView]) {
        // Where each doll was in its own last tick: at the end of the server tick its level may not
        // be the one in place.
        let dolls: Vec<(u32, String, [f64; 3])> = SEEN
            .lock()
            .map(|s| s.iter().filter(|(_, s)| s.when.elapsed() < SEEN_FRESH).map(|(id, s)| (*id, s.dimension.clone(), s.at)).collect())
            .unwrap_or_default();
        let _ = &host;
        let shots = goals::shots_by_doll();
        let beams = goals::beams_by_doll();
        let swings = goals::swings();
        let riders = goals::riders();
        let missions = goals::missions();
        let favour: HashMap<u32, Shown> = FAVOUR_SHOWN.lock().map(|f| f.clone()).unwrap_or_default();
        let names: HashMap<u32, String> = NAMES_SHOWN.lock().map(|n| n.clone()).unwrap_or_default();
        let looks: HashMap<u32, (u8, bool)> = LOOKS_SHOWN.lock().map(|n| n.clone()).unwrap_or_default();
        for p in players {
            let near: std::collections::HashSet<u32> = dolls
                .iter()
                .filter(|(_, d, at)| *d == p.dimension && (0..3).map(|i| (at[i] - p.position[i]).powi(2)).sum::<f64>() < FX_RANGE * FX_RANGE)
                .map(|d| d.0)
                .collect();
            let quiet = near.is_empty() && !tend::any_player_shots(&p.dimension);
            if quiet && FX_QUIET.lock().is_ok_and(|q| q.contains(&p.uuid)) {
                continue;
            }
            let fx = net::Fx {
                shots: shots.iter().filter(|s| near.contains(&s.0) || tend::player_shot(s.0, &p.dimension)).map(|s| (s.1, s.2, s.3)).collect(),
                beams: beams.iter().filter(|b| near.contains(&b.0)).map(|b| (b.1, b.2)).collect(),
                swings: swings.iter().filter(|s| near.contains(&s.0)).copied().collect(),
                riders: riders.iter().filter(|r| near.contains(r)).copied().collect(),
                missions: missions.iter().filter(|m| near.contains(m)).copied().collect(),
                favour: near.iter().filter_map(|id| favour.get(id).map(|f| (*id, f.0, f.1, f.2, f.3, f.4))).collect(),
                names: near.iter().filter_map(|id| names.get(id).map(|n| (*id, n.clone()))).collect(),
                looks: near.iter().filter_map(|id| looks.get(id).map(|l| (*id, l.0, l.1))).collect(),
            };
            let _ = send_doll_packet(host, p.uuid, net::FX, &net::encode_fx(&fx));
            if let Ok(mut q) = FX_QUIET.lock() {
                if quiet {
                    q.insert(p.uuid);
                } else {
                    q.remove(&p.uuid);
                }
            }
        }
    }

    /// Dolls `ids` teleport to `player` and stand by.
    fn recall(&self, host: &mut dyn ServerHost, player: &PlayerView, ids: Vec<u32>) {
        let (mut came, mut coming) = (0, 0);
        let standing = if ids.iter().any(|id| tend::is_clone(*id)) { "" } else { ", on standby" };
        for (n, id) in ids.into_iter().enumerate() {
            let a = n as f64 * 2.4;
            let at = [player.position[0] + a.cos() * 0.8, player.position[1], player.position[2] + a.sin() * 0.8];
            if host.entity(id).is_some() {
                if teleport_mob(host, &player.dimension, id, at) {
                    came += 1;
                    stand_by(host, id, &player.dimension, at);
                }
                continue;
            }
            // A doll whose level isn't in place comes in its own next tick, if it is in the
            // player's dimension.
            if seen(id).is_some_and(|s| s.dimension != player.dimension) {
                continue;
            }
            // Left behind in a chunk that isn't loaded, it has no next tick: that is loaded for it.
            if seen(id).is_some_and(|s| s.when.elapsed() >= SEEN_FRESH) && call_far(host, id, player.uuid) {
                coming += 1;
                continue;
            }
            let to = player.dimension.clone();
            self.at_doll(
                host,
                id,
                ORDER_WAIT,
                Box::new(move |_: &Mod, host: &mut dyn ServerHost| {
                    if teleport_mob(host, &to, id, at) {
                        stand_by(host, id, &to, at);
                    }
                }),
            );
            coming += 1;
        }
        player_sound(host, &player.dimension, "minecraft:block.bell.use", player.position, 1.0, 1.4);
        let mut text = match came {
            0 if coming == 0 => "No dolls answered the bell".to_owned(),
            0 => String::new(),
            1 => format!("1 doll came back{standing}"),
            n => format!("{n} dolls came back{standing}"),
        };
        if coming > 0 {
            if !text.is_empty() {
                text.push_str(", ");
            }
            text.push_str(&format!("{coming} {} on the way", if coming == 1 { "doll" } else { "dolls" }));
        }
        host.action_bar(player.uuid, Text::literal(text));
    }

    /// Russia and Moscow pull what their owner's other dolls within 10 blocks carry into their own
    /// inventory (Moscow's stacks of 128), once a second: all but what those dolls keep when they
    /// empty themselves into a chest (armour, shield, torches, their first stack of food) and any
    /// doll they carry.
    fn pull_from_dolls(&self, host: &mut dyn ServerHost, id: u32, data: &mut DollData, moscow: bool) {
        if goals::chest_open() == Some(id) {
            return;
        }
        let name = if moscow { goals::MOSCOW } else { goals::RUSSIA };
        let Some(e) = host.entity(id) else { return };
        let (Some(a), Some(level)) = (e.position(host), e.level(host)) else { return };
        let dimension = level.dimension_id().to_owned();
        let others: Vec<u32> = KNOWN
            .lock()
            .map(|k| {
                k.iter()
                    .filter(|(o, k)| **o != id && k.owner == data.owner && k.doll.name != goals::RUSSIA && k.doll.name != goals::MOSCOW && k.doll.name != goals::JOON)
                    .map(|(o, _)| *o)
                    .collect()
            })
            .unwrap_or_default();
        let mut mine = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        let mut moved = 0;
        for target in others {
            if goals::chest_open() == Some(target) {
                continue;
            }
            let Some(t) = host.entity(target) else { continue };
            if !t.level(host).is_some_and(|l| l.dimension_id() == dimension) {
                continue;
            }
            let Some(b) = t.position(host) else { continue };
            if (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>() > PULL_RANGE * PULL_RANGE {
                continue;
            }
            let Some(mut theirs) = goals::inventory(target) else { continue };
            let n = theirs.len();
            let mut kept_food = false;
            let mut took = false;
            let their_name = doll_of(host, target).map_or("", |d| d.name);
            let mut back = HashMap::new();
            for (i, slot) in theirs.iter_mut().enumerate() {
                let Some(s) = slot.as_mut() else { continue };
                let first_food = !kept_food && goals::food_heal(&s.item).is_some();
                kept_food |= first_food;
                let kept = first_food
                    || kept_slot(n, i, &s.item)
                    || goals::armour_part(&s.item).is_some()
                    || &*s.item == "minecraft:shield"
                    || goals::is_doll_item(&s.item);
                if kept {
                    continue;
                }
                let held = holds_back(host, target, their_name, n, i, s, &mut back);
                if held >= s.count {
                    continue;
                }
                let max = slot_max(host, name, data, &s.item);
                let part = ItemStack { count: s.count - held, ..s.clone() };
                let left = held + store_some(&mut mine, &part, max);
                if left < s.count {
                    moved += 1;
                    took = true;
                    s.count = left;
                    if left == 0 {
                        *slot = None;
                    }
                }
            }
            if took {
                goals::put_inventory(target, theirs.clone());
                self.store_items(host, target, theirs, false);
            }
        }
        if moved == 0 {
            return;
        }
        say(host, id, data, 2, &format!("Took {moved} stacks from the dolls"));
        goals::put_inventory(id, mine.clone());
        data.items = mine;
    }

    fn switch_keep_rock(&self, host: &mut dyn ServerHost, uuid: u128, window: i32) {
        let Some((id, open_window)) = OPEN.lock().ok().and_then(|open| open.get(&uuid).copied()) else { return };
        if open_window != window {
            return;
        }
        let Some(doll) = doll_of(host, id) else { return };
        let Some((offset, view)) = GRID_OPEN.lock().ok().and_then(|g| g.get(&uuid).copied()) else { return };
        if !has_rock_switch(doll.name) {
            return;
        }
        let holder = Holder::Entity(id);
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        data.keep_rock = !data.keep_rock;
        goals::set_keep_rock(id, data.keep_rock);
        let layout = goals::MenuLayout { slots: view, offset, total: data.items.len() };
        let _ = DOLL.set(host, holder, data);
        let _ = doll_menu::refresh(host, uuid, id, window, layout, true);
        if let Some(at) = host.entity(id).and_then(|entity| entity.position(host)) {
            doll_sound(host, id, "minecraft:ui.button.click", at, 0.6, 1.0);
        }
    }

    /// Scroll the view without moving items out of the doll's storage.
    fn scroll_inventory(&self, host: &mut dyn ServerHost, player: u128, id: u32, window: i32, rows: i32) {
        if OPEN.lock().ok().and_then(|open| open.get(&player).copied()) != Some((id, window)) {
            return;
        }
        let Some(data) = DOLL.get(host, Holder::Entity(id)).ok() else { return };
        let size = data.items.len();
        let total = size.div_ceil(9);
        let Some((old_offset, view)) = GRID_OPEN.lock().ok().and_then(|grid| grid.get(&player).copied()) else { return };
        let top = (old_offset / 9) as i32 + rows;
        let top = top.clamp(0, total.saturating_sub(view / 9) as i32) as usize;
        SCROLL.lock().ok().map(|mut scroll| scroll.insert(player, top));
        let offset = top * 9;
        if offset == old_offset {
            return;
        }
        let switch = doll_of(host, id).is_some_and(|d| size > 0 && has_rock_switch(d.name));
        let layout = goals::MenuLayout { slots: view, offset, total: size };
        if !doll_menu::refresh(host, player, id, window, layout, switch) {
            debug(host, &format!("inventory {id}: could not scroll to row {}", top + 1));
            return;
        }
        GRID_OPEN.lock().ok().map(|mut grid| grid.insert(player, (offset, view)));
        if let Ok(mut views) = MENU_VIEWS.lock()
            && let Some(v) = views.get_mut(&player)
        {
            v.offset = offset;
        }
        let shown = format!("Rows {}-{} of {total}", top + 1, top + view / 9);
        host.action_bar(player, Text::literal(shown));
    }

    fn open_inventory(&self, host: &mut dyn ServerHost, player: u128, id: u32) {
        let holder = Holder::Entity(id);
        // A doll screen this player has no menu open for any more: its close was missed. Forgotten,
        // so it doesn't stop this one (its items went back to the player when it closed).
        if OPEN.lock().is_ok_and(|o| o.contains_key(&player)) && host.menu_contents(player).is_none() {
            debug(host, &format!("inventory {id}: a doll screen of this player's was left over; cleared"));
            doll_menu::release(host, player, None);
            OPEN.lock().ok().map(|mut o| o.remove(&player));
            GRID_OPEN.lock().ok().map(|mut g| g.remove(&player));
            MENU_VIEWS.lock().ok().map(|mut v| v.remove(&player));
        }
        // A doll held open while no player has a doll screen: the same.
        if goals::chest_open().is_some() && OPEN.lock().is_ok_and(|o| o.is_empty()) {
            debug(host, &format!("inventory {id}: doll {:?} was held open with no screen; released", goals::chest_open()));
            goals::set_chest_open(None);
        }
        let already = OPEN.lock().is_ok_and(|open| open.contains_key(&player));
        let has_data = DOLL.has(host, holder).unwrap_or(false);
        // One on a player's back has no jobs to hold still for its screen.
        let carried = worn::carried(id).is_some();
        if already || (goals::chest_open().is_some() && !carried) || !has_data {
            debug(host, &format!(
                "inventory {id}: not opened (screen already open {already}, doll held open {:?}, doll data {has_data})",
                goals::chest_open()
            ));
            return;
        }
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        let mut items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        // A Moscow doll short of the slots her level gives her (levelled while it was open) gets them.
        if let Some(doll) = doll_of(host, id)
            && grow_items(&mut items, slots_for(doll, &data))
        {
            data.items = items.clone();
            if worn::carried(id).is_none() {
                goals::put_inventory(id, items.clone());
            }
            let _ = worn::save(host, holder, data.clone());
        }
        let size = items.len();
        let name = doll_of(host, id).map_or("Doll", |d| d.name);
        // Its baubles, chips and switches are in its menu now: the screen is its storage alone.
        let switch = false;
        let joon = name == goals::JOON;
        // An inventory too long for the screen with the bauble grid under it (Russia's, Moscow's)
        // shows three rows at a time, scrolled with the mouse wheel. Joon has no grid: all six.
        let rows_total = size.div_ceil(9);
        let view_rows = rows_total.min(6);
        let scrolls = view_rows < rows_total;
        let top = if scrolls {
            SCROLL.lock().ok().and_then(|s| s.get(&player).copied()).unwrap_or(0).min(rows_total - view_rows)
        } else {
            0
        };
        let (offset, view) = (top * 9, view_rows * 9);
        let title = if scrolls {
            format!("{name} · {rows_total} rows · scroll")
        } else {
            name.to_owned()
        };
        let title = if data.phantom { title.replacen(name, tend_ui::PACK_TITLE, 1) } else { title };
        data.items = items;
        let layout = goals::MenuLayout { slots: view, offset, total: size };
        if DOLL.set(host, holder, data.clone()).is_err() { return; }
        let Some(window) = doll_menu::open(host, player, id, Text::literal(&title), layout, switch, mod_api::MenuReplace::CloseFirst) else { return };
        OPEN.lock().ok().map(|mut open| open.insert(player, (id, window)));
        GRID_OPEN.lock().ok().map(|mut grid| grid.insert(player, (offset, view)));
        OUTLINES_LOGGED.store(false, std::sync::atomic::Ordering::Relaxed);
        if name == goals::NITORI {
            let fe = goals::energy(id).unwrap_or(data.energy);
            host.action_bar(player, Text::literal(format!("Nitori: {fe} / {} FE · her battery slot (the middle bauble cell) and chips are in her menu", goals::energy_cap(id))));
        } else if size > goals::ARMOUR_SLOTS + 1 && !joon {
            host.action_bar(player, Text::literal(if name == goals::GRAND_GUIGNOL {
                "First row: to smelt · second row: smelted, take only · last 5: shield and armour"
            } else {
                "Last 4 slots: armour (helmet last) · the one before: shield · baubles: in her menu"
            }));
        }
        if let Ok(mut views) = MENU_VIEWS.lock() {
            views.insert(player, net::Menu { title, total: size, offset, view, empty: vec![false; view], switch_window: switch.then_some(window), big: Vec::new(), big_clicks: true, deep: false });
        }
        if carried {
            return;
        }
        goals::set_chest_open(Some(id));
        if let Some(doll) = doll_of(host, id) {
            remember(id, doll, &data);
        }
    }

    /// Moscow's ender chest tab: her owner's ender chest, in place of her screen.
    fn open_ender(&self, host: &mut dyn ServerHost, player: u128, doll: u32) {
        let Some(_) = doll_menu::open_ender(host, player, doll) else {
            debug(host, &format!("inventory {doll}: the ender chest would not open"));
            return;
        };
        if let Ok(mut views) = MENU_VIEWS.lock() {
            let view = net::Menu { title: doll_menu::ENDER_TITLE.into(), total: 0, offset: 0, view: 27, empty: vec![false; 27], switch_window: None, big: Vec::new(), big_clicks: true, deep: false };
            views.insert(player, view);
        }
    }

    /// A doll's 4x4 bauble grid on a screen of its own (Russia's and Moscow's have no room under
    /// their inventories, and any doll's opens this way when right-clicked with a bauble).
    fn open_baubles(&self, host: &mut dyn ServerHost, player: u128, id: u32) {
        let holder = Holder::Entity(id);
        if OPEN.lock().is_ok_and(|o| o.contains_key(&player))
            || BAUBLE_OPEN.lock().is_ok_and(|o| o.contains_key(&player) || o.values().any(|(d, _)| *d == id))
            || !DOLL.has(host, holder).unwrap_or(false)
        {
            return;
        }
        let name = doll_of(host, id).map_or("Doll", |d| d.name);
        let title = Text::literal(format!("{name}: baubles"));
        let layout = goals::MenuLayout { slots: 0, offset: 0, total: 0 };
        let Some(window) = doll_menu::open(host, player, id, title, layout, false, mod_api::MenuReplace::CloseFirst) else { return };
        BAUBLE_OPEN.lock().ok().map(|mut open| open.insert(player, (id, window)));
    }

    /// What a doll's inventory holds now, from the chest screen or its own goals: saved with it.
    /// Saved in the doll's own next tick if its level isn't in place now.
    fn store_items(&self, host: &mut dyn ServerHost, id: u32, items: Vec<Option<ItemStack>>, from_chest: bool) {
        self.at_doll(host, id, SAVE_WAIT, Box::new(move |m: &Mod, host: &mut dyn ServerHost| m.store_items_now(host, id, items, from_chest)));
    }

    fn store_items_now(&self, host: &mut dyn ServerHost, id: u32, items: Vec<Option<ItemStack>>, from_chest: bool) {
        let holder = Holder::Entity(id);
        if !DOLL.has(host, holder).unwrap_or(false) {
            debug(host, &format!("inventory {id}: changed, but the doll is gone"));
            return;
        }
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        data.items = items;
        if doll_of(host, id).is_some_and(|d| d.name == goals::MOSCOW) {
            let max = moscow_stack(&data);
            compact(&mut data.items, max);
            goals::put_inventory(id, data.items.clone());
        }
        if from_chest {
            debug(host, &format!("inventory {id}: chest closed, {} stacks", data.items.iter().flatten().count()));
            goals::put_inventory(id, data.items.clone());
        }
        if let Some(doll) = doll_of(host, id) {
            remember(id, doll, &data);
        }
        let _ = DOLL.set(host, holder, data);
    }
}

/// `canCollectRange`: Russia takes an item within two blocks.
const COLLECT_RANGE_SQR: f64 = 4.0;
/// How far round the doll it follows a storage doll (Russia, Moscow) goes for dropped items.
const FOLLOWED_ITEM_RANGE: f64 = 20.0;
/// How far a storage doll pulls items from its owner's other dolls.
const PULL_RANGE: f64 = 10.0;

/// How many of its own ticks pass between Russia's looks for dropped items.
static TRAMPLES: Mutex<Vec<(u32, [i32; 3])>> = Mutex::new(Vec::new());

static COLLECT_TICKS: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);

struct ItemDropView {
    id: u32,
    position: [f64; 3],
    stack: ItemStack,
    pickup_delay: i32,
}

fn nearby_items(
    host: &dyn Host,
    level: mod_api::LevelRef,
    min: [f64; 3],
    max: [f64; 3],
) -> Vec<ItemDropView> {
    level.entities_in(host, min, max).unwrap_or_default()
        .into_iter()
        .filter_map(|entity| {
            let item = host.item_entity(entity)?;
            Some(ItemDropView {
                id: entity.id(),
                position: entity.position(host)?,
                stack: ItemStack::from_game(host, &item.stack(host)?)?,
                pickup_delay: item.pickup_delay(host)?,
            })
        }).collect()
}

fn update_drop(host: &mut dyn ServerHost, id: u32, stack: ItemStack) -> bool {
    let Some(entity) = host.entity(id) else { return false };
    if stack.count == 0 {
        return entity.remove(host, mod_api::RemovalReason::Discarded);
    }
    let Some(item) = host.item_entity(entity) else { return false };
    let Some(stack) = stack.to_game(host) else { return false };
    item.set_stack(host, stack) == Ok(true)
}

/// The blocks Nitori has to build with that she carries fewer than a stack of: taken out of the
/// chests beside her anchor into her inventory. Whether she took any.
fn nitori_pull(host: &mut dyn ServerHost, level: mod_api::LevelRef, chests: &[([i32; 3], Direction)], id: u32, items: &mut [Option<ItemStack>]) -> bool {
    use mod_api::{HostTransaction, ITEMS};
    let mut wanted: Vec<String> = Vec::new();
    for job in goals::jobs(id) {
        let block = job.state.split('[').next().unwrap_or(&job.state).to_owned();
        if !wanted.contains(&block) {
            wanted.push(block);
        }
    }
    let mut took = false;
    for item in wanted {
        let max = max_stack_size(host, &item).unwrap_or(64);
        let have: u32 = items.iter().flatten().filter(|s| s.item == item).map(|s| s.count).sum();
        let mut want = max.saturating_sub(have);
        for (pos, face) in chests {
            if want == 0 {
                break;
            }
            let Some(from) = level.capability(host, &ITEMS, *pos, Some(*face)) else { continue };
            for index in 0..from.size(host) {
                if want == 0 {
                    break;
                }
                let Some(resource) = from.resource(host, index) else { continue };
                if resource.item().id(host) != item {
                    continue;
                }
                // Room in her inventory: a stack of it with space, else an empty slot.
                let slot = items.iter().position(|s| s.as_ref().is_some_and(|s| s.item == item && s.count < max))
                    .or_else(|| items.iter().position(Option::is_none));
                let Some(slot) = slot else { return took };
                let room = items[slot].as_ref().map_or(max, |s| max - s.count).min(want);
                let came = host.transaction(|host, tx| Ok::<_, ()>(from.extract(host, tx, index, &resource, room))).unwrap_or(0);
                if came == 0 {
                    continue;
                }
                match &mut items[slot] {
                    Some(s) => s.count += came,
                    empty => *empty = Some(ItemStack::new(&item, came)),
                }
                want -= came.min(want);
                took = true;
            }
        }
    }
    took
}

fn deposit(
    host: &mut dyn ServerHost,
    level: mod_api::LevelRef,
    pos: [i32; 3],
    face: Direction,
    mut stack: ItemStack,
) -> Option<ItemStack> {
    use mod_api::{HostTransaction, ItemResource, ITEMS};
    let Some(item) = stack.to_game(host) else { return Some(stack) };
    let Some(handler) = level.capability(host, &ITEMS, pos, Some(face)) else { return Some(stack) };
    let resource = ItemResource::of(&item);
    let accepted = host.transaction(|host, tx| {
        Ok::<_, ()>(handler.insert_any(host, tx, &resource, stack.count))
    }).unwrap_or(0);
    stack.count -= accepted;
    (stack.count != 0).then_some(stack)
}

/// `EntityDollAICollectItem`, the part a mob's goals cannot do: finds the nearest dropped item Russia
/// has room for, for its goal to walk to, and takes whatever is within reach into its inventory.
/// The stacks it took come back as a count.
fn collect(host: &mut dyn ServerHost, id: u32, moscow: bool, around: Option<[f64; 3]>) -> u32 {
    let due = COLLECT_TICKS.lock().is_ok_and(|mut ticks| {
        let n = ticks.entry(id).or_default();
        *n = (*n + 1) % 5;
        *n == 0
    });
    if !due {
        return 0;
    }
    let Some(entity) = host.entity(id) else { return 0 };
    let (Some(at), Some(level)) = (entity.position(host), entity.level(host)) else {
        return 0;
    };
    let dimension = level.dimension_id();
    let mut found = nearby_items(
        host,
        level,
        [at[0] - 16.0, at[1] - 8.0, at[2] - 16.0],
        [at[0] + 16.0, at[1] + 8.0, at[2] + 16.0],
    );
    // A storage doll also goes for what lies within 20 blocks of the doll it follows.
    if let Some(c) = around {
        let r = FOLLOWED_ITEM_RANGE;
        for item in nearby_items(host, level, [c[0] - r, c[1] - r, c[2] - r], [c[0] + r, c[1] + r, c[2] + r]) {
            let d2: f64 = (0..3).map(|i| (item.position[i] - c[i]).powi(2)).sum();
            if d2 <= r * r && !found.iter().any(|f| f.id == item.id) {
                found.push(item);
            }
        }
    }
    let holder = Holder::Entity(id);
    let mut data = DOLL.get(host, holder).unwrap_or_default();
    // What it carries now, not what was last saved: a save behind it would lose all since.
    if let Some(live) = goals::inventory(id) {
        data.items = live;
    }
    let name = doll_of(host, id).map_or("", |d| d.name);
    // While its owner has it open, what Russia carries is the chest screen's.
    let can_take = goals::chest_open() != Some(id);
    let mut taken = Vec::new();
    let mut nearest: Option<(f64, [f64; 3])> = None;
    for item in found {
        if item.stack.count == 0 || goals::is_doll_item(&item.stack.item) {
            continue;
        }
        let max = slot_max(host, name, &data, &item.stack.item);
        if picked_room(name, &data.items, &item.stack, max) == 0 {
            continue;
        }
        let d = item.position;
        let d2 = (d[0] - at[0]).powi(2) + (d[1] - at[1]).powi(2) + (d[2] - at[2]).powi(2);
        let reach = if goals::wears(id, "alice_dolls:item_magnet_bauble") { 36.0 } else { COLLECT_RANGE_SQR };
        if can_take && d2 <= reach && item.pickup_delay == 0 {
            let mut items = data.items.clone();
            if moscow {
                compact(&mut items, max);
            }
            let left = store_picked(name, &mut items, &item.stack, max);
            let mut rest = item.stack.clone();
            rest.count = left;
            // Only once the item on the ground is changed does Russia have it: nothing is copied.
            if update_drop(host, item.id, rest) {
                taken.push((item.stack.item.to_string(), item.stack.count - left));
                data.items = items;
            }
            continue;
        }
        if nearest.is_none_or(|(n, _)| d2 < n) {
            nearest = Some((d2, d));
        }
    }
    // With nothing to fetch, the nearest experience orb: it walks over, and takes it in once it is
    // within reach (`absorb_xp`).
    let target = nearest.map(|(_, d)| d).or_else(|| {
        let orbs = host.experience_orbs(dimension, [at[0] - 16.0, at[1] - 8.0, at[2] - 16.0], [at[0] + 16.0, at[1] + 8.0, at[2] + 16.0]);
        nearest_point(at, orbs.iter().map(|o| o.position))
    });
    goals::set_item_target(id, target);
    if taken.is_empty() {
        return 0;
    }
    doll_sound(host, id, "minecraft:entity.item.pickup", at, 0.2, 2.0);
    for (item, count) in &taken {
        let short = item.strip_prefix("minecraft:").unwrap_or(item);
        say(host, id, &data, 3, &format!("{short} x{count}"));
    }
    goals::put_inventory(id, data.items.clone());
    if let Some(doll) = doll_of(host, id) {
        remember(id, doll, &data);
    }
    let _ = DOLL.set(host, holder, data);
    u32::try_from(taken.len()).unwrap_or(u32::MAX)
}

/// Summons the doll of item `taken` for `owner` at `at` in `dimension`, with everything the item
/// carries, and `setup` given its data before it is stored: the doll's id, or None when it is no
/// doll's item or there is no room there.
fn spawn_doll(
    host: &mut dyn ServerHost,
    owner: u128,
    dimension: &str,
    at: [f64; 3],
    taken: &ItemStack,
    setup: impl FnOnce(&mut DollData),
) -> Option<u32> {
    let doll = doll_for_item(if taken.item == LONDON_ITEM { SHANGHAI_ITEM } else { &taken.item })?;
    let (favour, form_level) = favour_in(taken);
    let items = items_in(taken, slots_at(doll, favour, form_level));
    let id = host.summon(dimension, KIND, at, doll_nbt(doll))?;
    let mut data = DollData {
        owner,
        items,
        baubles: baubles_in(taken),
        extensions: extensions_in(taken),
        anchor: nearest_anchor(dimension, owner, at),
        favour,
        form_level,
        // Alice, Yukari, Joon and Satori follow from the moment they are placed, and only follow.
        mode: if follow_only(doll.name) { goals::FOLLOW } else { goals::STANDBY },
        trades: joon::trades_from_item(taken.container()),
        filter: filter_in(taken).0,
        whitelist: filter_in(taken).1,
        tag: tag_in(taken).unwrap_or_else(new_tag),
        nickname: name_in(doll, taken),
        ..DollData::default()
    };
    setup(&mut data);
    goals::set_level(id, favour_level(data.favour).0);
    if data.standby_at.is_some() {
        goals::set_standby_at(id, data.standby_at);
    }
    remember(id, doll, &data);
    tell_state(id, &data);
    goals::put_inventory(id, data.items.clone());
    let _ = DOLL.set(host, Holder::Entity(id), data);
    Some(id)
}

/// Whether `player` may open and work the menu of the doll with `data`.
pub(crate) fn may_open(player: u128, data: &DollData) -> bool {
    data.owner == player || tend::worn_by(player)
}

/// What a doll put down from her item's menu does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PutDown {
    /// This mode.
    Mode(u8),
    /// Off to this player with her trades: Joon.
    Visit(u128),
}

/// Dolls to put down from their items' menus, in their level's tick: the player, her carrier.
static PUT_DOWNS: Mutex<Vec<(u128, u32, PutDown)>> = Mutex::new(Vec::new());

pub(crate) fn put_down(player: u128, carrier: u32, then: PutDown) {
    PUT_DOWNS.lock().ok().filter(|q| q.len() < 64).map(|mut q| q.push((player, carrier, then)));
}

/// A block and a half ahead of someone at `at` facing `yaw`.
fn ahead(at: [f64; 3], yaw: f32) -> [f64; 3] {
    let turn = f64::from(yaw).to_radians();
    [at[0] - turn.sin() * 1.5, at[1], at[2] + turn.cos() * 1.5]
}

impl Mod {
    /// The doll whose item's menu is carrier `id`'s, put down in front of `player`.
    fn put_down_now(&self, host: &mut dyn ServerHost, player: u128, id: u32, then: PutDown) {
        let Some(p) = host.server_players().into_iter().find(|p| p.uuid == player) else { return };
        if worn::carried(id) != Some(player) {
            return;
        }
        let Some(doll) = doll_of(host, id) else { return };
        if let Some((label, max)) = doll_limit(doll.name)
            && active_like(player, doll.name) >= max
            && !host.player_stacks(player).get(36).cloned().flatten().is_some_and(|s| s.item == "minecraft:wooden_axe")
        {
            host.action_bar(player, Text::literal(format!("{label} : you can only have {max} out at once")));
            return;
        }
        use mod_api::HostBlockStates;
        // In front of them, or where they stand with a wall there.
        let front = ahead(p.position, p.yaw);
        let clear = host.level(&p.dimension).is_some_and(|level| {
            (0..2).all(|up| {
                let pos = [front[0].floor() as i32, front[1].floor() as i32 + up, front[2].floor() as i32];
                level.block_state(host, pos).and_then(|s| host.block_states().replaceable(s)) == Some(true)
            })
        });
        let at = if clear { front } else { p.position };
        // The item goes first, so she and what she carries are never in two places.
        let Some(taken) = worn::take_out(host, id) else {
            host.action_bar(player, Text::literal(format!("{} : I'm not where you opened me any more", doll.name)));
            return;
        };
        let new = spawn_doll(host, player, &p.dimension, at, &taken, |data| {
            if let PutDown::Mode(mode) = then
                && !follow_only(doll.name)
            {
                data.mode = mode;
            }
        });
        let Some(new) = new else {
            give_or_drop(host, &p, vec![taken]);
            host.action_bar(player, Text::literal(format!("{} : there is no room here", doll.name)));
            return;
        };
        let data = DOLL.get(host, Holder::Entity(new)).unwrap_or_default();
        match then {
            PutDown::Mode(_) => host.action_bar(player, Text::literal(format!("{} : {}", doll.name, mode_name(data.mode)))),
            PutDown::Visit(to) => self.start_visit(host, new, &data, to),
        }
    }

    /// Alice's name box: the one doll ticked in `player`'s panel of their dolls takes `name` ("" takes
    /// her name away), if she is a small doll or a Goliath.
    fn alice_rename(&self, host: &mut dyn ServerHost, player: u128, name: &str) {
        let Some(panel) = ALICE_OPEN.lock().ok().and_then(|a| a.get(&player).cloned()) else { return };
        if panel.stored_view || panel.sending {
            return;
        }
        let tell = |host: &mut dyn ServerHost, text: &str| host.action_bar(player, Text::literal(format!("Alice Doll : {text}")));
        let ticked: Vec<u32> = panel.ids.iter().copied().filter(|id| panel.ticked.contains(id)).collect();
        let [id] = ticked[..] else {
            tell(host, "tick one doll for me to name");
            return;
        };
        let Some(k) = known(id).filter(|k| k.owner == player) else { return };
        if panel.self_name && id == panel.alice {
            tend::named(host, player, id);
            return;
        }
        if !nameable(k.doll) {
            tell(host, &format!("{} keeps the name she has", k.doll.name));
            return;
        }
        let name = clean_nickname(name);
        if name == k.nickname {
            return;
        }
        // The panel shows it at once; the doll takes it in her own tick, wherever she is.
        if let Ok(mut known) = KNOWN.lock()
            && let Some(k) = known.get_mut(&id)
        {
            k.nickname = name.clone();
        }
        let shown = if name.is_empty() { format!("{} has no name now", k.doll.name) } else { format!("named {}", titled(k.doll.name, &name)) };
        tell(host, &shown);
        self.at_doll(
            host,
            id,
            ORDER_WAIT,
            Box::new(move |_: &Mod, host: &mut dyn ServerHost| {
                let holder = Holder::Entity(id);
                if !DOLL.has(host, holder).unwrap_or(false) {
                    return;
                }
                let mut data = DOLL.get(host, holder).unwrap_or_default();
                if data.owner != player {
                    return;
                }
                data.nickname = name;
                if let Some(doll) = doll_of(host, id) {
                    remember(id, doll, &data);
                }
                let _ = worn::save(host, holder, data);
            }),
        );
        let items = alice_items(host, player, &panel);
        host.update_doll_view(player, items);
    }

    /// Places a doll from its item.
    fn place_doll(&self, host: &mut dyn ServerHost, event: &mut UseOnEvent<'_>) -> Flow {
        let item = event.stack.item().id(host);
        if item.starts_with("alice_dolls:") {
            debug(host, &format!("use_item_on {item} at {:?} face {:?}", event.pos, event.face));
        }
        let Some(doll) = doll_for_item(&item) else {
            return Flow::Continue;
        };
        let Some(player) = host.acting_player() else {
            debug(host, &format!("  {item}: no acting player"));
            return Flow::Continue;
        };
        if let Some((label, max)) = doll_limit(doll.name)
            && active_like(player.uuid, doll.name) >= max
            && !host.carried_stack(-106).is_some_and(|s| s.item == "minecraft:wooden_axe" && s.count > 0)
        {
            let text = format!("{label} : you can only have {max} out at once");
            host.action_bar(player.uuid, Text::literal(text));
            return Flow::Cancel;
        }
        let at = [
            f64::from(event.pos[0] + event.face[0]) + 0.5,
            f64::from(event.pos[1] + event.face[1]),
            f64::from(event.pos[2] + event.face[2]) + 0.5,
        ];
        // What it carried when it was picked up comes back with it. The item goes first, so a doll
        // and its inventory are never in two places.
        let Some(stack) = ItemStack::from_game(host, event.stack) else {
            return Flow::Cancel;
        };
        if tend::is_hers(&stack) {
            host.action_bar(player.uuid, Text::literal("Alice Doll : I stay with you"));
            return Flow::Cancel;
        }
        // Placing a doll uses it up, in creative as in survival.
        if !take_placed(host, player.uuid, event.hand, event.stack) {
            debug(host, &format!("  {item}: could not take it from the player's hand"));
            return Flow::Cancel;
        }
        let taken = stack;
        let summoned = spawn_doll(host, player.uuid, &player.dimension, at, &taken, |_| {});
        debug(host, &format!("  {item}: summon in {} at {at:?} -> {summoned:?}", player.dimension));
        let Some(_) = summoned else {
            // Back where it came from, which it has just left room in.
            let mut back = taken.clone();
            back.count = 1;
            give_or_drop(host, &player, vec![back]);
            let text = format!("{} : there is no room here", doll.name);
            host.action_bar(player.uuid, Text::literal(text));
            return Flow::Cancel;
        };
        // In creative the game puts a used item back once the click is done: it is taken again
        // on the next tick, so a placed doll is used up there too.
        if host.player(player.uuid).and_then(|p| p.is_creative(host)) == Some(true)
            && let Ok(mut later) = CREATIVE_TAKE.lock()
        {
            let left = mod_api::ItemPlace::PlayerHand { player: player.uuid, hand: event.hand }
                .stack(host)
                .filter(|s| s.item().id(host) == item)
                .map_or(0, |s| s.count());
            later.push((player.uuid, event.hand, item.clone(), left));
            if let Ok(mut placed) = CREATIVE_PLACED.lock() {
                placed.insert(player.uuid, (item.clone(), std::time::Instant::now()));
            }
        }
        let text = format!("{} : Activation successful!", doll.name);
        host.action_bar(player.uuid, Text::literal(text));
        Flow::Cancel
    }

    /// A doll from before 0.43, which was a chicken: it becomes a doll mob where it stands, with
    /// everything it had.
    fn convert_legacy(&self, host: &mut dyn ServerHost, id: u32) {
        let holder = Holder::Entity(id);
        if !DOLL.has(host, holder).unwrap_or(false) {
            return;
        }
        let Some(doll) = doll_of(host, id) else { return };
        let Some((dimension, at)) =
            host.entity(id).and_then(|e| Some((e.level(host)?.dimension_id().to_owned(), e.position(host)?)))
        else {
            return;
        };
        let data = DOLL.get(host, holder).unwrap_or_default();
        let items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        let Some(new) = host.summon(&dimension, KIND, at, doll_nbt(doll)) else {
            debug(host, &format!("doll {id} ({}): could not become a doll mob yet", doll.name));
            return;
        };
        forget(id);
        remove_entity(host, &dimension, id);
        let data = DollData { items, ..data };
        goals::set_level(new, favour_level(data.favour).0);
        remember(new, doll, &data);
        tell_state(new, &data);
        goals::put_inventory(new, data.items.clone());
        let _ = DOLL.set(host, Holder::Entity(new), data);
        debug(host, &format!("doll {id} ({}) was a chicken: now {new}", doll.name));
    }

    /// A right-click with an item aimed at a Goliath's body, which the small box it stands on misses.
    fn use_doll_item(&self, host: &mut dyn ServerHost, event: &mut UseItemEvent<'_>) -> Flow {
        let item = event.stack.item().id(host);
        if item == DOLL_BELL {
            return self.ring_bell(host);
        }
        let armour = goals::armour_part(&item).is_some();
        if !armour && !["minecraft:chest", DOLL_CORE, "minecraft:book", "minecraft:lead"].contains(&item.as_str()) {
            return Flow::Continue;
        }
        let Some(player) = host.acting_player() else { return Flow::Continue };
        let Some(stack) = ItemStack::from_game(host, event.stack) else { return Flow::Continue };
        match goliath_in_sight(host, &player) {
            Some(id) => self.interact_doll(host, id, Some(&item), Some(&stack)),
            None => Flow::Continue,
        }
    }

}

impl Mod {
    /// Every two seconds, each Nitori out: her power charged from her battery and kept with her,
    /// and her owner's client told where she is (for the blocks round her to build). The blocks
    /// her owner's client sent are hers to build.
    fn nitori_tick(&self, host: &mut dyn ServerHost) {
        for (player, id, jobs) in nitori::take_jobs() {
            let Some(k) = known(id).filter(|k| k.owner == player && k.doll.name == goals::NITORI) else { continue };
            let _ = k;
            let Some(at) = host.entity(id).and_then(|e| e.position(host)) else { continue };
            let near = |p: &[i32; 3]| (0..3).map(|i| (f64::from(p[i]) + 0.5 - at[i]).powi(2)).sum::<f64>() <= nitori::JOB_RANGE * nitori::JOB_RANGE;
            let jobs = jobs.into_iter().filter(|(p, _)| near(p)).map(|(at, state)| goals::BuildJob { at, state }).collect();
            goals::set_jobs(id, jobs);
        }
        if NITORI_TICKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 40 != 0 {
            return;
        }
        let nitoris: Vec<u32> = KNOWN
            .lock()
            .map(|k| k.iter().filter(|(_, k)| k.doll.name == goals::NITORI).map(|(id, _)| *id).collect())
            .unwrap_or_default();
        for id in nitoris {
            if host.entity(id).is_some() {
                self.nitori_charge(host, id);
            }
        }
    }

    fn nitori_charge(&self, host: &mut dyn ServerHost, id: u32) {
        let holder = Holder::Entity(id);
        let Ok(mut data) = DOLL.get(host, holder) else { return };
        let Some(entity) = host.entity(id) else { return };
        let had = goals::energy(id).unwrap_or(data.energy);
        let spent = NITORI_LAST.lock().ok().and_then(|l| l.get(&id).copied()).map_or(0, |last| last.saturating_sub(had));
        let mut fe = had;
        let mut cap = goals::NITORI_FE;
        let mut changed = false;
        // A battery in an old battery cell (the first, then the last) moves to the middle one.
        for old in [0, goals::BAUBLE_SLOTS - 1] {
            if old != NITORI_BATTERY
                && data.baubles.len() > NITORI_BATTERY.max(old)
                && data.baubles[NITORI_BATTERY].is_none()
                && data.baubles[old].as_ref().is_some_and(|s| !goals::is_bauble(&s.item) && pe::kind(&s.item).is_none())
            {
                data.baubles[NITORI_BATTERY] = data.baubles[old].take();
                changed = true;
            }
        }
        let owner_tags = host
            .players()
            .server_players()
            .into_iter()
            .find(|p| p.uuid() == data.owner)
            .and_then(|p| p.entity().tags(host))
            .unwrap_or_default();
        goals::set_stretch(id, goals::stretch_of(&owner_tags));
        // A PE Generator in her slots: filled, and filling.
        if pe::step(id, &mut data.baubles, &mut data.items, 2) {
            changed = true;
        }
        // On a Doll Charger: its PE fills her generator.
        let on_charger = match (entity.position(host), entity.level(host)) {
            (Some(at), Some(level)) => {
                let feet = [at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32];
                [feet, [feet[0], feet[1] - 1, feet[2]]]
                    .iter()
                    .any(|p| level.block(host, *p).map(|k| k.id(host)).as_deref() == Some(DOLL_CHARGER))
            }
            _ => false,
        };
        if pe::from_charger(host, id, &mut data.baubles, on_charger) {
            changed = true;
        }
        // Her power is her battery's: what she spent comes out of it, and nothing comes back by
        // itself. With no battery she has only what is left in her.
        let battery = data.baubles.get(NITORI_BATTERY).cloned().flatten();
        if let Some(battery) = &battery {
            match nitori::settle(host, battery, spent, 0) {
                Some((now, most, back)) => {
                    fe = now;
                    cap = most.max(1);
                    if back.as_ref() != Some(battery) {
                        data.baubles[NITORI_BATTERY] = back;
                        changed = true;
                    }
                }
                None => {
                    fe = 0;
                    if data.owner != 0 && nitori::warn_once(id, &battery.item) {
                        host.action_bar(data.owner, Text::literal(format!("Nitori Doll : {} holds no power for me", battery.item)));
                    }
                }
            }
        }
        // A Doll Charger she stands on (or in: it's a pad) fills her battery, or her own store.
        if fe < cap
            && let (Some(at), Some(level)) = (entity.position(host), entity.level(host))
        {
            let feet = [at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32];
            for pos in [feet, [feet[0], feet[1] - 1, feet[2]]] {
                if level.block(host, pos).map(|k| k.id(host)).as_deref() != Some(DOLL_CHARGER) {
                    continue;
                }
                let want = (cap - fe).min(goals::NITORI_CHARGE);
                if let Some(energy) = level.capability(host, &mod_api::ENERGY, pos, Some(Direction::Up)) {
                    use mod_api::HostTransaction;
                    let got = host.transaction(|host, tx| Ok::<_, ()>(energy.extract(host, tx, want))).unwrap_or(0).min(want);
                    match data.baubles.get(NITORI_BATTERY).cloned().flatten() {
                        Some(b) => {
                            if let Some((now, most, back)) = nitori::settle(host, &b, 0, got) {
                                fe = now;
                                cap = most.max(1);
                                data.baubles[NITORI_BATTERY] = back;
                                changed = true;
                            }
                        }
                        None => fe += got,
                    }
                }
                break;
            }
        }
        goals::set_energy(id, fe);
        goals::set_energy_cap(id, cap);
        NITORI_LAST.lock().ok().map(|mut l| l.insert(id, fe));
        let viewer = OPEN.lock().ok().and_then(|o| o.iter().find(|(_, (d, _))| *d == id).map(|(p, _)| *p)).or_else(|| panel::viewer(id));
        if let Some(owner) = viewer
            && let Ok(mut shown) = NITORI_SHOWN.lock()
        {
            shown.insert(owner, (fe, cap));
        }
        if fe != data.energy {
            data.energy = fe;
            changed = true;
        }
        if changed {
            if let Some(items) = goals::inventory(id) {
                data.items = items;
            }
            if DOLL.set(host, holder, data.clone()).is_ok()
                && let Some(doll) = doll_of(host, id)
            {
                remember(id, doll, &data);
            }
        }
        // Not while she is driven: her owner's client would look over the placement for nothing.
        if data.enabled
            && data.owner != 0
            && !goals::driven(id)
            && let (Some(at), Some(level)) = (entity.position(host), entity.level(host))
        {
            let dimension = level.dimension_id().to_owned();
            send_doll_packet(host, data.owner, net::NITORI_AT, &net::encode_nitori_at(id, &dimension, at));
        }
    }
}

/// Server ticks counted, for Nitori's every two seconds.
static NITORI_TICKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn receive_doll_packet(channel: &str, data: &[u8]) {
    match channel {
        net::FX => {
            if let Some(fx) = net::decode_fx(data)
                && let Ok(mut c) = CLIENT_FX.lock()
            {
                *c = Some((fx, Instant::now()));
            }
        }
        net::MENU => {
            if let Ok(menu) = net::decode_menu(data)
                && let Ok(mut c) = CLIENT_MENU.lock()
            {
                if menu.is_some() {
                    OUTLINES_LOGGED.store(false, std::sync::atomic::Ordering::Relaxed);
                }
                *c = menu;
            }
        }
        net::SIGHT => summons::client_told(data.first() == Some(&1)),
        net::WORN => {
            if let Some(worn) = net::decode_worn(data)
                && let Ok(mut c) = CLIENT_WORN.lock()
            {
                let mut pacified = HashMap::new();
                *c = worn
                    .into_iter()
                    .map(|(player, items)| {
                        let first = items.iter().find(|i| doll_for_item(i.trim_end_matches(WORN_PACIFIED)).is_some());
                        pacified.insert(player.clone(), first.is_some_and(|i| i.ends_with(WORN_PACIFIED)));
                        (player, items.iter().map(|i| doll_for_item(i.trim_end_matches(WORN_PACIFIED))).collect())
                    })
                    .collect();
                CLIENT_WORN_PACIFIED.lock().ok().map(|mut p| *p = pacified);
            }
        }
        net::JOON => joon_ui::receive(data),
        net::SATORI => satori_ui::receive(data),
        net::NITORI_AT => nitori::receive_at(data),
        net::REMOTE => remote::receive_state(data),
        net::POSSESS => possess::receive(data),
        net::TEND => tend::receive(data),
        net::TEND_VIEW => {
            if data.is_empty() {
                tend_ui::receive_close();
            } else {
                tend_ui::receive(data);
            }
        }
        net::TEND_PE => tend::receive_pe(data),
        net::TEND_STANCE => tend::receive_stance(data),
        net::TEND_GLIDE => tend::receive_glide(data),
        net::GAPS => {
            if let Ok(id) = <[u8; 4]>::try_from(data)
                && let Ok(mut g) = CLIENT_GAPS.lock()
            {
                *g = Some(u32::from_le_bytes(id));
            }
        }
        net::NITORI_FE => {
            if let Ok(mut c) = CLIENT_NITORI_FE.lock() {
                *c = net::decode_nitori_fe(data);
            }
        }
        net::PHOTO => {
            if let Some((eye, yaw, pitch)) = net::decode_photo(data)
                && let Ok(mut p) = CLIENT_PHOTOS.lock()
                && p.len() < 4
            {
                p.push(goals::Photo { doll: 0, eye, yaw, pitch });
            }
        }
        _ => {}
    }
}


struct DollPacket(&'static str);

impl mod_api::IPayloadHandler for DollPacket {
    fn handle(&self, bytes: mod_api::PayloadBytes, context: &mut dyn mod_api::IPayloadContext)
        -> Result<(), mod_api::PayloadHandleError>
    {
        if self.0 == net::SCROLL {
            if let Ok(player) = context.player()
                && let Some(rows) = net::decode_scroll(&bytes.0)
                && let Ok(mut scrolled) = SCROLLED.lock()
                && scrolled.len() < 64
            {
                scrolled.push((player.uuid(), rows));
            }
        } else if self.0 == net::NAME {
            if let Ok(player) = context.player() {
                naming::received(player.uuid(), &bytes.0);
            }
        } else if self.0 == net::ITEM_MENU {
            if let Ok(player) = context.player()
                && let [low, high] = bytes.0[..]
            {
                worn::ask_item(player.uuid(), usize::from(u16::from_le_bytes([low, high])));
            }
        } else if self.0 == net::PANEL {
            if let Ok(player) = context.player()
                && let [slot, shift, right] = bytes.0[..]
            {
                panel::clicked(player.uuid(), usize::from(slot), shift != 0, right != 0);
            }
        } else if self.0 == net::ENDER {
            if let Ok(player) = context.player()
                && let Ok(mut enders) = ENDERS.lock()
                && enders.len() < 64
            {
                enders.push(player.uuid());
            }
        } else if self.0 == net::OPEN_BACK {
            if let Ok(player) = context.player() {
                tend::ask(player.uuid(), bytes.0.first() == Some(&DOLL_ONLY));
            }
        } else if self.0 == net::BIG_CLICK {
            if let Ok(player) = context.player()
                && let Some((slot, right, shift)) = net::decode_big_click(&bytes.0)
                && let Ok(mut clicks) = BIG_CLICKS.lock()
                && clicks.len() < 64
            {
                clicks.push((player.uuid(), slot, right, shift));
            }
        } else if self.0 == net::ROCK_SWITCH {
            if let Ok(player) = context.player()
                && let Ok(window) = <[u8; 4]>::try_from(bytes.0.as_slice())
                && let Ok(mut switched) = SWITCHED.lock()
                && switched.len() < 64
            {
                switched.insert(player.uuid(), i32::from_le_bytes(window));
            }
        } else if self.0 == net::JOON_ACT {
            if let Ok(player) = context.player()
                && let Some(act) = net::decode_joon_act(&bytes.0)
                && let Ok(mut acts) = joon_play::ACTS.lock()
                && acts.len() < 256
            {
                acts.push((player.uuid(), act));
            }
        } else if self.0 == net::TEND_ACT {
            if let Ok(player) = context.player() {
                tend::acted(player.uuid(), &bytes.0);
            }
        } else if self.0 == net::TEND_FIRE {
            if let Ok(player) = context.player() {
                if bytes.0.is_empty() {
                    tend::fire(player.uuid());
                } else {
                    tend::charge(player.uuid(), &bytes.0);
                }
            }
        } else if self.0 == net::SATORI_ACT {
            if let Ok(player) = context.player()
                && let Some(act) = net::decode_satori_act(&bytes.0)
            {
                satori::act(player.uuid(), act);
            }
        } else if self.0 == net::NITORI_JOBS {
            if let Ok(player) = context.player()
                && let Some((id, jobs)) = net::decode_jobs(&bytes.0)
            {
                nitori::receive_jobs(player.uuid(), id, jobs);
            }
        } else if self.0 == net::REMOTE_INPUT {
            if let Ok(player) = context.player()
                && let Some(input) = net::decode_remote_input(&bytes.0)
            {
                if input.menu && possess::menu_asked(player.uuid()) {
                    return Ok(());
                }
                if !(input.leave && context.server_host().is_ok_and(|host| possess::leave_asked(host, player.uuid()))) {
                    remote::receive_input(player.uuid(), input);
                }
            }
        } else if context.client_host().is_ok() {
            receive_doll_packet(self.0, &bytes.0);
        }
        Ok(())
    }
}

fn doll_pipeline(path: &str) -> mod_api::Identifier {
    mod_api::Identifier::parse(&format!("alice_dolls_native:{path}")).unwrap()
}

fn doll_quad(
    host: &dyn ClientHost,
    draw: &mut dyn mod_api::WorldDrawContext,
    at: [f64; 3],
    sprite: &str,
    corners: [[f32; 3]; 4],
    uv: [f32; 4],
    rgba: [u8; 4],
) {
    let Ok(pipeline) = host.render_assets().render_pipeline(&doll_pipeline(sprite)) else { return };
    let corners = corners.map(|corner| [0, 1, 2].map(|i| at[i] + f64::from(corner[i])));
    let [u0, v0, u1, v1] = uv.map(|value| value / 16.0);
    let color = u32::from_be_bytes([rgba[3], rgba[0], rgba[1], rgba[2]]);
    let quad = mod_api::PipelineQuad::new(corners, [[u0, v0], [u0, v1], [u1, v1], [u1, v0]], color);
    let _ = draw.pipeline_quads(pipeline, &[quad]);
}

fn send_doll_packet(host: &mut dyn ServerHost, uuid: u128, channel: &str, bytes: &[u8]) {
    if let Some(player) = host.player(uuid) {
        let _ = player.send_payload(host, &mod_api::PayloadId(channel.into()), mod_api::PayloadBytes(bytes.to_vec()));
    }
}

    /// A doll item that carries an inventory lists it, as a shulker box does.
    fn doll_tooltip(host: &dyn ClientHost, event: &mut TooltipEvent<'_>) {
        let Some(stack) = ItemStack::from_game(host, event.stack) else { return };
        if worn::has_shulk_chip(&stack) {
            let line = "§7Right-click her in a slot to open her menu";
            event.lines.push((host.text_from_legacy(line).unwrap_or_else(|_| Text::literal(line)), u32::MAX));
        }
        // Its extension parts by name, not the stack that holds them.
        let held: Vec<(u8, ItemStack)> = stack
            .container()
            .iter()
            .flat_map(|(i, s)| if *i == EXTENSIONS_IN_ITEM { s.container().to_vec() } else { vec![(*i, s.clone())] })
            .collect();
        for (_, s) in held.iter().take(TOOLTIP_STACKS) {
            let line = format!("§7{} x{}", item_label(&s.item), s.count);
            event.lines.push((host.text_from_legacy(&line).unwrap_or_else(|_| Text::literal(&line)), u32::MAX));
        }
        if held.len() > TOOLTIP_STACKS {
            let line = format!("§7§oand {} more...", held.len() - TOOLTIP_STACKS);
            event.lines.push((host.text_from_legacy(&line).unwrap_or_else(|_| Text::literal(&line)), u32::MAX));
        }
    }

struct DollItem;

impl mod_api::ItemPart for DollItem {
    fn item_subscribed(&self) -> &'static [Option<mod_api::HookId>] {
        &[Some(mod_api::HookId::UseOn), Some(mod_api::HookId::Tooltip)]
    }

    fn use_on(&self, host: HostSide<'_>, event: &mut UseOnEvent<'_>) -> Option<InteractionResult> {
        let HostSide::Server(host) = host else { return None };
        handled(Mod.place_doll(host, event))
    }

    fn tooltip(&self, host: &dyn ClientHost, event: &mut TooltipEvent<'_>) {
        doll_tooltip(host, event);
    }
}

struct DollTool;

impl mod_api::ItemPart for DollTool {
    fn item_subscribed(&self) -> &'static [Option<mod_api::HookId>] {
        &[Some(mod_api::HookId::UseItem), Some(mod_api::HookId::DamageItem)]
    }

    /// Her lance never wears.
    fn damage_item(&self, host: &mut dyn ServerHost, event: &mut mod_api::DamageItemEvent<'_>) -> Flow {
        if event.stack.item().id(host) == tend_lance::LANCE_ITEM {
            event.amount = 0;
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn use_item(&self, host: HostSide<'_>, event: &mut UseItemEvent<'_>) -> Option<InteractionResult> {
        let HostSide::Server(host) = host else { return None };
        if event.hand == mod_api::Hand::Main
            && let Some(stack) = ItemStack::from_game(host, event.stack)
            && tend_lance::used(host, event.player, &stack)
        {
            return Some(InteractionResult::Success);
        }
        if event.hand == mod_api::Hand::Main && tend::blink(host, event.player, event.stack) {
            return Some(InteractionResult::Success);
        }
        let now = worn::TICKS.load(std::sync::atomic::Ordering::Relaxed);
        backs::eye_used(host, event.stack, event.hand, event.player, now);
        handled(Mod.use_doll_item(host, event))
    }
}

static PLAYER_IDS: LazyLock<Mutex<HashMap<u32, u128>>> = LazyLock::new(Default::default);

fn remember_attack(event: &LivingIncomingDamageEvent<'_>) {
        let (Ok(victim), Ok(attacker)) = (u32::try_from(event.entity), u32::try_from(event.source.causing)) else {
            return;
        };
        if victim == attacker || event.container.new_damage() <= 0.0 {
            return;
        }
        let player_of = |id: u32| PLAYER_IDS.lock().ok().and_then(|ids| ids.get(&id).copied());
        // One doll hurting another, or a player, is no grudge: dolls don't fall out among themselves.
        if known(attacker).is_some() {
            return;
        }
        let foe = match player_of(attacker) {
            Some(uuid) => goals::Foe::Player(uuid),
            None => goals::Foe::Mob(attacker),
        };
        if event.kind == KIND
            && let Some(k) = known(victim)
        {
            if foe != goals::Foe::Player(k.owner) {
                goals::doll_hurt_by(victim, foe);
            }
        } else if event.kind == "minecraft:player"
            && let Some(owner) = player_of(victim)
        {
            goals::owner_hurt_by(owner, foe);
        }
    }

fn handled(result: Flow) -> Option<InteractionResult> {
    (result == Flow::Cancel).then_some(InteractionResult::SuccessServer)
}

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn creative_slot(&self, _: &mut dyn ServerHost, event: &mut mod_api::CreativeSlotEvent<'_>) -> Flow {
        if refuses_creative_slot(event.player, event.slot, event.item, event.count) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn register(&self, reg: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        doll_menu::register(reg);
        let _ = BELL_TICKETS.set(reg.register_ticket_controller("bell", true));
        reg.register_key_mapping(
            mod_api::KeyRegistration::new(BACK_KEY, "key.keyboard.b")
                .label("key.alice_dolls_native.open_back")
                .context(mod_api::KeyConflictContext::InGame),
        );
        reg.register_key_mapping(
            mod_api::KeyRegistration::new(DOLL_KEY, "key.keyboard.n")
                .label("key.alice_dolls_native.open_doll")
                .context(mod_api::KeyConflictContext::InGame),
        );
        for doll in DOLLS.iter() {
            let item = reg.item_key(doll.item);
            reg.item_part(item, DollItem);
        }
        for id in [
            DOLL_BELL, DOLL_CORE, "minecraft:chest", "minecraft:book", "minecraft:lead",
            "minecraft:turtle_helmet", tend_lance::LANCE_ITEM,
        ] {
            let item = reg.item_key(id);
            reg.item_part(item, DollTool);
        }
        for material in ["leather", "chainmail", "iron", "golden", "diamond", "netherite"] {
            for piece in ["helmet", "chestplate", "leggings", "boots"] {
                let item = reg.item_key(&format!("minecraft:{material}_{piece}"));
                reg.item_part(item, DollTool);
            }
        }
        let mut handlers = reg.payload_handlers();
        let mut payloads = handlers.registrar("1");
        for channel in [net::SCROLL, net::ROCK_SWITCH, net::ENDER] {
            payloads.play_to_server(mod_api::PayloadId(channel.into()), std::sync::Arc::new(DollPacket(channel)));
        }
        // Optional: a client still joins a server from before 0.43.3, which hasn't got it (and
        // then leaves Moscow's clicks to the game, see `big_clicks`).
        payloads.optional().play_to_server(mod_api::PayloadId(net::BIG_CLICK.into()), std::sync::Arc::new(DollPacket(net::BIG_CLICK)));
        for channel in [net::FX, net::MENU, net::PHOTO] {
            payloads.play_to_client(mod_api::PayloadId(channel.into()), Some(std::sync::Arc::new(DollPacket(channel))));
        }
        // What is worn on the back: optional both ways, so a client without it still joins.
        payloads.optional().play_to_client(mod_api::PayloadId(net::SIGHT.into()), Some(std::sync::Arc::new(DollPacket(net::SIGHT))));
        payloads.optional().play_to_client(mod_api::PayloadId(net::WORN.into()), Some(std::sync::Arc::new(DollPacket(net::WORN))));
        payloads.optional().play_to_server(mod_api::PayloadId(net::OPEN_BACK.into()), std::sync::Arc::new(DollPacket(net::OPEN_BACK)));
        // Joon's screens: optional, so a client without it still joins.
        payloads.optional().play_to_client(mod_api::PayloadId(net::JOON.into()), Some(std::sync::Arc::new(DollPacket(net::JOON))));
        payloads.optional().play_to_server(mod_api::PayloadId(net::JOON_ACT.into()), std::sync::Arc::new(DollPacket(net::JOON_ACT)));
        // Satori's screen: optional both ways, so a client without it still joins.
        payloads.optional().play_to_client(mod_api::PayloadId(net::SATORI.into()), Some(std::sync::Arc::new(DollPacket(net::SATORI))));
        payloads.optional().play_to_server(mod_api::PayloadId(net::SATORI_ACT.into()), std::sync::Arc::new(DollPacket(net::SATORI_ACT)));
        // Nitori's building: optional both ways, so a client without it still joins.
        payloads.optional().play_to_client(mod_api::PayloadId(net::NITORI_AT.into()), Some(std::sync::Arc::new(DollPacket(net::NITORI_AT))));
        payloads.optional().play_to_client(mod_api::PayloadId(net::NITORI_FE.into()), Some(std::sync::Arc::new(DollPacket(net::NITORI_FE))));
        payloads.optional().play_to_server(mod_api::PayloadId(net::NITORI_JOBS.into()), std::sync::Arc::new(DollPacket(net::NITORI_JOBS)));
        // The Remote Controller: optional both ways, so a client without it still joins.
        payloads.optional().play_to_client(mod_api::PayloadId(net::REMOTE.into()), Some(std::sync::Arc::new(DollPacket(net::REMOTE))));
        payloads.optional().play_to_server(mod_api::PayloadId(net::REMOTE_INPUT.into()), std::sync::Arc::new(DollPacket(net::REMOTE_INPUT)));
        // A doll's menu: optional both ways, so a client without it still joins.
        payloads.optional().play_to_server(mod_api::PayloadId(net::PANEL.into()), std::sync::Arc::new(DollPacket(net::PANEL)));
        payloads.optional().play_to_server(mod_api::PayloadId(net::ITEM_MENU.into()), std::sync::Arc::new(DollPacket(net::ITEM_MENU)));
        payloads.optional().play_to_server(mod_api::PayloadId(net::NAME.into()), std::sync::Arc::new(DollPacket(net::NAME)));
        payloads.optional().play_to_client(mod_api::PayloadId(net::GAPS.into()), Some(std::sync::Arc::new(DollPacket(net::GAPS))));
        payloads.optional().play_to_client(mod_api::PayloadId(net::TEND.into()), Some(std::sync::Arc::new(DollPacket(net::TEND))));
        for ch in [net::TEND_VIEW, net::TEND_PE, net::TEND_STANCE, net::TEND_GLIDE, net::KICK_B, net::POSSESS] {
            payloads.optional().play_to_client(mod_api::PayloadId(ch.into()), Some(std::sync::Arc::new(DollPacket(ch))));
        }
        for ch in [net::TEND_ACT, net::TEND_FIRE, net::TEND_FLY] {
            payloads.optional().play_to_server(mod_api::PayloadId(ch.into()), std::sync::Arc::new(DollPacket(ch)));
        }
    }

    /// Marisa's stars and Reimu's amulets, as danmaku facing the camera: a star a yellow glow with a
    /// white core, an amulet a red talisman.
    fn register_render_pipelines(&self, _: &mod_api::RegistrationContext, event: &mut mod_api::RegisterRenderPipelinesEvent<'_>) {
        for path in ["light", "small", "talisman"] {
            let shader = mod_api::Identifier::parse("alice_dolls_native:danmaku").unwrap();
            let texture = mod_api::Identifier::parse(&format!("thkaguyamod:entity/shot/{path}")).unwrap();
            event.pipelines.push(mod_api::RenderPipeline::new(
                doll_pipeline(path), shader, mod_api::PipelineBlend::Translucent,
                mod_api::WorldDepth::Tested,
            ).textured(mod_api::PipelineTexture::Sprite(texture)));
        }
        // Eirin's star: Touhou Items' grey star danmaku, tinted red.
        let shader = mod_api::Identifier::parse("alice_dolls_native:danmaku").unwrap();
        let texture = mod_api::Identifier::parse("thkaguyamod:item/star_shot").unwrap();
        event.pipelines.push(mod_api::RenderPipeline::new(
            doll_pipeline("star_shot"), shader, mod_api::PipelineBlend::Translucent,
            mod_api::WorldDepth::Tested,
        ).textured(mod_api::PipelineTexture::Sprite(texture)));
    }

    fn submit_custom_geometry(&self, host: &dyn ClientHost, event: &mut SubmitCustomGeometryEvent<'_>) {
        remote::draw_aim(host, &mut *event.draw);
        let shots = shots_shown();
        let beams = beams_shown();
        let marked = HIGHLIGHT
            .lock()
            .ok()
            .and_then(|h| *h)
            .filter(|(_, at)| at.elapsed() < HIGHLIGHT_FOR)
            .and_then(|(id, at)| Some((host.entity(id)?.position(host)?, at.elapsed().as_secs_f64())));
        if shots.is_empty() && beams.is_empty() && marked.is_none() {
            return;
        }
        let Some(camera) = host.camera() else { return };
        let (yaw, pitch) = (f64::from(camera.yaw).to_radians(), f64::from(camera.pitch).to_radians());
        let forward = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
        let right = [-yaw.cos(), 0.0, -yaw.sin()];
        let up = [
            right[1] * forward[2] - right[2] * forward[1],
            right[2] * forward[0] - right[0] * forward[2],
            right[0] * forward[1] - right[1] * forward[0],
        ];
        let draw = &mut *event.draw;
        let partial = f64::from(event.view.partial_tick);
        // The doll a Moscow doll is now following: a green light bobbing over it.
        if let Some((at, t)) = marked {
            let centre = [at[0], at[1] + 1.3 + (t * 4.0).sin() * 0.1, at[2]];
            for (half, rgba) in [(0.45, [80u8, 255, 120, 200]), (0.2, [255, 255, 255, 255])] {
                    let corner = |a: f64, b: f64| [0, 1, 2].map(|i| (right[i] * a + up[i] * b) as f32 * half as f32);
                    let corners = [corner(-1.0, 1.0), corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0)];
                    doll_quad(host, draw, centre, "light", corners, [0.0, 0.0, 8.0, 16.0], rgba);
            }
        }
        // Marisa's beam: a ribbon turned to the camera, a yellow glow round a white core, cut
        // across the middle of the light shot so it glows across its width and runs its length.
        let mut ribbons: Vec<([f64; 3], [f64; 3], [(f64, [u8; 4]); 2])> =
            beams.into_iter().map(|(from, to)| (from, to, [(0.4, [255, 220, 70, 170]), (0.16, [255, 255, 255, 240])])).collect();
        // Eirin's arrow of regeneration: a short one in that potion's pink, white within.
        ribbons.extend(shots.iter().filter(|s| s.0 == 5).map(|(_, at, was)| {
            let head = [0, 1, 2].map(|i| was[i] + (at[i] - was[i]) * partial);
            let d = [0, 1, 2].map(|i| at[i] - was[i]);
            let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
            ([0, 1, 2].map(|i| head[i] - d[i] / n * 1.1), head, [(0.2, [225, 100, 190, 210]), (0.07, [255, 255, 255, 255])])
        }));
        for (from, to, colours) in ribbons {
            let v = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
            let side = [v[1] * forward[2] - v[2] * forward[1], v[2] * forward[0] - v[0] * forward[2], v[0] * forward[1] - v[1] * forward[0]];
            let n = (side[0] * side[0] + side[1] * side[1] + side[2] * side[2]).sqrt();
            if n < 1e-6 {
                continue;
            }
            for (half, rgba) in colours {
                let s = side.map(|c| c / n * half);
                let a = [-s[0], -s[1], -s[2]];
                let b = [v[0] - s[0], v[1] - s[1], v[2] - s[2]];
                let c = [v[0] + s[0], v[1] + s[1], v[2] + s[2]];
                let d = s;
                let f = |p: [f64; 3]| p.map(|x| x as f32);
                    doll_quad(host, draw, from, "light", [f(a), f(b), f(c), f(d)], [0.0, 7.5, 8.0, 8.5], rgba);
                    doll_quad(host, draw, from, "light", [f(d), f(c), f(b), f(a)], [8.0, 7.5, 0.0, 8.5], rgba);
            }
        }
        for (kind, at, was) in shots {
            if kind == 5 {
                continue;
            }
            let centre = [0, 1, 2].map(|i| was[i] + (at[i] - was[i]) * partial);
            // Touhou Items Mod's own danmaku: Marisa's a yellow star-light, Reimu's a red talisman.
            // Patchouli's orb: a big violet glow round a white core.
            let quads: &[(&str, [f32; 4], f64, [u8; 4])] = if kind == 3 {
                // Eirin's: a red star in a soft red glow.
                &[
                    ("light", [0.0, 0.0, 8.0, 16.0], 0.5, [255, 60, 70, 150]),
                    ("star_shot", [0.0, 0.0, 16.0, 16.0], 0.3, [255, 60, 70, 255]),
                ]
            } else if kind == 4 {
                // Aya's: a small green one in its glow.
                &[
                    ("light", [0.0, 0.0, 8.0, 16.0], 0.38, [70, 230, 110, 170]),
                    ("small", [6.0, 0.0, 8.0, 16.0], 0.2, [190, 255, 200, 255]),
                ]
            } else if kind == 2 {
                &[
                    ("light", [0.0, 0.0, 8.0, 16.0], 0.8, [170, 90, 255, 220]),
                    ("light", [0.0, 0.0, 8.0, 16.0], 0.35, [255, 255, 255, 255]),
                ]
            } else if kind == 0 {
                &[
                    ("light", [0.0, 0.0, 8.0, 16.0], 0.45, [255, 220, 60, 210]),
                    ("light", [0.0, 0.0, 8.0, 16.0], 0.22, [255, 255, 255, 255]),
                    ("small", [6.0, 0.0, 8.0, 16.0], 0.18, [255, 255, 255, 255]),
                ]
            } else {
                &[("talisman", [0.0, 0.0, 2.0, 16.0], 0.3, [255, 255, 255, 255])]
            };
            for &(sprite, uv, half, rgba) in quads {
                    let corner = |a: f64, b: f64| [0, 1, 2].map(|i| (right[i] * a + up[i] * b) as f32 * half as f32);
                    let corners = [corner(-1.0, 1.0), corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0)];
                    doll_quad(host, draw, centre, sprite, corners, uv, rgba);
            }
        }
    }

    /// `EntityAliceDoll.interact`: what a right-click does depends on who, and with what.
    fn entity_interact(&self, host: HostSide<'_>, event: &mut EntityInteractEvent<'_>) -> Option<InteractionResult> {
        let HostSide::Server(host) = host else { return None };
        if event.kind != KIND {
            return None;
        }
        let stack = event.stack.and_then(|stack| ItemStack::from_game(host, stack));
        let held = stack.as_ref().map(|stack| stack.item.as_str());
        let id = u32::try_from(event.entity).ok()?;
        // A phantom clone has no menu and can't be picked up.
        if tend::is_clone(id) {
            return Some(InteractionResult::SuccessServer);
        }
        // A click the doll leaves to another mod (Yukari's empty-handed click, Yukari Gaps' travel
        // screen) is left unclaimed, so that mod's own hook gets it.
        if matches!(self.interact_doll(host, id, held, stack.as_ref()), Flow::Continue)
            && known(id).is_some_and(|k| k.doll.name == goals::YUKARI)
        {
            return None;
        }
        // Whatever the doll made of it, its body is not tamed, sat down or fed.
        Some(InteractionResult::SuccessServer)
    }

    /// A doll's menu and void filter, in Touhou Little Maid's look.
    fn screen_render_background(&self, host: &dyn ClientHost, event: &mut mod_api::ScreenRenderBackgroundEvent<'_>) {
        panel::draw_maid(host, event.draw, event.screen);
    }

    /// Joon's screen (the mod's own); and the outlines of a doll's armour and shield slots, where
    /// they are empty, as vanilla draws them in the player's own inventory and Touhou Little Maid
    /// in its maid's.
    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        self.draw_screen(host, event);
        draw_swap(host, event.draw, event.screen);
    }

    /// Typing on Joon's screen goes into her item search.
    fn screen_char_typed_pre(&self, host: &dyn ClientHost, event: &mut mod_api::ScreenCharTypedPreEvent<'_>) -> Flow {
        if naming::typed(host, event.screen, event.c) {
            return Flow::Cancel;
        }
        if tend_ui::ours(host, event.screen.id) {
            tend_ui::typed(event.c);
            return Flow::Cancel;
        }
        if satori_ui::ours(host, event.screen.id) {
            satori_ui::typed(event.c);
            return Flow::Cancel;
        }
        if !joon_ui::ours(host, event.screen.id) {
            return Flow::Continue;
        }
        joon_ui::typed(event.c);
        Flow::Cancel
    }

    fn screen_mouse_button_released_pre(&self, host: &dyn ClientHost, event: &mut mod_api::ScreenMouseButtonReleasedPreEvent<'_>) -> Flow {
        if naming::released(host, event.screen, event.button) { Flow::Cancel } else { Flow::Continue }
    }

    fn screen_mouse_dragged_pre(&self, host: &dyn ClientHost, event: &mut mod_api::ScreenMouseDraggedPreEvent<'_>) -> Flow {
        if naming::dragged(host, event.screen, event.button) {
            return Flow::Cancel;
        }
        if tend_ui::ours(host, event.screen.id) || satori_ui::ours(host, event.screen.id) || joon_ui::ours(host, event.screen.id) {
            return Flow::Cancel;
        }
        if on_doll_screen(host, event.screen) { Flow::Cancel } else { Flow::Continue }
    }

    fn screen_key_pressed_pre(&self, host: &dyn ClientHost, event: &mut mod_api::ScreenKeyPressedPreEvent<'_>) -> Flow {
        if tend_ui::ours(host, event.screen.id) {
            if event.key == "key.keyboard.escape" {
                return Flow::Continue;
            }
            tend_ui::key(event.key);
            return Flow::Cancel;
        }
        if satori_ui::ours(host, event.screen.id) {
            if event.key == "key.keyboard.escape" {
                return Flow::Continue;
            }
            satori_ui::key(event.key);
            return Flow::Cancel;
        }
        // On Joon's screen every key but Escape is hers: the inventory key doesn't close it.
        if joon_ui::ours(host, event.screen.id) {
            if event.key == "key.keyboard.escape" {
                return Flow::Continue;
            }
            joon_ui::key(event.key);
            return Flow::Cancel;
        }
        joon_ui::released("key.keyboard.left.shift");
        if naming::key(host, event.screen, event.key, event.modifiers) {
            return Flow::Cancel;
        }
        let k = event.key.strip_prefix("key.keyboard.").unwrap_or("");
        let moves_items = matches!(k, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "f" | "q");
        if moves_items && on_doll_screen(host, event.screen) { Flow::Cancel } else { Flow::Continue }
    }

    fn screen_key_released_pre(&self, host: &dyn ClientHost, event: &mut mod_api::ScreenKeyReleasedPreEvent<'_>) -> Flow {
        joon_ui::released(event.key);
        let ours = tend_ui::ours(host, event.screen.id) || satori_ui::ours(host, event.screen.id) || joon_ui::ours(host, event.screen.id);
        if ours && event.key != "key.keyboard.escape" { Flow::Cancel } else { Flow::Continue }
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut mod_api::ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if let Some((r, _, doll)) = swap_button(host, event.screen)
            && over(r, event.screen.mouse)
        {
            if event.button == 0 {
                CLIENT_SWAP.lock().ok().map(|mut s| *s = Some(doll));
            }
            return Flow::Cancel;
        }
        if event.button == 1
            && event.modifiers & 1 == 0
            && let Some(slot) = doll_slot_under(host, event.screen)
        {
            CLIENT_ITEM.lock().ok().map(|mut s| *s = Some(slot));
            return Flow::Cancel;
        }
        if tend_ui::ours(host, event.screen.id) {
            tend_ui::pressed(event.screen.rect, event.screen.mouse, event.button);
            return Flow::Cancel;
        }
        if satori_ui::ours(host, event.screen.id) {
            satori_ui::pressed(event.screen.rect, event.screen.mouse, event.button);
            return Flow::Cancel;
        }
        if joon_ui::ours(host, event.screen.id) {
            joon_ui::pressed(event.screen.rect, event.screen.mouse, event.button, event.modifiers & 1 != 0 || joon_ui::shift_held());
            return Flow::Cancel;
        }
        if naming::pressed(host, event.screen, event.button, event.modifiers) {
            return Flow::Cancel;
        }
        if let Some(button) = panel::button_at(host, event.screen) {
            if event.button <= 1 {
                CLIENT_PANEL.lock().ok().filter(|c| c.len() < 16).map(|mut c| c.push((button as u8, event.modifiers & 1 != 0, event.button == 1)));
            }
            return Flow::Cancel;
        }
        if on_doll_screen(host, event.screen) {
            if event.button == 0
                && let Some(view) = CLIENT_MENU.lock().ok().and_then(|v| v.clone())
                && tend_ui::pack_pressed(&view.title, event.screen.rect, event.screen.mouse)
            {
                return Flow::Cancel;
            }
            let now = Instant::now();
            let last = LAST_PRESS.lock().ok().and_then(|mut l| l.replace(now));
            // A second press this soon is a double-click: it gathers matching stacks.
            if event.button > 1 || last.is_some_and(|t| now.duration_since(t) < DOUBLE_CLICK) {
                return Flow::Cancel;
            }
            if let Some(view) = CLIENT_MENU.lock().ok().and_then(|v| v.clone())
                && (view.deep || view.title.starts_with(goals::MOSCOW))
                && view.view > 0
            {
                if view.big_clicks
                    && let Some(click) = moscow_click(&view, event.screen, event.button == 1, event.modifiers & 1 != 0)
                {
                    CLIENT_BIG.lock().ok().filter(|c| c.len() < 16).map(|mut c| c.push(click));
                    return Flow::Cancel;
                }
            }
        }
        let Some(view) = CLIENT_MENU.lock().ok().and_then(|view| view.clone()) else { return Flow::Continue };
        let Some(window) = view.switch_window else { return Flow::Continue };
        let screen = event.screen;
        if !matches!(event.button, 0 | 1)
            || !screen.menu.is_some_and(|menu| menu.starts_with("alice_dolls_native:inventory_"))
            || screen.title.is_none_or(|title| host.text_string(title).ok().as_deref() != Some(&view.title))
        {
            return Flow::Continue;
        }
        let slot = switch_slot(view.view);
        let x = screen.rect[0] + 8.0 + 18.0 * (slot % 9) as f32;
        let y = screen.rect[1] + 18.0 + 18.0 * (slot / 9) as f32;
        if (x..x + 16.0).contains(&screen.mouse[0]) && (y..y + 16.0).contains(&screen.mouse[1]) {
            if let Ok(mut pending) = CLIENT_SWITCH.lock() {
                *pending = Some(window);
            }
            return Flow::Cancel;
        }
        Flow::Continue
    }

    /// The mouse wheel over a doll screen that scrolls: a row up or down.
    fn screen_mouse_scrolled_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseScrolledPreEvent<'_>) -> Flow {
        if tend_ui::ours(host, event.screen.id) {
            tend_ui::scrolled(event.screen.rect, event.screen.mouse, event.scroll[1]);
            return Flow::Cancel;
        }
        if satori_ui::ours(host, event.screen.id) {
            satori_ui::scrolled(event.screen.rect, event.screen.mouse, event.scroll[1]);
            return Flow::Cancel;
        }
        if joon_ui::ours(host, event.screen.id) {
            joon_ui::scrolled(event.screen.rect, event.screen.mouse, event.scroll[1]);
            return Flow::Cancel;
        }
        let Some(view) = CLIENT_MENU.lock().ok().and_then(|v| v.clone()) else { return Flow::Continue };
        let scrolls = view.view < view.total;
        if !scrolls || event.screen.title.is_none_or(|t| host.text_string(t).ok().as_deref() != Some(view.title.as_str())) || event.scroll[1] == 0.0 {
            return Flow::Continue;
        }
        let rows = if event.scroll[1] > 0.0 { -1 } else { 1 };
        // To the server, which keeps the screen: sent on the next client tick.
        if let Ok(mut s) = CLIENT_SCROLL.lock() {
            *s = (*s + rows).clamp(-3, 3);
        }
        Flow::Cancel
    }

    /// Aya's photos worth keeping: a screenshot each, as the original saved.
    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        joon_ui::tick(host);
        satori_ui::tick(host);
        tend_ui::tick(host);
        tend::client_tick(host);
        nitori::client_tick(host);
        remote::client_tick(host);
        possess::client_tick(host);
        // Her photo taken: the HUD as it was.
        let pov_over = AYA_POV.lock().is_ok_and(|p| p.is_none());
        if pov_over && let Some(mode) = AYA_HUD.lock().ok().and_then(|mut h| h.take()) {
            host.set_hud_mode(mode);
        }
        let clicks: Vec<(usize, bool, bool)> = CLIENT_BIG.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default();
        for (slot, right, shift) in clicks {
            let _ = host.send_payload_to_server(&mod_api::PayloadId(net::BIG_CLICK.into()), mod_api::PayloadBytes(net::encode_big_click(slot, right, shift)));
        }
        if host.consume_click("alice_dolls_native", BACK_KEY) {
            let _ = host.send_payload_to_server(&mod_api::PayloadId(net::OPEN_BACK.into()), mod_api::PayloadBytes(Vec::new()));
        }
        let swap = CLIENT_SWAP.lock().ok().and_then(|mut s| s.take());
        if host.consume_click("alice_dolls_native", DOLL_KEY) || swap == Some(true) {
            let _ = host.send_payload_to_server(&mod_api::PayloadId(net::OPEN_BACK.into()), mod_api::PayloadBytes(vec![DOLL_ONLY]));
        }
        if swap == Some(false) {
            tend_ui::open_pack();
        }
        if let Some(slot) = CLIENT_ITEM.lock().ok().and_then(|mut s| s.take()) {
            let _ = host.send_payload_to_server(&mod_api::PayloadId(net::ITEM_MENU.into()), mod_api::PayloadBytes(slot.to_le_bytes().to_vec()));
        }
        if let Some(name) = naming::take_to_send() {
            let _ = host.send_payload_to_server(&mod_api::PayloadId(net::NAME.into()), mod_api::PayloadBytes(name.into_bytes()));
        }
        let pressed: Vec<(u8, bool, bool)> = CLIENT_PANEL.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        for (slot, shift, right) in pressed {
            let _ = host.send_payload_to_server(&mod_api::PayloadId(net::PANEL.into()), mod_api::PayloadBytes(vec![slot, u8::from(shift), u8::from(right)]));
        }
        if let Some(id) = CLIENT_GAPS.lock().ok().and_then(|mut g| g.take()) {
            let _ = host.send_payload_to_server(&mod_api::PayloadId(net::GAPS_DOLL.into()), mod_api::PayloadBytes(id.to_le_bytes().to_vec()));
        }
        if CLIENT_ENDER.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let _ = host.send_payload_to_server(&mod_api::PayloadId(net::ENDER.into()), mod_api::PayloadBytes(Vec::new()));
        }
        if let Some(window) = CLIENT_SWITCH.lock().ok().and_then(|mut pending| pending.take()) {
            let _ = host.send_payload_to_server(&mod_api::PayloadId(net::ROCK_SWITCH.into()), mod_api::PayloadBytes(window.to_le_bytes().to_vec()));
        }
        let turned = CLIENT_SCROLL.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or(0);
        if turned != 0 {
            let _ = host.send_payload_to_server(&mod_api::PayloadId(net::SCROLL.into()), mod_api::PayloadBytes(net::encode_scroll(turned)));
        }
        let photos: Vec<goals::Photo> = CLIENT_PHOTOS.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        for photo in photos {
            // The next frames are drawn from Aya's eyes with no HUD or hand, and the screenshot
            // is of the first.
            if let Ok(mut pov) = AYA_POV.lock() {
                *pov = Some((photo, AYA_POV_FRAMES));
            }
            if let Ok(mut saved) = AYA_HUD.lock()
                && saved.is_none()
            {
                *saved = Some(host.hud_mode());
            }
            host.set_hud_mode(HudMode::AllHidden);
            match host.request_screenshot() {
                Ok(()) => {},
                Err(e) => debug(host, &format!("aya photo: {e:?}")),
            }
        }
    }

    /// A doll's name tag carries its favour level and how far it is to the next.
    fn render_name_tag(&self, host: &dyn ClientHost, event: &mut RenderNameTagEvent<'_>) {
        if event.kind != KIND {
            return;
        }
        let Some((level, into, need, health, max)) = favour_shown(event.entity_id) else { return };
        let Some(doll) = doll_of(host, event.entity_id) else { return };
        *event.text = Some(favour_tag(&titled(doll.name, &name_shown(event.entity_id)), level, into, need) + &health_tag(health, max));
    }

    /// Driving a doll with the Remote Controller: the keys are hers, the player stands still.
    fn movement_input(&self, host: &dyn ClientHost, event: &mut mod_api::MovementInputEvent) {
        let _ = host;
        remote::take_keys(event);
    }

    fn interaction_key_mapping_triggered(&self, host: &mut dyn ClientHost, event: &mut mod_api::InteractionKeyMappingTriggeredEvent) -> Flow {
        if !remote::driving() {
            // The off hand's turn: the main hand and what was aimed at had no use for the click.
            if event.key == mod_api::InteractionKey::Use && event.hand == mod_api::Hand::Off {
                tend::off_hand_turn(host, event.attempt == mod_api::InteractionAttempt::Press);
            }
            return Flow::Continue;
        }
        event.swing_hand = false;
        Flow::Cancel
    }

    fn mouse_scrolling(&self, host: &mut dyn ClientHost, event: &mut mod_api::MouseScrollingEvent) -> Flow {
        if host.playing() && remote::scrolled(event.scroll[1]) { Flow::Cancel } else { Flow::Continue }
    }

    /// Through Nitori's camera the player's hands are not theirs: in first person, hers are drawn.
    fn render_hand(&self, host: &dyn ClientHost, event: &mut mod_api::RenderHandEvent<'_, '_>) -> Flow {
        if !remote::through_camera() {
            return if tend::draw_first_person(host, event.render, event.draw) { Flow::Cancel } else { Flow::Continue };
        }
        if event.render.hand == mod_api::Hand::Main
            && remote::first_person_doll().is_some()
            && let Some(doll) = doll_named(goals::NITORI)
            && let model::Look::Boxes(m) = doll.look
        {
            model::draw_first_person_arms(&mut *event.draw, doll.sprite, m, event.render.swing, event.render.equip);
        }
        Flow::Cancel
    }

    /// Driving Nitori: the player's keys are hers (the number keys pick her slot, the inventory key
    /// lets her go, the use key builds).
    fn key_mapping_pre(&self, host: &mut dyn ClientHost, event: &mut mod_api::KeyMappingPreEvent<'_>) -> Flow {
        possess::menu_key(host, event.mapping, event.pressed);
        if remote::key(event.mapping, event.pressed) || possess::key(event.mapping, event.pressed) { Flow::Cancel } else { Flow::Continue }
    }

    /// A mob going for a player in Nitori, or for her, goes for the player's body instead.
    fn living_change_target(&self, host: &dyn Host, event: &mut mod_api::LivingChangeTargetEvent<'_>) -> Flow {
        if event.new_target.is_some_and(|t| tend::is_phantom(t.id())) {
            *event.new_target = None;
            return Flow::Continue;
        }
        if let Some(target) = *event.new_target
            && let Some(body) = possess::body_instead(target.id())
            && let Some(living) = host.entity(body).and_then(|e| host.living(e))
        {
            *event.new_target = Some(living);
        }
        Flow::Continue
    }

    /// Driving Nitori: her hotbar, power and points in place of the player's own.
    fn gui_layer_pre(&self, _: &dyn ClientHost, event: &mut mod_api::GuiLayerPreEvent<'_>) -> Flow {
        if remote::hides_layer(event.layer) || possess::hides_layer(event.layer) { Flow::Cancel } else { Flow::Continue }
    }

    fn block_highlight(&self, _: &dyn ClientHost, _: &mut mod_api::BlockHighlightEvent) -> Flow {
        if remote::driving() { Flow::Cancel } else { Flow::Continue }
    }

    fn render_gui_post(&self, host: &dyn ClientHost, event: &mut mod_api::RenderGuiPostEvent<'_>) {
        remote::draw_hud(host, &mut *event.draw);
        possess::draw_hud(&mut *event.draw);
        tend::draw_hud(host, &mut *event.draw);
    }

    fn render_player_pre(&self, host: &dyn ClientHost, event: &mut mod_api::RenderPlayerPreEvent<'_>) -> Flow {
        // A player in Nitori is drawn as her.
        if possess::shown(event.player.id)
            && let Some(doll) = doll_named(goals::NITORI)
        {
            let drawn = match doll.look {
                model::Look::Base => model::draw_doll(host, event.player, event.draw, doll.sprite, doll.held),
                model::Look::Boxes(m) => model::draw_model(host, event.player, event.draw, doll.sprite, doll.held, m),
            };
            if drawn {
                return Flow::Cancel;
            }
        }
        if tend::wearer(event.player.id) && tend::draw_player(host, event.player, event.draw) {
            return Flow::Cancel;
        }
        Flow::Continue
    }

    /// Her lance's stance: a swing is its blow, a second later.
    fn player_arm_swing(&self, host: &mut dyn ServerHost, event: &mut mod_api::PlayerArmSwingEvent<'_>) {
        if event.hand.contains("main") || event.hand.contains("MAIN") {
            tend_lance::swung(host, event.player);
        }
    }

    /// A jump ends her lance's stance.
    fn player_jump(&self, host: &mut dyn ServerHost, event: &mut mod_api::PlayerJumpEvent<'_>) {
        if tend_lance::in_stance(event.player) {
            tend_lance::stand(host, event.player);
        }
    }

    fn player_logged_out(&self, host: &mut dyn ServerHost, event: &mut mod_api::PlayerLoggedOutEvent<'_>) {
        tend_lance::stand(host, event.player);
        possess::end(host, event.player, "Stepped out of Nitori");
        summons::left(host, event.player);
    }

    /// The Remote Controller used on nothing: her owner's nearest Nitori with a Receiver answers.
    fn right_click_item(&self, host: HostSide<'_>, event: &mut mod_api::RightClickItemEvent<'_>) -> Flow {
        let item = event.click.stack.item();
        if event.click.hand == mod_api::Hand::Off
            && let HostSide::Client(host) = &host
        {
            tend::off_hand_item(&**host, event.click.stack);
        }
        match host {
            HostSide::Server(host) if item.id(host) == remote::CONTROLLER => remote::call(host, event.click.player),
            HostSide::Client(host) if item.id(host) == remote::CONTROLLER => {}
            // Satori's item used on nothing: her screen.
            HostSide::Server(host) if item.id(host) == satori::ITEM => satori::used(event.click.player),
            HostSide::Client(host) if item.id(host) == satori::ITEM => {}
            _ => return Flow::Continue,
        }
        *event.cancellation_result = InteractionResult::Success;
        Flow::Cancel
    }

    /// While Aya's photo is being taken, the camera is hers.
    fn camera_pose(&self, _host: &dyn ClientHost, event: &mut CameraPoseEvent<'_>) {
        if let Some(eye) = remote::camera(f64::from(event.partial), event.yaw, event.pitch) {
            *event.position = eye;
        }
        let Ok(mut pov) = AYA_POV.lock() else { return };
        let Some((photo, frames)) = pov.as_mut() else { return };
        *event.position = photo.eye;
        event.yaw = photo.yaw;
        event.pitch = photo.pitch;
        *frames -= 1;
        if *frames <= 0 {
            *pov = None;
        }
    }

    /// The keep-or-void switch in a Diamond or Netherite Horai's inventory screen.
    fn menu_clicked(&self, host: &mut dyn ServerHost, event: &mut MenuClickedEvent) {
        throw::clicked(host, event);
        if ALICE_OPEN.lock().ok().is_some_and(|a| a.get(&event.uuid).is_some_and(|p| p.window == event.window)) {
            self.alice_clicked(host, event.uuid, event.slot);
            return;
        }
        if let Some((window, ids)) = BELL_OPEN.lock().ok().and_then(|b| b.get(&event.uuid).cloned())
            && window == event.window
        {
            self.bell_clicked(host, event.uuid, &ids, event.slot, event.mode);
            return;
        }
        if let Some((doll, window, players)) = PICKING.lock().ok().and_then(|p| p.get(&event.uuid).cloned())
            && window == event.window
        {
            let Some((target, name)) = usize::try_from(event.slot).ok().and_then(|i| players.get(i).cloned()) else { return };
            PICKING.lock().ok().map(|mut p| p.remove(&event.uuid));
            host.close_menu(event.uuid);
            if let Ok(mut m) = MISSIONS.lock() {
                m.insert(doll, Mission { owner: event.uuid, target, ticks: 0, phase: Phase::Stalk });
            }
            goals::set_mission(doll, true);
            let data = DOLL.get(host, Holder::Entity(doll)).unwrap_or_default();
            say(host, doll, &data, 1, &format!("Going to see {name}..."));
            return;
        }
    }

    /// Sneak and right-click a doll anchor: its radius grows by ten blocks, up to a hundred, then
    /// starts again at thirty.
    fn right_click_block(&self, host: HostSide<'_>, event: &mut RightClickBlockEvent<'_>) -> Flow {
        let HostSide::Server(host) = host else { return Flow::Continue };
        let Some(player) = host.acting_player() else { return Flow::Continue };
        if event.click.hand == mod_api::Hand::Main
            && !player.sneaking
            && let Some(stack) = event.click.stack
            && tend::blink(host, player.uuid, stack)
        {
            *event.cancellation_result = InteractionResult::Success;
            return Flow::Cancel;
        }
        if !player.sneaking {
            return Flow::Continue;
        }
        let Some(level) = host.level(&player.dimension) else { return Flow::Continue };
        if !level.block(host, event.click.pos).map(|key| key.id(host)).is_some_and(|b| b.starts_with(ANCHOR)) {
            return Flow::Continue;
        }
        if !fresh_click(player.uuid) {
            return Flow::Cancel;
        }
        let owner = ANCHORS.lock().ok().and_then(|a| a.iter().find(|x| x.1 == event.click.pos).map(|x| x.2));
        if owner.is_some_and(|o| o != player.uuid) {
            host.action_bar(player.uuid, Text::literal("This doll anchor isn't yours"));
            return Flow::Cancel;
        }
        // One placed before anchors were listed is taken on now, by whoever adjusts it.
        if owner.is_none()
            && let Ok(mut a) = ANCHORS.lock()
        {
            a.push((player.dimension.clone(), event.click.pos, player.uuid));
        }
        let now = radius_of(event.click.pos);
        let next = if now >= ANCHOR_RADIUS_MAX { ANCHOR_RADIUS } else { now + 10 };
        RADII.lock().ok().map(|mut r| r.insert(event.click.pos, next));
        ANCHORS_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
        host.action_bar(player.uuid, Text::literal(format!("Doll anchor radius: {next} blocks")));
        let at = event.click.pos.map(|c| f64::from(c) + 0.5);
        player_sound(host, &player.dimension, "minecraft:block.note_block.chime", at, 0.6, 0.5 + next as f32 / 100.0);
        Flow::Cancel
    }

    /// A block broken: Satori forgets who placed it.
    fn break_block(&self, host: &mut dyn ServerHost, event: &mut mod_api::BreakBlockEvent<'_>) -> Flow {
        if host.players().acting_player().is_some_and(|p| !possess::may_break(p.uuid())) {
            return Flow::Cancel;
        }
        if let Some(player) = host.players().acting_player()
            && let Some(dim) = player.dimension(host)
        {
            satori::broken(&dim.to_string(), event.pos);
        }
        Flow::Continue
    }

    /// A block punched crouching, with Satori on the head: what she knows of it.
    fn left_click_block(&self, host: &mut dyn ServerHost, event: &mut mod_api::LeftClickBlockEvent) -> Flow {
        let Some(player) = host.players().acting_player() else { return Flow::Continue };
        if player.entity().is_crouching(host) != Some(true) {
            return Flow::Continue;
        }
        let Some(dim) = player.dimension(host).map(|d| d.to_string()) else { return Flow::Continue };
        let block = event.state.block().id(host);
        if satori::punched(host, player.uuid(), &dim, event.pos, &block) { Flow::Cancel } else { Flow::Continue }
    }

    /// A container opened and closed: Satori remembers who opened it and who took from it.
    fn player_container_open(&self, host: &mut dyn ServerHost, event: &mut mod_api::PlayerContainerOpenEvent<'_>) {
        if let Some(pos) = event.pos {
            satori::container_opened(host, event.player, event.name, event.dimension, pos);
        }
    }

    fn player_container_close(&self, host: &mut dyn ServerHost, event: &mut mod_api::PlayerContainerCloseEvent<'_>) {
        satori::container_closed(host, event.player, event.name);
    }

    fn server_stopping(&self, host: &mut dyn ServerHost, _event: &mut mod_api::ServerStoppingEvent) {
        satori::server_stopping(host);
        summons::stopping(host);
        memory::stopping();
    }

    fn server_stopped(&self, _host: &mut dyn ServerHost, _event: &mut mod_api::ServerStoppedEvent) {
        satori::server_stopped();
    }

    fn client_player_logging_out(&self, _host: &mut dyn ClientHost, _event: &mut mod_api::ClientPlayerLoggingOutEvent) {
        tend_ui::untick_all();
        summons::client_told(false);
    }

    /// The dolls ticked in a panel are outlined on the screen of whoever ticked them.
    /// Satori on the back: the mobs and players near are outlined, on this screen alone.
    fn entity_outline(&self, host: &dyn ClientHost, event: &mut mod_api::EntityOutlineEvent<'_>) {
        tend_ui::outline(event.entity_id, event.outline);
        satori_ui::outline(host, event.entity_id, event.kind, event.outline);
    }

    /// Every block a player places: no doll will dig it.
    fn entity_place(&self, host: &mut dyn ServerHost, event: &mut EntityPlaceEvent) -> Flow {
        let Some(placer) = event.placer else { return Flow::Continue };
        let Some(player) = host.server_players().into_iter().find(|player| player.entity_id as u32 == placer.id()) else {
            return Flow::Continue;
        };
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        goals::mark_placed(pos);
        let all: Vec<[i32; 3]> = match &event.placement {
            mod_api::Placement::Multi(all) => all.iter().map(|p| [p.pos.x, p.pos.y, p.pos.z]).collect(),
            _ => vec![pos],
        };
        satori::placed(&player.dimension, &all, &player.name);
        if event.state.block().id(host) == ANCHOR && let Ok(mut anchors) = ANCHORS.lock() {
            anchors.retain(|x| x.1 != pos);
            anchors.push((player.dimension, pos, player.uuid));
            RADII.lock().ok().map(|mut radii| radii.remove(&pos));
            ANCHORS_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Flow::Continue
    }

    fn menu_closed(&self, host: &mut dyn ServerHost, event: &mut MenuClosedEvent) {
        throw::closed(event.uuid, event.window);
        panel::closed(event.uuid, event.window);
        filter::closed(event.uuid, event.window);
        if let Ok(mut a) = ALICE_OPEN.lock()
            && a.get(&event.uuid).is_some_and(|p| p.window == event.window)
        {
            a.remove(&event.uuid);
        }
        if let Ok(mut b) = BELL_OPEN.lock()
            && b.get(&event.uuid).is_some_and(|(w, _)| *w == event.window)
        {
            b.remove(&event.uuid);
        }
        if let Ok(mut p) = PICKING.lock()
            && p.get(&event.uuid).is_some_and(|(_, w, _)| *w == event.window)
        {
            p.remove(&event.uuid);
        }
        let forget_window = |menus: &Mutex<HashMap<u128, (u32, i32)>>| -> Option<u32> {
            let mut menus = menus.lock().ok()?;
            let (id, window) = *menus.get(&event.uuid)?;
            if window != event.window { return None; }
            menus.remove(&event.uuid);
            Some(id)
        };
        let bauble = forget_window(&BAUBLE_OPEN);
        let inventory = forget_window(&OPEN);
        if inventory.is_some() {
            GRID_OPEN.lock().ok().map(|mut grid| grid.remove(&event.uuid));
            // Not the ender chest screen that replaced it.
            if let Ok(mut views) = MENU_VIEWS.lock()
                && views.get(&event.uuid).is_some_and(|v| v.title != doll_menu::ENDER_TITLE)
            {
                views.remove(&event.uuid);
            }
            if inventory.is_some_and(|id| worn::carried(id).is_none()) {
                goals::set_chest_open(None);
            }
        }
        if doll_menu::release(host, event.uuid, Some(event.window))
            && let Ok(mut views) = MENU_VIEWS.lock()
        {
            views.remove(&event.uuid);
        }
        if let Some(id) = inventory.or(bauble).filter(|id| worn::carried(*id).is_none()) {
            if let Ok(data) = DOLL.get(host, Holder::Entity(id)) {
                goals::put_inventory(id, data.items.clone());
                goals::set_baubles(id, worn_names(&data));
                if let Some(doll) = doll_of(host, id) {
                    remember(id, doll, &data);
                }
            }
        }

    }

    /// `attackEntityFrom`: a blow with a Doll Core in hand picks the doll straight up, with
    /// everything it carried.
    fn attack_entity(&self, host: &mut dyn ServerHost, event: &mut AttackEntityEvent<'_>) -> Flow {
        let id = event.entity as u32;
        if let Some(player) = host.acting_player()
            && tend_lance::in_stance(player.uuid)
        {
            tend_lance::swung(host, player.uuid);
            return Flow::Cancel;
        }
        // A phantom from the grimoire takes nothing from her owner's hand.
        if event.kind == KIND && summons::is(id) && host.acting_player().is_some_and(|p| known(id).is_some_and(|k| k.owner == p.uuid)) {
            return Flow::Cancel;
        }
        // Ooedo, punched with an empty hand: it doesn't take the blow, it goes off, knocked flying
        // the way the punch went.
        if event.kind == KIND
            && host.held_item().is_none()
            && known(id).is_some_and(|k| k.doll.name == goals::OOEDO)
        {
            goals::detonate(id);
            if let Some(player) = host.acting_player()
                && let Some(entity) = host.entity(id)
            {
                let was = entity.velocity(host).unwrap_or_default();
                let _ = entity.set_velocity(host, goals::punched_away(player.yaw, was));
            }
            return Flow::Cancel;
        }
        // Aya, punched with an empty hand: no blow, a photo of whoever threw it.
        if event.kind == KIND && host.held_item().is_none() && known(id).is_some_and(|k| k.doll.name == goals::AYA) {
            goals::snap(id);
            return Flow::Cancel;
        }
        // Hit by its own owner: the food it eats to heal that earns it no love.
        if event.kind == KIND
            && let Some(player) = host.acting_player()
            && known(id).is_some_and(|k| k.owner == player.uuid)
            && host.held_item().as_deref() != Some(DOLL_CORE)
        {
            goals::owner_hurt(id);
        }
        if event.kind != KIND
            || !DOLL.has(host, Holder::Entity(id)).unwrap_or(false)
            || host.held_item().as_deref() != Some(DOLL_CORE)
        {
            return Flow::Continue;
        }
        let (Some(player), Some(doll)) = (host.acting_player(), doll_of(host, id)) else {
            return Flow::Continue;
        };
        let data = DOLL.get(host, Holder::Entity(id)).unwrap_or_default();
        if data.owner != 0 && data.owner != player.uuid {
            host.action_bar(player.uuid, Text::literal(format!("{} : You are not my owner!", doll.name)));
            return Flow::Cancel;
        }
        if joon_play::is_visiting(id) {
            return Flow::Cancel;
        }
        forget(id);
        remove_entity(host, &player.dimension, id);
        if data.xp > 0 {
            host.give_experience(player.uuid, data.xp);
        }
        let items = goals::inventory(id).unwrap_or(data.items);
        let k = Known {
            doll,
            owner: player.uuid,
            items,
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
        give_or_drop(host, &player, belongings(&k));
        Flow::Cancel
    }

    /// Chunks the bell held when the server last stopped: nobody waits for those dolls now.
    fn validate_tickets(&self, _: &mut dyn ServerHost, event: &mut mod_api::ValidateTicketsEvent<'_>) {
        for (block, _) in event.validation.block_tickets() {
            event.validation.remove_block_tickets(block);
        }
    }

    /// At the end of each server tick: where every player is, for the dolls that follow, ride and dig
    /// by their owner; the bell pickers asked for; and each player's client told what the dolls round
    /// them are doing, which only the server knows.
    fn server_tick(&self, host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        if !matches!(event.phase, ServerTickPhase::ServerTickEnd { .. }) {
            return;
        }
        memory::tick(host);
        drop_late_calls(host);
        let placed = CREATIVE_TAKE.lock().map(|mut t| std::mem::take(&mut *t)).unwrap_or_default();
        for (player, hand, item, left) in placed {
            let now = mod_api::ItemPlace::PlayerHand { player, hand }
                .stack(host)
                .filter(|s| s.item().id(host) == item)
                .map_or(0, |s| s.count());
            if now > left {
                take_one_of(host, player, hand, &item);
            }
        }
        stacking::server_tick(host);
        let burn = BURN.lock().map(|mut b| std::mem::take(&mut *b)).unwrap_or_default();
        for id in burn {
            if let Some(e) = host.entity(id) {
                let _ = e.set_remaining_fire_ticks(host, BURN_TICKS);
            }
        }
        satori::server_tick(host);
        summons::server_tick(host);
        remote::server_tick(host);
        possess::server_tick(host);
        static FAIRY_TICKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        if FAIRY_TICKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % TELL_FAIRIES == 0 {
            tell_fairies(host);
        }
        let players = host.server_players();
        if let Ok(mut last) = LAST_AT.lock() {
            let seen: Vec<(u128, goals::OwnerSeen)> = players
                .iter()
                .map(|p| {
                    let was = last.get(&p.uuid).copied().unwrap_or(p.position);
                    let eye_height = if p.eye_height > 0.0 { f64::from(p.eye_height) } else if p.sneaking { 1.27 } else { 1.62 };
                    let seen = goals::OwnerSeen {
                        position: p.position,
                        eye: [p.position[0], p.position[1] + eye_height, p.position[2]],
                        velocity: [0, 1, 2].map(|i| p.position[i] - was[i]),
                        yaw: p.yaw,
                        look: goals::look_of(p.yaw, p.pitch),
                        sneaking: p.sneaking,
                        spectator: p.game_mode == 3,
                        dimension: goals::dimension_code(&p.dimension),
                    };
                    (p.uuid, seen)
                })
                .collect();
            last.clear();
            last.extend(players.iter().map(|p| (p.uuid, p.position)));
            goals::set_owners(seen);
        }
        // Who flies under their heart, off the ground: their followers fly after them.
        let flyers = players
            .iter()
            .filter(|p| host.player(p.uuid).and_then(|pl| pl.entity().tags(host)).is_some_and(|t| t.iter().any(|t| t == goals::HEART_ON_TAG)))
            .map(|p| p.uuid)
            .collect();
        goals::set_heart_flyers(flyers);
        // Each player's health, for Eirin; and the healing her stars, and her wearers' blows, bring.
        let health: Vec<(u128, (f32, f32))> = players
            .iter()
            .map(|p| {
                let max = host.player(p.uuid).and_then(|pl| host.living(pl.entity())).and_then(|l| l.max_health(host));
                (p.uuid, (p.health, max.unwrap_or(20.0)))
            })
            .collect();
        goals::set_owner_health(health);
        for (player, amount) in goals::take_player_heals() {
            if let Some(pl) = host.player(player)
                && let Some(living) = host.living(pl.entity())
            {
                living.heal(host, amount);
            }
        }
        for player in goals::take_player_arrows() {
            backs::arrowed(host, player);
        }
        // The blows dolls struck at players who hurt them or their owner: the doll is the attacker.
        // Done in the dolls' own ticks if their level isn't the one in place.
        for (hurt, rescuer) in goals::take_rescues() {
            self.at_doll(host, hurt, Duration::from_secs(5), Box::new(move |m: &Mod, host: &mut dyn ServerHost| m.rescue(host, hurt, rescuer)));
        }
        for id in goals::take_ooedo_blasts() {
            self.at_doll(host, id, Duration::from_secs(5), Box::new(move |_: &Mod, host: &mut dyn ServerHost| ooedo_after_blast(host, id)));
        }
        for (doll, foe, amount) in goals::take_player_hits() {
            self.at_doll(
                host,
                doll,
                Duration::from_secs(2),
                Box::new(move |_: &Mod, host: &mut dyn ServerHost| {
                    if let Some(p) = host.server_players().into_iter().find(|p| p.uuid == foe)
                        && let Ok(target) = u32::try_from(p.entity_id)
                    {
                        if let Some(target) = entity_in_level(host, &p.dimension, target) {
                            let attacker = host.entity(doll);
                            target.hurt(host, "minecraft:mob_attack", amount, None, attacker);
                        }
                    }
                }),
            );
        }
        let bells: Vec<u128> = PENDING_BELL.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        if let Ok(mut ids) = PLAYER_IDS.lock() {
            *ids = host.server_players().into_iter()
                .map(|player| (player.entity_id as u32, player.uuid))
                .collect();
        }
        for player in bells {
            self.open_bell(host, player);
        }
        for (player, name) in naming::take_received() {
            {
                self.alice_rename(host, player, &name);
            }
        }
        self.tend_tick(host);
        for (player, doll) in panel::take_pending() {
            self.at_doll(host, doll, ORDER_WAIT, Box::new(move |m: &Mod, host: &mut dyn ServerHost| m.open_panel(host, player, doll)));
        }
        let alices: Vec<(u128, u32)> = PENDING_ALICE.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        for (player, alice) in alices {
            self.open_alice(host, player, alice);
        }
        self.posts_tick(host);
        let joons: Vec<(u128, u32, joon_play::View)> = joon_play::PENDING_JOON.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        for (player, doll, view) in joons {
            self.at_doll(host, doll, ORDER_WAIT, Box::new(move |m: &Mod, host: &mut dyn ServerHost| m.open_joon(host, player, doll, view)));
        }
        self.joon_tick(host);
        self.nitori_tick(host);
        self.send_fx(host, &players);
        worn::tick(host, &players);
        caster_enchants::server_tick(host, &players);
        // Doll screens: each viewer's client told of theirs when it changes, and when it closes.
        count_big(host);
        let views: HashMap<u128, Vec<u8>> =
            MENU_VIEWS.lock().map(|v| v.iter().map(|(p, m)| (*p, net::encode_menu(Some(m)))).collect()).unwrap_or_default();
        let mut sends: Vec<(u128, Vec<u8>)> = Vec::new();
        if let Ok(mut sent) = MENU_SENT.lock() {
            for (player, bytes) in &views {
                if sent.get(player) != Some(bytes) {
                    sends.push((*player, bytes.clone()));
                    sent.insert(*player, bytes.clone());
                }
            }
            let gone: Vec<u128> = sent.keys().filter(|p| !views.contains_key(p)).copied().collect();
            for player in gone {
                sent.remove(&player);
                sends.push((player, net::encode_menu(None)));
            }
        }
        for (player, bytes) in sends {
            let _ = send_doll_packet(host, player, net::MENU, &bytes);
        }
        // Nitori's power, to her owner's client while her screen is open.
        let shown: Vec<(u128, (u32, u32))> = NITORI_SHOWN.lock().map(|s| s.iter().map(|(p, v)| (*p, *v)).collect()).unwrap_or_default();
        for (player, fe) in shown {
            if !OPEN.lock().is_ok_and(|o| o.contains_key(&player)) && panel::open_of(player).is_none() {
                NITORI_SHOWN.lock().ok().map(|mut s| s.remove(&player));
                NITORI_SENT.lock().ok().map(|mut s| s.remove(&player));
                continue;
            }
            if NITORI_SENT.lock().is_ok_and(|s| s.get(&player) == Some(&fe)) {
                continue;
            }
            NITORI_SENT.lock().ok().map(|mut s| s.insert(player, fe));
            let _ = send_doll_packet(host, player, net::NITORI_FE, &net::encode_nitori_fe(fe.0, fe.1));
        }
        // Aya's photos: taken on her owner's own screen.
        for photo in goals::take_photos() {
            if let Some(k) = known(photo.doll) {
                let _ = send_doll_packet(host, k.owner, net::PHOTO, &net::encode_photo(photo.eye, photo.yaw, photo.pitch));
            }
        }
    }

    /// The server's word on the dolls round this client's player, and on its doll screen and photos.
    /// Farmland about to be trampled to dirt: a Yuuka near it will till it again. It is still trampled.
    fn farmland_trample(&self, _: &dyn mod_api::LoopContext, event: &mut FarmlandTrampleEvent) -> Flow {
        if let Ok(mut pending) = TRAMPLES.lock() {
            if pending.len() < 2048 {
                pending.push((event.entity, event.pos));
            }
        }
        Flow::Continue
    }

    fn entity_tick_listened(&self, _: &mut dyn ServerHost, event: &mut EntityTickListenedEvent) {
        event.listened = true;
    }

    /// Londons carried or worn become Shanghais.
    fn player_tick_post(&self, host: HostSide<'_>, event: &mut mod_api::PlayerTickPostEvent) {
        let HostSide::Server(host) = host else { return };
        // Once a second.
        if worn::TICKS.load(std::sync::atomic::Ordering::Relaxed) % 20 == 0 {
            let uuid = event.player.uuid();
            let menu = event.player.container_menu(host);
            londons_to_shanghais(host, uuid, menu);
            worn::londons_to_shanghais(host, uuid);
        }
    }

    /// The screens players asked for (the storage doll on a back, and the like), opened after their
    /// level's tick. Not in the click or the player's own tick: the player's state is in place of
    /// the game's then, and the game backs no menu's slots.
    fn level_tick_post(&self, host: HostSide<'_>, _: &mut mod_api::LevelTickPostEvent) {
        let HostSide::Server(host) = host else { return };
        // What was clicked in the menus of dolls in this level.
        for uuid in panel::clickers().into_iter().collect::<std::collections::HashSet<_>>() {
            let level = host.player(uuid).and_then(|p| p.level(host)).map(|l| l.dimension_id().to_owned());
            if level.as_deref().is_some_and(|l| l != host.dimension()) {
                continue;
            }
            for (player, slot, shift, right) in panel::take_clicks(uuid) {
                if let Some((window, doll)) = panel::open_of(player) {
                    self.panel_clicked(host, player, window, doll, slot, shift);
                } else if let Some((window, doll)) = filter::open_of(player) {
                    self.filter_clicked(host, player, window, doll, slot, shift, right);
                }
            }
        }
        let downs = PUT_DOWNS.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
        for (uuid, id, then) in downs {
            let Some(player) = host.player(uuid) else { continue };
            if player.level(host).is_none_or(|level| level.dimension_id() != host.dimension()) {
                PUT_DOWNS.lock().ok().map(|mut q| q.push((uuid, id, then)));
                continue;
            }
            self.put_down_now(host, uuid, id, then);
        }
        for uuid in worn::waiting().into_iter().chain(tend::waiting()) {
            let Some(player) = host.player(uuid) else {
                worn::forget(uuid);
                tend::forget(uuid);
                continue;
            };
            if player.level(host).is_none_or(|level| level.dimension_id() != host.dimension()) {
                continue;
            }
            if let Some((id, name)) = worn::open_asked(host, player) {
                if name == worn::MENU {
                    self.open_panel(host, uuid, id);
                    continue;
                }
                if name == goals::JOON {
                    self.open_joon(host, uuid, id, joon_play::View::Edit);
                    continue;
                }
                if name == goals::YUKARI {
                    // Yukari Gaps opens its travel screen from her when the client asks it to.
                    ask_gaps(host, uuid, id);
                    continue;
                }
                self.open_inventory(host, uuid, id);
                if !OPEN.lock().is_ok_and(|o| o.get(&uuid).is_some_and(|(d, _)| *d == id)) {
                    host.action_bar(uuid, Text::literal("Your doll's storage wouldn't open"));
                }
            }
            self.open_wanted(host, player);
        }
    }

    /// A menu's stand that a crash left behind goes as it loads.
    fn entity_join_level(&self, host: &mut dyn ServerHost, event: &mut mod_api::EntityJoinLevelEvent<'_>) -> Flow {
        let stale = event.loaded_from_disk
            && event.kind == "minecraft:armor_stand"
            && host
                .entity(event.entity)
                .and_then(|e| e.tags(host))
                .is_some_and(|tags| tags.iter().any(|tag| tag == doll_menu::STAND_TAG));
        if stale {
            return Flow::Cancel;
        }
        if event.loaded_from_disk
            && event.kind == KIND
            && DOLL.has(host, Holder::Entity(event.entity)).unwrap_or(false)
            && DOLL.get(host, Holder::Entity(event.entity)).is_ok_and(|d| d.summoned || (d.phantom && d.copy_of == 0))
        {
            return Flow::Cancel;
        }
        // A London dropped on the ground is a Shanghai; a doll item on the ground can't be hurt.
        if event.kind == "minecraft:item" {
            london_to_shanghai(host, &mod_api::ItemPlace::ItemEntity { id: event.entity });
            if let Some(e) = host.entity(event.entity)
                && host.item_entity(e).and_then(|i| i.stack(host)).is_some_and(|s| doll_for_item(&s.item().id(host)).is_some())
            {
                let _ = e.set_invulnerable(host, true);
            }
        }
        // The eye a London wearer threw drops nothing: they had it back when they threw it.
        let now = worn::TICKS.load(std::sync::atomic::Ordering::Relaxed);
        if event.kind == "minecraft:item" && !event.loaded_from_disk && backs::item_joined(host, event.dimension, event.entity, event.pos, now) {
            return Flow::Cancel;
        }
        Flow::Continue
    }

    /// A doll item on the ground never despawns.
    fn item_expire(&self, host: &mut dyn ServerHost, event: &mut mod_api::ItemExpireEvent<'_>) {
        if doll_for_item(&event.stack.item().id(host)).is_some() {
            event.extra_life = event.extra_life.max(32766);
        }
    }

    /// A Germany Doll's help with wood.
    fn player_break_speed(&self, host: HostSide<'_>, event: &mut mod_api::PlayerBreakSpeedEvent) -> Flow {
        worn::break_speed(host, event);
        Flow::Continue
    }

    /// The dolls a player wears, on their back.
    fn render_player_post(&self, host: &dyn ClientHost, event: &mut mod_api::RenderPlayerPostEvent<'_>) {
        let Some(dolls) = CLIENT_WORN.lock().ok().and_then(|w| w.get(event.who.name).cloned()) else { return };
        let body = event.parts.and_then(|p| p.get(mod_api::HumanoidPart::Body)).map(|p| p.pose);
        // One case, and one doll in it, ever: the first worn on the back. It shows only while a
        // doll is worn there, in the middle of the back, as big as its wearer; a backpack worn with
        // it is not drawn (the Backpacks mod hides it).
        let Some(doll) = dolls.iter().flatten().next().copied() else { return };
        let grown = model::player_scale(host, event.player.id);
        event.draw.push();
        // Swimming, gliding, spinning or asleep, the whole player lies over: so does the case.
        if let Some((by, axis, degrees)) = goals::player_lean() {
            event.draw.translate(by);
            event.draw.rotate_about(axis, degrees, [0.0; 3]);
        }
        event.draw.scale([grown; 3]);
        let pacified = CLIENT_WORN_PACIFIED.lock().ok().and_then(|p| p.get(event.who.name).copied()).unwrap_or(false);
        WORN_PACIFIER_NOW.store(pacified, std::sync::atomic::Ordering::Relaxed);
        model::draw_worn(host, event.player, event.draw, doll, body, 0, 1, None);
        WORN_PACIFIER_NOW.store(false, std::sync::atomic::Ordering::Relaxed);
        event.draw.pop();
    }

    /// Tells the goals each doll's state, and passes on what the dolls said.
    fn entity_tick_post(&self, host: &mut dyn ServerHost, event: &mut EntityTickPostEvent<'_>) {
        doll_menu::tick_ender(host, event.entity);
        // A placed London becomes a Shanghai: only its name changes, all else it has is kept.
        if event.kind == KIND
            && let Some(e) = host.entity(event.entity)
            && e.name(host).as_deref() == Some(goals::LONDON)
        {
            let _ = e.set_custom_name(host, Some(Text::literal(goals::SHANGHAI)));
            if let (Some(doll), Ok(data)) = (doll_named(goals::SHANGHAI), DOLL.get(host, Holder::Entity(event.entity))) {
                remember(event.entity, doll, &data);
                tell_state(event.entity, &data);
            }
        }
        // A worn doll's carrier does what waited for it, as a doll does in its tick.
        if event.kind == "minecraft:armor_stand" && worn::stand_tick(host, event.entity) {
            self.run_later(host, event.entity);
        }
        if let Some(level) = host.entity(event.entity).and_then(|entity| entity.level(host))
            && let Ok(mut pending) = TRAMPLES.lock()
        {
            let dimension = goals::dimension_code(level.dimension_id());
            pending.retain(|(entity, at)| {
                if *entity != event.entity {
                    return true;
                }
                goals::trampled(*at, dimension);
                false
            });
        }
        // The blocks players placed, kept in the config folder between games, saved every five seconds.
        use std::sync::atomic::Ordering::Relaxed;
        if !ANCHORS_LOADED.swap(true, Relaxed)
            && let dir = host.instance_dir().join("config")
            && let Ok(text) = std::fs::read_to_string(dir.join(ANCHORS_FILE))
            && let Ok(mut a) = ANCHORS.lock()
        {
            for line in text.lines() {
                let w: Vec<&str> = line.split_whitespace().collect();
                let (base, radius) = match w[..] {
                    [d, x, y, z, o, r] => ([d, x, y, z, o], r.parse::<u32>().ok()),
                    [d, x, y, z, o] => ([d, x, y, z, o], None),
                    _ => continue,
                };
                let [dim, x, y, z, owner] = base;
                if let (Ok(x), Ok(y), Ok(z), Ok(owner)) = (x.parse(), y.parse(), z.parse(), u128::from_str_radix(owner, 16)) {
                    a.push((dim.to_owned(), [x, y, z], owner));
                    if let Some(r) = radius {
                        RADII.lock().ok().map(|mut m| m.insert([x, y, z], r));
                    }
                }
            }
        }
        if ANCHORS_CHANGED.swap(false, Relaxed)
            && let dir = host.instance_dir().join("config")
            && let Ok(a) = ANCHORS.lock()
        {
            let text: String = a.iter().map(|(d, p, o)| format!("{d} {} {} {} {o:x} {}\n", p[0], p[1], p[2], radius_of(*p))).collect();
            let _ = std::fs::write(dir.join(ANCHORS_FILE), text);
        }
        if !PLACED_LOADED.swap(true, Relaxed)
            && let dir = host.instance_dir().join("config")
            && let Ok(text) = std::fs::read_to_string(dir.join(PLACED_FILE))
        {
            goals::load_placed(&text);
        }
        if PLACED_TICKS.fetch_add(1, Relaxed) % 100 == 0
            && let Some(text) = goals::placed_changes()
            && let dir = host.instance_dir().join("config")
        {
            let _ = std::fs::write(dir.join(PLACED_FILE), text);
        }
        // What follows is done to each doll when its level is in place: now, or in its own next tick.
        for (from, level, text) in goals::take_messages() {
            self.at_doll(
                host,
                from,
                Duration::from_secs(10),
                Box::new(move |_: &Mod, host: &mut dyn ServerHost| {
                    let data = DOLL.get(host, Holder::Entity(from)).unwrap_or_default();
                    // On its owner's head, a doll keeps its reports to itself: only what must be said is.
                    if goals::base_mode(data.mode) == goals::RIDE && level > 0 {
                        return;
                    }
                    say(host, from, &data, level, &text);
                }),
            );
        }
        // A wheel turn on a long doll inventory: the screen closes (keeping what it showed) and opens
        // again a row further on.
        let enders: Vec<u128> = ENDERS.lock().map(|mut e| std::mem::take(&mut *e)).unwrap_or_default();
        for player in enders {
            let Some((doll, _)) = OPEN.lock().ok().and_then(|o| o.get(&player).copied()) else { continue };
            let mine = known(doll).is_some_and(|k| k.doll.name == goals::MOSCOW && k.owner == player)
                || (worn::carried(doll) == Some(player) && doll_of(host, doll).is_some_and(|d| d.name == goals::MOSCOW));
            if mine {
                self.at_doll(host, doll, ORDER_WAIT, Box::new(move |m: &Mod, host: &mut dyn ServerHost| m.open_ender(host, player, doll)));
            }
        }
        // Clicks on Moscow's screen that go past an item's stack: done here, and her slots shown again.
        let clicks: Vec<(u128, usize, bool, bool)> = BIG_CLICKS.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default();
        for (player, slot, right, shift) in clicks {
            let Some((doll, window)) = OPEN.lock().ok().and_then(|o| o.get(&player).copied()) else { continue };
            let Some((offset, view)) = GRID_OPEN.lock().ok().and_then(|g| g.get(&player).copied()) else { continue };
            if !doll_of(host, doll).is_some_and(|d| d.name == goals::MOSCOW) {
                continue;
            }
            if doll_menu::big_click(host, player, doll, offset, view, slot, right, shift) {
                let size = DOLL.get(host, Holder::Entity(doll)).map_or(0, |d| d.items.len());
                let switch = size > 0 && has_rock_switch(goals::MOSCOW);
                let layout = goals::MenuLayout { slots: view, offset, total: size };
                let _ = doll_menu::refresh(host, player, doll, window, layout, switch);
            }
        }
        let switched = SWITCHED.lock().map(|mut pending| std::mem::take(&mut *pending)).unwrap_or_default();
        for (player, window) in switched {
            self.switch_keep_rock(host, player, window);
        }
        let turns: Vec<(u128, i32)> = SCROLLED.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default();
        let mut by_player: HashMap<u128, i32> = HashMap::new();
        for (player, rows) in turns {
            *by_player.entry(player).or_default() += rows;
        }
        for (player, rows) in by_player {
            if rows != 0
                && let Some((doll, _)) = OPEN.lock().ok().and_then(|o| o.get(&player).copied())
            {
                self.at_doll(
                    host,
                    doll,
                    Duration::from_secs(5),
                    Box::new(move |m: &Mod, host: &mut dyn ServerHost| {
                        if let Some((d, window)) = OPEN.lock().ok().and_then(|o| o.get(&player).copied())
                            && d == doll
                        {
                            m.scroll_inventory(host, player, doll, window, rows);
                        }
                    }),
                );
            }
        }
        // Every twenty jobs a doll does, it likes its owner a little more; a Netherite Horai only
        // for each quarry she finishes.
        let netherite = |id: u32| known(id).is_some_and(|k| k.doll.name == goals::NETHERITE_HORAI);
        // A giga quarry is worth a whole level to her: the points her level takes.
        let quarried = goals::take_quarried().into_iter().filter(|&(id, _)| netherite(id)).map(|(id, giga)| (id, giga, false));
        let prizes = goals::take_prizes().into_iter().map(|id| (id, false, true));
        let quarried: Vec<(u32, bool, bool)> = quarried.chain(prizes).collect();
        for (worker, giga, prize) in quarried {
            self.at_doll(
                host,
                worker,
                SAVE_WAIT,
                Box::new(move |m: &Mod, host: &mut dyn ServerHost| {
                    let holder = Holder::Entity(worker);
                    if DOLL.has(host, holder).unwrap_or(false) {
                        let mut data = DOLL.get(host, holder).unwrap_or_default();
                        let favour = if prize {
                            PRIZE_FAVOUR
                        } else if giga {
                            favour_level(data.favour).2
                        } else {
                            QUARRY_FAVOUR
                        };
                        m.add_favour(host, worker, &mut data, favour);
                        let _ = DOLL.set(host, holder, data);
                    }
                }),
            );
        }
        for worker in goals::take_worked().into_iter().filter(|&id| !netherite(id)) {
            self.at_doll(
                host,
                worker,
                SAVE_WAIT,
                Box::new(move |m: &Mod, host: &mut dyn ServerHost| {
                    let holder = Holder::Entity(worker);
                    if DOLL.has(host, holder).unwrap_or(false) {
                        let mut data = DOLL.get(host, holder).unwrap_or_default();
                        m.add_favour(host, worker, &mut data, WORK_FAVOUR);
                        let _ = DOLL.set(host, holder, data);
                    }
                }),
            );
        }
        // Reopened once the old screen has really closed (and saved what it showed).
        let waiting: Vec<(u128, u32, u8)> = REOPEN.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default();
        for (player, doll, tries) in waiting {
            let still_open = OPEN.lock().is_ok_and(|o| o.contains_key(&player)) || goals::chest_open().is_some();
            if !still_open {
                self.at_doll(host, doll, ORDER_WAIT, Box::new(move |m: &Mod, host: &mut dyn ServerHost| m.open_inventory(host, player, doll)));
            } else if tries < 40
                && let Ok(mut r) = REOPEN.lock()
            {
                r.push((player, doll, tries + 1));
            }
        }
        let pick: Vec<(u128, u32)> = PENDING_GUIGNOL.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        for (owner, doll) in pick {
            self.open_guignol_panel(host, owner, doll);
        }
        if MISSIONS.lock().is_ok_and(|m| m.contains_key(&event.entity)) {
            self.mission_tick(host, event.entity);
        }
        if joon_play::is_visiting(event.entity) {
            self.visit_tick(host, event.entity);
        }
        remote::doll_tick(host, event.entity);
        let asked: Vec<(u128, u32)> = PENDING_BAUBLES.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        for (player, doll) in asked {
            self.at_doll(host, doll, ORDER_WAIT, Box::new(move |m: &Mod, host: &mut dyn ServerHost| m.open_baubles(host, player, doll)));
        }
        // Wakasagi's catches, into her inventory; what doesn't fit, to her owner.
        for (doll, item) in goals::take_catches() {
            let Some(mut items) = goals::inventory(doll) else { continue };
            let mut stack = ItemStack::new(item, 1);
            // Treasure comes in enchanted, as a player's does: the book, the bow, the rod.
            if ENCHANTED_CATCHES.contains(&item)
                && let Some(enchanted) = enchant_catch(host, doll, &stack)
            {
                stack = enchanted;
            }
            let max = max_stack_size(host, &stack.item).unwrap_or(64);
            if store_some(&mut items, &stack, max) > 0
                && let Some(k) = known(doll)
            {
                give_to_owner(host, k.owner, vec![stack]);
            }
            goals::put_inventory(doll, items.clone());
            self.store_items(host, doll, items, false);
            // And the experience a catch gives, as a player's rod does: kept for the glass bottle.
            let xp = fishing_xp(CATCH_ROLLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) ^ doll);
            self.at_doll(
                host,
                doll,
                SAVE_WAIT,
                Box::new(move |_: &Mod, host: &mut dyn ServerHost| {
                    let holder = Holder::Entity(doll);
                    if let Ok(mut data) = DOLL.get(host, holder) {
                        data.xp = data.xp.saturating_add(xp);
                        let _ = DOLL.set(host, holder, data);
                    }
                }),
            );
        }
        let pending: Vec<(u128, u32)> = PENDING.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
        for (player, doll) in pending {
            self.at_doll(host, doll, ORDER_WAIT, Box::new(move |m: &Mod, host: &mut dyn ServerHost| m.open_inventory(host, player, doll)));
        }
        // What the chest menu left in a doll, and what the dolls' own jobs changed.
        let owners = goals::guarded_owners();
        if !owners.is_empty() {
            let players = host.server_players();
            for owner in owners {
                goals::set_owner_at(owner, players.iter().find(|p| p.uuid == owner).map(|p| p.position));
            }
        }
        for (from, at, healed, love) in goals::take_eaten() {
            self.at_doll(
                host,
                from,
                SAVE_WAIT,
                Box::new(move |m: &Mod, host: &mut dyn ServerHost| {
                    if let Some(level) = host.entity(from).and_then(|e| e.level(host)) {
                        level.play_sound(host, "minecraft:entity.generic.eat", at, mod_api::SoundSource::Neutral, 0.6, 1.3);
                    }
                    let holder = Holder::Entity(from);
                    if love && DOLL.has(host, holder).unwrap_or(false) {
                        let mut data = DOLL.get(host, holder).unwrap_or_default();
                        m.add_favour(host, from, &mut data, healed.round().max(1.0) as u32);
                        let _ = DOLL.set(host, holder, data);
                    }
                }),
            );
        }
        for (from, items) in goals::take_chest_closed() {
            self.store_items(host, from, items, true);
        }
        for (from, items) in goals::take_inventory_changes() {
            if goals::chest_open() != Some(from) && known(from).is_some() {
                self.store_items(host, from, items, false);
            }
        }
        let done = HIGHLIGHT.lock().ok().and_then(|mut h| match *h {
            Some((id, at)) if at.elapsed() > HIGHLIGHT_FOR => h.take().map(|(id, _)| id).filter(|_| id != 0),
            _ => None,
        });
        if let Some(id) = done {
            set_glowing(host, id, false);
        }
        // A broom (Magic Brooms) is a player's mount: no doll shoots it.
        if event.kind.starts_with("horizon_magic_brooms:") {
            goals::spare_mount(event.entity);
            // Who is on it: Patchouli may shoot another player's.
            let riders = host.entity(event.entity).and_then(|e| e.passengers(host)).unwrap_or_default();
            let rider = PLAYER_IDS.lock().ok().and_then(|ids| riders.iter().find_map(|r| ids.get(&r.id()).copied()));
            goals::set_rider(event.entity, rider);
            if goals::take_struck(event.entity)
                && let Some(broom) = host.entity(event.entity)
                && broom.eject_passengers(host)
            {
                goals::set_rider(event.entity, None);
            }
        }
        if event.kind == LEGACY_KIND {
            self.convert_legacy(host, event.entity);
            return;
        }
        if event.kind != KIND {
            return;
        }
        let id = event.entity;
        let holder = Holder::Entity(id);
        if !DOLL.has(host, holder).unwrap_or(false) {
            return;
        }
        // Dead, it still ticks while its body falls over: it was forgotten as it died, and must not
        // be known again, holding a place and a number no doll has.
        if !stands(host.entity(id).and_then(|e| host.living(e)).map(|l| l.health(host))) {
            forget(id);
            return;
        }
        // Its level is in place now: what waited for it.
        self.run_later(host, id);
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        if data.phantom
            && !tend::is_phantom(id)
            && !tend::is_clone(id)
            && !host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned()).is_some_and(|d| tend::clone_back(id, &data, &d))
        {
            forget(id);
            if let Some(e) = host.entity(id) {
                e.remove(host, mod_api::RemovalReason::Discarded);
            }
            return;
        }
        if data.summoned {
            if summons::is(id) {
                summons::ticked(id);
            } else {
                forget(id);
                if let Some(e) = host.entity(id) {
                    e.remove(host, mod_api::RemovalReason::Discarded);
                }
                return;
            }
        }
        if data.phantom && memory::take_cleared(data.tag) {
            forget(id);
            if let Some(e) = host.entity(id) {
                e.remove(host, mod_api::RemovalReason::Discarded);
            }
            return;
        }
        tend::note_guignol(id, data.guignol);
        if known(id).is_none_or(|k| k.owner != data.owner) {
            let Some(doll) = doll_of(host, id) else {
                if first_time(&TICK_SEEN, id) {
                    let name = host.entity(id).and_then(|e| e.name(host));
                    debug(host, &format!("tick {id}: has doll data but is named {name:?}"));
                }
                return;
            };
            if first_time(&TICK_SEEN, id) {
                debug(host, &format!("tick {id} {:?}: mode {} owner set {}", doll.name, data.mode, data.owner != 0));
            }
            // A doll saved before its inventory grew gets the rest of its slots, and what it wore
            // (its last four, and the shield before them) moves to its new last ones.
            let want = slots_for(doll, &data);
            if grow_items(&mut data.items, want) {
                let _ = DOLL.set(host, holder, data.clone());
            }
            // A Goliath left riding by an older version gets down.
            if is_goliath(doll.name) && data.mode == goals::RIDE {
                data.mode = goals::STANDBY;
                let _ = DOLL.set(host, holder, data.clone());
            }
            goals::put_inventory(id, data.items.clone());
            remember(id, doll, &data);
            // The first version stood by with NoAI, which would stop the goals now.
            if let Some(entity) = host.entity(id) {
                entity.merge_nbt(host, [("NoAI".into(), Tag::Byte(0))].into());
            }
        }
        if goals::inventory(id).is_none() {
            goals::put_inventory(id, data.items.clone());
        }
        // Loaded again (its chunk or level back), a doll has a new id: the one it had goes.
        if let Some(uuid) = host.entity(id).and_then(|e| e.uuid(host))
            && let Some(old) = claim(id, uuid)
        {
            debug(host, &format!("tick {id}: the doll known as {old} until it was loaded again"));
        }
        // And by its own id, saved with it, whatever its entity's UUID says.
        if data.tag == 0 {
            data.tag = new_tag();
            let _ = DOLL.set(host, holder, data.clone());
        }
        for old in claim_tag(id, data.tag) {
            debug(host, &format!("tick {id}: the doll known as {old} until it was loaded again"));
        }
        if answer_call(host, id, data.tag) {
            return;
        }
        // What it carries is saved with it every tick: a save that was missed is made up here,
        // before its level goes or the doll is picked up.
        if goals::chest_open() != Some(id)
            && let Some(live) = goals::inventory(id)
            && live != data.items
        {
            data.items = live;
            if let Some(doll) = doll_of(host, id) {
                remember(id, doll, &data);
            }
            let _ = DOLL.set(host, holder, data.clone());
        }
        tell_state(id, &data);
        if let Some(e) = host.entity(id)
            && let (Some(at), Some(level)) = (e.position(host), e.level(host))
        {
            let dimension = level.dimension_id().to_owned();
            goals::set_hostile(id, data.hostile && data.enabled);
            SEEN.lock().ok().map(|mut s| s.insert(id, Seen { dimension: dimension.clone(), at, mode: data.mode, enabled: data.enabled, hostile: data.hostile, when: Instant::now() }));
            // Put on standby, it keeps to the block it is on; set to any other mode, it lets it go.
            // Through a portal, it keeps to where it came out. (One saved before 0.47.6 has no
            // dimension with its block: this one.)
            let kept = data.standby_at.filter(|_| data.standby_in.as_ref().is_none_or(|d| *d == dimension));
            let block = standby_block(data.mode, kept, at);
            let block_in = block.map(|_| dimension.clone());
            if block != data.standby_at || block_in != data.standby_in {
                data.standby_at = block;
                data.standby_in = block_in;
                let _ = DOLL.set(host, holder, data.clone());
            }
            // Taken far off it, it goes back, once its block's chunk is there to stand in.
            if let Some(b) = block
                && goals::far_off_standby(b, at)
                && !goals::on_mission(id)
                && !goals::driven(id)
                && host.chunk(level, [b[0] >> 4, b[2] >> 4]).is_some()
            {
                teleport_mob(host, &dimension, id, [f64::from(b[0]) + 0.5, f64::from(b[1]), f64::from(b[2]) + 0.5]);
            }
        }
        goals::set_standby_at(id, data.standby_at);
        let (level, into, need) = favour_level(data.favour);
        goals::set_level(id, level);
        if let Some(doll) = doll_of(host, id) {
            dress(host, id, doll, &data.items, level);
        }
        // Its health as the server has it: a client is never sent a doll's max health.
        let living = host.entity(id).and_then(|e| host.living(e));
        let health = living.and_then(|l| l.health(host)).map_or(0, |h| h.max(0.0).ceil() as u32);
        let max = living.and_then(|l| l.max_health(host)).map_or(0, |m| m.max(0.0).round() as u32);
        if let Ok(mut shown) = FAVOUR_SHOWN.lock() {
            shown.insert(id, (level, into, need, health, max));
        }
        // The Pacifier: an earlier form's look, and its jobs (Moscow only looks like Russia).
        let own = doll_of(host, id).map_or("", |d| d.name);
        let pacified = pacified_form(own, &data);
        goals::set_acts_as(id, pacified.filter(|_| own != goals::MOSCOW));
        if let Ok(mut looks) = LOOKS_SHOWN.lock() {
            if wears_pacifier(&data) {
                let back = pacified.and_then(|f| earlier_forms(own).iter().position(|e| *e == f)).map_or(0, |i| i as u8 + 1);
                looks.insert(id, (back, pacifier_drawn(pacified.unwrap_or(own))));
            } else {
                looks.remove(&id);
            }
        }
        if let Ok(mut names) = NAMES_SHOWN.lock() {
            if data.nickname.is_empty() {
                names.remove(&id);
            } else {
                names.insert(id, data.nickname.clone());
            }
        }
        goals::set_keep_rock(id, data.keep_rock);
        if GRID_OPEN.lock().is_ok_and(|g| g.is_empty()) && !BAUBLE_OPEN.lock().is_ok_and(|o| o.values().any(|(d, _)| *d == id)) {
            goals::set_baubles(id, worn_names(&data));
        }
        // Aya on her owner's head: Speed II and Jump Boost II.
        // Patchouli on her owner's head: Slowness while she rides.
        let riding_name = known(id).map(|k| k.doll.name).filter(|_| data.enabled && goals::base_mode(data.mode) == goals::RIDE);
        let due_now = host.entity(id).is_some_and(|_| ANCHOR_TICKS.lock().is_ok_and(|t| t.get(&id).copied().unwrap_or(0) == 0));
        if riding_name == Some(goals::AYA) && due_now {
            add_riding_effect(host, data.owner, "minecraft:speed", 1);
            add_riding_effect(host, data.owner, "minecraft:jump_boost", 1);
        }
        // Eirin on her owner's head: Regeneration II while she rides.
        if riding_name == Some(goals::EIRIN) && due_now {
            add_riding_effect(host, data.owner, "minecraft:regeneration", 1);
        }
        if riding_name == Some(goals::PATCHOULI) && due_now {
            add_riding_effect(host, data.owner, "minecraft:slowness", 0);
        }
        // What the others give from there: Haste, Strength, and the mod's own two.
        if due_now && let Some((effect, amplifier)) = riding_name.and_then(worn::gift) {
            add_riding_effect(host, data.owner, effect, amplifier);
        }
        let viewer = OPEN.lock().ok().and_then(|o| o.iter().find(|(_, (d, _))| *d == id).map(|(p, _)| *p));
        if let Some(player) = viewer
            && let Some(contents) = host.menu_contents(player)
            && let Ok(mut v) = MENU_VIEWS.lock()
            && let Some(view) = v.get_mut(&player)
        {
            // Her storage slots, then the row of extension slots.
            view.empty = (0..view.view).map(|i| contents.get(i).is_none_or(Option::is_none)).collect();
        }
        if let Some(uuid) = host.entity(id).and_then(|e| e.uuid(host))
            && let Ok(mut u) = UUIDS.lock()
        {
            u.insert(uuid, id);
        }
        let due = ANCHOR_TICKS.lock().is_ok_and(|mut t| {
            let n = t.entry(id).or_default();
            *n = (*n + 1) % 20;
            *n == 0
        });
        if due
            && data.mode != goals::FOLLOW
            && known(id).is_some_and(|k| follow_only(k.doll.name))
        {
            data.mode = goals::FOLLOW;
            tell_state(id, &data);
            let _ = DOLL.set(host, holder, data.clone());
        }
        if due && self.lost_patrol(host, id, &mut data) {
            return;
        }
        if due {
            self.use_points(host, id, &mut data);
            self.void_filtered(host, id, &mut data);
            // Every doll wears one for Touhou Items, whose danmaku flies through its owner's own.
            let of = if data.owner == 0 || data.hostile || tend::is_clone(id) { String::new() } else { format!("{OF_TAG}{:032x}", data.owner) };
            if let Some(e) = host.entity(id) {
                let tags = e.tags(host).unwrap_or_default();
                for old in tags.iter().filter(|t| t.starts_with(OF_TAG) && **t != of) {
                    e.remove_tag(host, old);
                }
                if !of.is_empty() && !tags.contains(&of) {
                    e.add_tag(host, &of);
                }
            }
            // Yukari wears her owner's tag for Yukari Gaps to know them by.
            if known(id).is_some_and(|k| k.doll.name == goals::YUKARI) {
                let tag = owner_tag(data.owner);
                if let Some(e) = host.entity(id)
                    && !e.tags(host).is_some_and(|t| t.contains(&tag))
                {
                    for old in e.tags(host).unwrap_or_default().into_iter().filter(|t| t.starts_with("alice_dolls.owner.")) {
                        e.remove_tag(host, &old);
                    }
                    e.add_tag(host, &tag);
                }
            }
            // Russia and Moscow earn favour for each quarter hour they follow their bound doll.
            let following = data.bound != 0
                && data.enabled
                && data.mode != goals::STANDBY
                && known(id).is_some_and(|k| k.doll.name == goals::RUSSIA || k.doll.name == goals::MOSCOW)
                && UUIDS.lock().is_ok_and(|u| u.contains_key(&data.bound));
            let earned = following
                && FOLLOWED.lock().is_ok_and(|mut f| {
                    let s = f.entry(id).or_default();
                    *s += 1;
                    let full = *s >= FOLLOW_FAVOUR_SECONDS;
                    if full {
                        *s = 0;
                    }
                    full
                });
            if earned {
                self.add_favour(host, id, &mut data, RUSSIA_FAVOUR);
                let _ = DOLL.set(host, holder, data.clone());
            }
            self.anchor_work(host, id, &mut data);
            if !data.summoned && absorb_xp(host, id, &mut data) {
                let _ = DOLL.set(host, holder, data.clone());
            }
        }
        let moscow = known(id).is_some_and(|k| k.doll.name == goals::MOSCOW);
        // Russia follows the doll she's bound to as Moscow does (but takes nothing from it).
        let russia = known(id).is_some_and(|k| k.doll.name == goals::RUSSIA);
        if russia {
            let to = (data.bound != 0).then(|| UUIDS.lock().ok().and_then(|u| u.get(&data.bound).copied())).flatten();
            goals::set_bound(id, to);
        }
        // On a head: whose, for the baubles it shares with them.
        if !goals::riding(id) {
            HEAD_RIDERS.lock().ok().map(|mut r| r.remove(&id));
        } else {
            let now = worn::TICKS.load(std::sync::atomic::Ordering::Relaxed);
            let seen = HEAD_RIDERS.lock().ok().and_then(|mut r| r.get_mut(&id).map(|e| {
                e.1 = now;
            }));
            if seen.is_none() || RIDER_CHECK.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 20 == 0 {
                let player = known(id)
                    .and_then(|k| host.server_players().into_iter().find(|p| p.uuid == k.owner))
                    .map_or(0, |p| p.entity_id);
                if player != 0 {
                    HEAD_RIDERS.lock().ok().map(|mut r| r.insert(id, (player, now)));
                }
            }
        }
        if known(id).is_some_and(|k| k.doll.name == goals::GRAND_GUIGNOL) {
            cook(host, id);
        }
        // Every doll at work picks up what is dropped around it, but Yukari.
        let yukari = known(id).is_some_and(|k| k.doll.name == goals::YUKARI);
        // A storage doll whose menu says so leaves them, and walks to none.
        let no_collect = (moscow || russia) && data.no_collect;
        if no_collect {
            goals::set_item_target(id, None);
        }
        if !yukari && !no_collect && !data.summoned && data.enabled && matches!(goals::base_mode(data.mode), goals::PATROL | goals::FOLLOW | goals::SECRET | goals::SECRET_ALL | goals::GIGA | goals::BLOOM) {
            // Russia and Moscow: round the doll they follow too, when it is here.
            let around = if moscow || russia {
                UUIDS
                    .lock()
                    .ok()
                    .and_then(|u| u.get(&data.bound).copied())
                    .and_then(|b| host.entity(b))
                    .filter(|&b| b.level(host).map(|l| l.dimension_id().to_owned()) == host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned()))
                    .and_then(|b| b.position(host))
            } else {
                None
            };
            let picked = collect(host, id, moscow, around);
            if picked > 0 {
                // What it picked up is in its saved data now.
                data = DOLL.get(host, holder).unwrap_or(data);
                if moscow || russia {
                    self.add_favour(host, id, &mut data, RUSSIA_FAVOUR * picked);
                    let _ = DOLL.set(host, holder, data.clone());
                }
            }
        } else {
            goals::set_item_target(id, None);
        }
        if moscow || russia {
            let to = (data.bound != 0).then(|| UUIDS.lock().ok().and_then(|u| u.get(&data.bound).copied())).flatten();
            goals::set_bound(id, to);
            let due = MOSCOW_TICKS.lock().is_ok_and(|mut t| {
                let n = t.entry(id).or_default();
                *n = (*n + 1) % 20;
                *n == 0
            });
            if due && data.enabled && data.mode != goals::STANDBY {
                self.pull_from_dolls(host, id, &mut data, moscow);
                if let Some(doll) = doll_of(host, id) {
                    remember(id, doll, &data);
                }
                let _ = DOLL.set(host, holder, data);
            }
        }
    }

    /// A dead doll leaves itself and what it carried, nothing of its body's own, and they go
    /// straight to its owner. They drop where it died only when the owner is away or has no room.
    fn loot_drops(&self, host: &mut dyn ServerHost, event: &mut LootDropsEvent<'_>) {
        if let Some((pos, _)) = event.context.block {
            // Broken, it is no longer a placed block, nor an anchor.
            goals::unmark_placed(pos);
            if event.context.table.contains("doll_anchor")
                && let Ok(mut a) = ANCHORS.lock()
            {
                a.retain(|x| x.1 != pos);
                RADII.lock().ok().map(|mut r| r.remove(&pos));
                ANCHORS_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            // A block the player broke: a Diamond or Netherite Horai on their head digs on.
            if let Some(player) = event.context.player {
                goals::player_dug(player, pos);
                let dimension = event.context.dimension.to_owned();
                backs::smelt_drops(host, player, &dimension, event.drops);
            }
        }
        let Some((id, KIND)) = event.context.entity else {
            return;
        };
        if DIED.lock().is_ok_and(|mut d| d.remove(&id)) {
            event.drops.clear();
            return;
        }
        if let Some(mut k) = forget(id) {
            // What it carried when it died, not what was last saved.
            let holder = Holder::Entity(id);
            if goals::chest_open() == Some(id) {
                if let Ok(data) = DOLL.get(host, holder) {
                    k.items = data.items;
                }
            } else if let Some(live) = goals::inventory(id) {
                k.items = live;
            }
            if let Ok(data) = DOLL.get(host, holder) {
                k.baubles = data.baubles;
                k.extensions = data.extensions;
            }
            event.drops.clear();
            let left = give_to_owner(host, k.owner, belongings(&k));
            let left: Vec<_> = left.iter().filter_map(|stack| stack.to_game(host)).collect();
            event.drops.extend(left);
            return;
        }
        // A doll the mod no longer knows leaves nothing of its body.
        event.drops.clear();
    }

    // Touhou Little Maid's danmaku enchantments (`caster_enchants`).
    fn projectile_launch(&self, host: &mut dyn ServerHost, event: &mut mod_api::ProjectileLaunchEvent<'_>) {
        caster_enchants::launched(host, event);
    }

    fn hears_projectile_impacts(&self, _: &dyn Host, event: &mut mod_api::HearsProjectileImpactsEvent) {
        event.hears = true;
    }

    fn projectile_impact(&self, host: &mut dyn ServerHost, event: &mut mod_api::ProjectileImpactEvent<'_>) -> Flow {
        caster_enchants::impact(host, event)
    }

    /// Ooedo walks away from its own blasts, and from everyone else's.
    /// Who hurt a doll, or a player: the dolls remember it for half a minute and fight back (a doll
    /// at a mob, or at a player who hurt it or its owner). A doll's own owner is never its foe.
    fn living_fall(&self, _: &dyn mod_api::LoopContext, event: &mut mod_api::LivingFallEvent<'_>) -> Flow {
        let worn = PLAYER_IDS.lock().ok().and_then(|ids| ids.get(&event.entity).copied()).is_some_and(tend::worn_by);
        if worn || tend::wearer(event.entity) {
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn living_incoming_damage(&self, _: &mut dyn LevelRandomHost, event: &mut LivingIncomingDamageEvent<'_>) -> Flow {
        if possess::damage(event.entity, event.source.damage_type, event.container.new_damage(), event.source.causing) {
            return Flow::Cancel;
        }
        // Their owner's danmaku, spells and shots do a doll no harm: only their own hand does.
        if event.kind == KIND
            && !goals::by_hand(event.source.damage_type)
            && let (Ok(victim), Ok(by)) = (u32::try_from(event.entity), u32::try_from(event.source.causing))
            && let Some(by) = PLAYER_IDS.lock().ok().and_then(|ids| ids.get(&by).copied())
            && !goals::is_hostile(victim)
            && !tend::is_clone(victim)
            && known(victim).is_some_and(|k| k.owner == by)
        {
            return Flow::Cancel;
        }
        // A phantom Eirin's arrow does nothing to her caller or their dolls.
        if event.source.direct != event.source.causing
            && let (Ok(victim), Ok(by)) = (u32::try_from(event.entity), u32::try_from(event.source.causing))
            && summons::is(by)
            && let Some(k) = known(by)
            && (known(victim).is_some_and(|v| v.owner == k.owner)
                || PLAYER_IDS.lock().is_ok_and(|ids| ids.get(&victim) == Some(&k.owner)))
        {
            return Flow::Cancel;
        }
        // A phantom clone strikes half as hard as her doll.
        if let Ok(by) = u32::try_from(event.source.causing)
            && tend::is_clone(by)
            && !summons::is(by)
        {
            let d = event.container.new_damage();
            event.container.set_new_damage(d * tend::CLONE_HARM);
        }
        if let Ok(id) = u32::try_from(event.entity)
            && let Some(harm) = tend::phantom_harm(id, event.container.new_damage())
        {
            if harm <= 0.0 {
                return Flow::Cancel;
            }
            event.container.set_new_damage(harm);
        }
        if event.kind == "minecraft:player"
            && !armour_bypassed(event.source.damage_type)
            && let Ok(victim) = u32::try_from(event.entity)
            && let Some(kept) = PLAYER_IDS.lock().ok().and_then(|ids| ids.get(&victim).copied()).and_then(tend::worn_protection)
        {
            event.container.set_new_damage(event.container.new_damage() * kept);
        }
        let mut lance = false;
        if let (Ok(victim), Ok(striker)) = (u32::try_from(event.entity), u32::try_from(event.source.causing))
            && let Some(blow) = tend_lance::blow(striker, victim, event.source.damage_type)
        {
            event.container.set_new_damage(blow);
            lance = true;
        }
        // A blow in her flight's assault boost: a charging kick.
        if let (Ok(victim), Ok(striker)) = (u32::try_from(event.entity), u32::try_from(event.source.causing))
            && victim != striker
            && event.source.direct == event.source.causing
            && let Some(uuid) = PLAYER_IDS.lock().ok().and_then(|ids| ids.get(&striker).copied())
            && tend::kicks(uuid, victim)
        {
            let k = if lance { tend_flight::LANCE_KICK } else { tend_flight::KICK };
            event.container.set_new_damage(event.container.new_damage() * k);
        }
        // A player wearing Eirin on their head who strikes another player heals them by what the blow
        // would have done: no harm, so no knockback and no fire either.
        if event.kind == "minecraft:player"
            && event.source.damage_type.strip_prefix("minecraft:").unwrap_or(event.source.damage_type) == "player_attack"
            && let (Ok(victim), Ok(striker)) = (u32::try_from(event.entity), u32::try_from(event.source.causing))
            && victim != striker
            && let Some((victim, striker)) = PLAYER_IDS.lock().ok().and_then(|ids| Some((*ids.get(&victim)?, *ids.get(&striker)?)))
            && wears_eirin(striker)
        {
            let amount = event.container.new_damage();
            if amount > 0.0 {
                goals::heal_player(victim, amount);
            }
            return Flow::Cancel;
        }
        // London on the back: a pearl's landing does no harm. Ooedo: blasts do half.
        if event.kind == "minecraft:player"
            && let Ok(victim) = u32::try_from(event.entity)
            && let Some(victim) = PLAYER_IDS.lock().ok().and_then(|ids| ids.get(&victim).copied())
        {
            if backs::pearl_spared(victim, event.source.damage_type) {
                return Flow::Cancel;
            }
            let factor = backs::explosion_factor(victim, event.source.damage_type);
            if factor < 1.0 {
                let harm = event.container.new_damage();
                event.container.set_new_damage(harm * factor);
            }
        }
        // Danmaku Power: a player's danmaku and magic hit harder. (Not a shot that does no harm, as a
        // snowball's, nor what they do to themselves.)
        if event.entity != event.source.causing
            && event.container.new_damage() > 0.0
            && let Ok(striker) = u32::try_from(event.source.causing)
            && let Some(striker) = PLAYER_IDS.lock().ok().and_then(|ids| ids.get(&striker).copied())
        {
            let bonus = worn::danmaku_bonus(striker, event.source.damage_type);
            if bonus > 0.0 {
                let harm = event.container.new_damage();
                event.container.set_new_damage(harm + bonus);
            }
        }
        caster_enchants::on_hurt(event);
        if event.container.new_damage() > 0.0
            && let (Ok(victim), Ok(striker)) = (u32::try_from(event.entity), u32::try_from(event.source.causing))
            && goals::wears(striker, FIRE_CHIP)
            && BLOWS.lock().is_ok_and(|mut b| third_blow(b.entry(striker).or_default()))
        {
            BURN.lock().ok().map(|mut b| b.push(victim));
        }
        // A golem a player strikes: her doll on their hotbar fights it too.
        if matches!(event.kind, "minecraft:iron_golem" | "minecraft:snow_golem")
            && event.container.new_damage() > 0.0
            && let (Ok(victim), Ok(striker)) = (u32::try_from(event.entity), u32::try_from(event.source.causing))
            && let Some(player) = PLAYER_IDS.lock().ok().and_then(|ids| ids.get(&striker).copied())
        {
            tend::golem_struck(victim, player);
        }
        remember_attack(event);
        // No doll suffocates: one on its owner's head in a low tunnel, or digging, is inside a block.
        if event.kind == KIND
            && event.source.damage_type.ends_with("in_wall")
            && u32::try_from(event.entity).ok().and_then(known).is_some()
        {
            return Flow::Cancel;
        }
        // Ooedo, for ten seconds after it goes off, takes no harm at all.
        if event.kind == KIND
            && u32::try_from(event.entity).is_ok_and(goals::just_blasted)
        {
            return Flow::Cancel;
        }
        if event.kind == KIND
            && u32::try_from(event.entity).ok().and_then(known).is_some_and(|k| k.doll.name == goals::GRAND_GUIGNOL)
        {
            return Flow::Cancel;
        }
        // Joon, out trading, can't be hurt by anything.
        if event.kind == KIND && u32::try_from(event.entity).is_ok_and(joon_play::is_visiting) {
            return Flow::Cancel;
        }
        // A doll never drowns.
        if event.kind == KIND
            && event.source.damage_type.strip_prefix("minecraft:").unwrap_or(event.source.damage_type) == "drown"
            && u32::try_from(event.entity).ok().and_then(known).is_some()
        {
            return Flow::Cancel;
        }
        // Baubles: each turns away its kind of harm (Touhou Little Maid's `onInjured`).
        if event.kind == KIND
            && let Ok(id) = u32::try_from(event.entity)
            && known(id).is_some()
        {
            let worn = goals::baubles(id);
            if let Some(b) = worn.iter().find(|b| bauble_guards(b, event.source.damage_type)) {
                // NimbleFabricBauble: a shot it dodges by teleporting.
                if &**b == "alice_dolls:nimble_fabric" {
                    goals::request_dodge(id);
                }
                return Flow::Cancel;
            }
        }
        // A doll on its owner's head shares its baubles with them: the harm they turn away from the
        // doll, they turn away from the head it sits on (lava and fire too, with the fire bauble).
        // Only a doll there now: not one taken onto their back, where its baubles do nothing.
        if event.kind == "minecraft:player"
            && event.entity != 0
            && let Ok(mut riders) = HEAD_RIDERS.lock()
        {
            let now = worn::TICKS.load(std::sync::atomic::Ordering::Relaxed);
            riders.retain(|_, (_, seen)| rider_fresh(now, *seen));
            let guarded = riders
                .iter()
                .filter(|(d, (p, _))| i64::from(*p) == i64::from(event.entity) && goals::riding(**d))
                .any(|(d, _)| goals::baubles(*d).iter().any(|b| bauble_guards(b, event.source.damage_type)));
            if guarded {
                return Flow::Cancel;
            }
        }
        // A doll with a shield blocks three blows in four from a mob or a shot.
        if event.kind == KIND
            && (event.source.causing > 0 || event.source.direct > 0)
            && let Ok(id) = u32::try_from(event.entity)
            && known(id).is_some()
            && goals::has_shield(id)
        {
            let mut x = SHIELD_ROLL.load(std::sync::atomic::Ordering::Relaxed);
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            SHIELD_ROLL.store(x, std::sync::atomic::Ordering::Relaxed);
            if x % 4 != 0 {
                return Flow::Cancel;
            }
        }
        // No doll takes a fox's bite.
        if event.kind == KIND
            && u32::try_from(event.entity).ok().and_then(known).is_some()
            && u32::try_from(event.source.causing).is_ok_and(goals::is_fox)
        {
            return Flow::Cancel;
        }
        // What it wears turns aside its share of the blow, as a player's armour does. The game's own
        // armour pass leaves a doll alone: its type has no attribute map for the pieces to count on.
        if event.kind == KIND
            && let Ok(id) = u32::try_from(event.entity)
            && let Some(k) = known(id)
            && !armour_bypassed(event.source.damage_type)
        {
            let items = goals::inventory(id).unwrap_or(k.items);
            let (armour, toughness) = armour_of(&worn_wanted(k.doll, &items));
            let damage = event.container.new_damage();
            if armour > 0.0 && damage > 0.0 {
                event.container.set_new_damage(damage_after_armour(damage, armour, toughness));
            }
        }
        if event.kind != KIND || !event.source.damage_type.ends_with("explosion") {
            return Flow::Continue;
        }
        let ooedo = u32::try_from(event.entity).ok().and_then(known).is_some_and(|k| k.doll.name == goals::OOEDO);
        if ooedo { Flow::Cancel } else { Flow::Continue }
    }

    /// Its owner respawned: every doll that was following them or on their head comes to them, and
    /// carries on as it was.
    fn player_respawned(&self, host: &mut dyn ServerHost, event: &mut PlayerRespawnedEvent<'_>) {
        let owner = event.player;
        tend_lance::returned(host, owner);
        let Some(player) = host.server_players().into_iter().find(|p| p.uuid == owner) else { return };
        let ids: Vec<u32> = KNOWN
            .lock()
            .map(|k| k.iter().filter(|(_, k)| k.owner == owner).map(|(id, _)| *id).collect())
            .unwrap_or_default();
        let mut n = 0u32;
        for id in ids {
            let holder = Holder::Entity(id);
            if !DOLL.has(host, holder).unwrap_or(false) {
                continue;
            }
            let data = DOLL.get(host, holder).unwrap_or_default();
            if data.phantom || tend::is_clone(id) || !data.enabled || !matches!(goals::base_mode(data.mode), goals::FOLLOW | goals::RIDE) {
                continue;
            }
            let a = f64::from(n) * 2.4;
            let at = [player.position[0] + a.cos() * 0.8, player.position[1], player.position[2] + a.sin() * 0.8];
            if teleport_mob(host, &player.dimension, id, at) {
                n += 1;
            }
        }
    }

    /// The Ultramarine Orb Elixir and the Totem of Undying in a doll's bauble slot: it doesn't die,
    /// once, and the bauble is used up (Touhou Little Maid's `ExtraLifeBauble`, `UndyingTotemBauble`).
    fn item_toss(&self, host: &mut dyn ServerHost, event: &mut mod_api::ItemTossEvent) -> Flow {
        if let Some(stack) = event.item.stack(host)
            && let Some(stack) = ItemStack::from_game(host, &stack)
            && tend::is_hers(&stack)
            && host.give_doll_stack(event.player, stack).is_none()
        {
            return Flow::Cancel;
        }
        Flow::Continue
    }

    /// Nor dropped when her owner dies: she comes back to them when they live again.
    fn living_drops(&self, host: &mut dyn ServerHost, event: &mut mod_api::LivingDropsEvent<'_>) -> Flow {
        // A mob a doll killed: no head (only a charged creeper's blast gives one).
        let by_doll = [event.source.causing, event.source.direct]
            .into_iter()
            .filter_map(|id| u32::try_from(id).ok())
            .any(|id| id != 0 && (tend::is_phantom(id) || known(id).is_some()));
        if by_doll {
            event.drops.retain(|d| {
                !ItemStack::from_game(host, &d.stack).is_some_and(|s| {
                    matches!(s.item.as_str(), "minecraft:zombie_head" | "minecraft:skeleton_skull" | "minecraft:creeper_head" | "minecraft:piglin_head")
                })
            });
        }
        if event.kind == "minecraft:player" {
            event.drops.retain(|d| !ItemStack::from_game(host, &d.stack).is_some_and(|s| tend::is_hers(&s)));
        }
        Flow::Continue
    }

    fn living_death(&self, host: &mut dyn ServerHost, event: &mut LivingDeathEvent<'_>) -> Flow {
        let id = event.entity;
        if event.kind == KIND && tend::is_phantom(id) && self.phantom_fell(host, id) {
            return Flow::Cancel;
        }
        // A mob with a head in the game, killed by a doll: it leaves its head, which the doll picks up.
        if let Some(head) = mob_head(event.kind)
            && u32::try_from(event.source.causing).ok().is_some_and(|c| known(c).is_some() && !tend::is_phantom(c))
            && let Some(e) = host.entity(id)
            && let (Some(at), Some(level)) = (e.position(host), e.level(host))
        {
            let dimension = level.dimension_id().to_owned();
            let item: Compound = [("id".into(), Tag::String(head.into())), ("count".into(), Tag::Int(1))].into();
            let nbt: Compound = [("Item".into(), Tag::Compound(item)), ("PickupDelay".into(), Tag::Short(10))].into();
            host.summon(&dimension, "minecraft:item", [at[0], at[1] + 0.5, at[2]], nbt);
        }
        if event.kind == KIND
            && known(id).is_some_and(|k| k.doll.name == goals::GRAND_GUIGNOL)
            && let Some(dimension) = host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned())
        {
            let full = goals::base_health(goals::GRAND_GUIGNOL);
            set_health(host, &dimension, id, full);
            return Flow::Cancel;
        }
        if event.kind == KIND && tend::is_clone(id) {
            summons::gone(id);
            tend::clone_gone(id);
            forget(id);
            return Flow::Continue;
        }
        if event.kind == KIND
            && tend::is_guignol(id)
            && !matches!(event.source.damage_type, "minecraft:out_of_world" | "minecraft:generic_kill")
            && let Some(dimension) = host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned())
        {
            let full = levelled_health_of(host, id);
            if set_health(host, &dimension, id, full) {
                return Flow::Cancel;
            }
        }
        if event.kind != KIND || (known(id).is_none() && doll_of(host, id).is_none()) {
            return Flow::Continue;
        }
        if matches!(event.source.damage_type, "minecraft:out_of_world" | "minecraft:generic_kill") {
            return doll_dies(host, id);
        }
        let worn = goals::baubles(id);
        let Some(bauble) = worn
            .iter()
            .find(|b| matches!(&***b, "alice_dolls:ultramarine_orb_elixir" | "minecraft:totem_of_undying"))
            .cloned()
        else {
            return doll_dies(host, id);
        };
        let health = match &*bauble {
            "alice_dolls:ultramarine_orb_elixir" => levelled_health_of(host, id),
            // Vanilla's totem leaves one health and regeneration; a doll, with no effects to take, gets a third.
            "minecraft:totem_of_undying" => levelled_health_of(host, id) / 3.0,
            _ => return doll_dies(host, id),
        };
        let Some(dimension) = host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned()) else {
            return doll_dies(host, id);
        };
        if !set_health(host, &dimension, id, health) {
            return doll_dies(host, id);
        }
        // The one used is taken out of its grid.
        let holder = Holder::Entity(id);
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        if let Some(slot) = data.baubles.iter_mut().find(|s| s.as_ref().is_some_and(|s| s.item == bauble.as_ref())) {
            *slot = None;
        }
        goals::set_baubles(id, worn_names(&data));
        let _ = DOLL.set(host, holder, data);
        if let Some(at) = host.entity(id).and_then(|e| e.position(host)) {
            doll_sound(host, id, "minecraft:item.totem.use", at, 1.0, 1.0);
        }
        let data = DOLL.get(host, Holder::Entity(id)).unwrap_or_default();
        say(host, id, &data, 1, "That was close!");
        Flow::Cancel
    }

    /// An effect landing on a player: one a doll gives them stacks with it (`stacking`).
    fn mob_effect_applicable(&self, host: &mut dyn ServerHost, event: &mut mod_api::MobEffectApplicableEvent) -> Option<mod_api::EffectApplicable> {
        stacking::landing(host, event.entity, event.effect);
        None
    }

    /// A Netherite Horai with a player: a level of Fortune on whatever they mine.
    fn enchanted_block_loot(&self, level: &dyn mod_api::LevelHost, event: &mut mod_api::EnchantedBlockLootEvent<'_>) {
        let _ = level;
        if event.enchantment.to_string() == "minecraft:fortune"
            && let Some(miner) = event.entity
            && let Some(player) = PLAYER_IDS.lock().ok().and_then(|ids| ids.get(&miner.id()).copied())
            && worn::with(player, goals::NETHERITE_HORAI)
        {
            event.level += 1;
        }
    }

    /// Draws the doll's own model.
    fn render_living_pre(&self, host: &dyn ClientHost, event: &mut RenderLivingPreEvent<'_>) -> Flow {
        if event.entity.kind != KIND {
            return Flow::Continue;
        }
        if mission_shown(event.entity.id) {
            return Flow::Cancel;
        }
        // Seen from her own eyes: only her arms are drawn, in the hand's place.
        if remote::first_person_doll() == Some(event.entity.id) || possess::hidden_on_client(event.entity.id) {
            return Flow::Cancel;
        }
        // A doll on the head isn't drawn from the eyes it sits over: it would fill the view.
        if riding_shown(event.entity.id)
            && let Some(camera) = host.camera()
            && let Some(at) = host.entity(event.entity.id).and_then(|e| e.position(host))
        {
            let d2: f64 = (0..3).map(|i| (camera.position[i] - at[i]).powi(2)).sum();
            if d2 < RIDE_HIDE_RANGE * RIDE_HIDE_RANGE {
                return Flow::Cancel;
            }
        }
        let back = looks_shown(event.entity.id).map_or(0, |l| l.0);
        let name = event.entity.custom_name.map(|n| form_back(n, back).unwrap_or(n));
        let Some(doll) = name.and_then(doll_named) else {
            if name.is_some_and(|n| n.contains("Doll")) && first_time(&RENDER_SEEN, event.entity.id) {
                debug(host, &format!("render {}: named {name:?}, which is no doll name", event.entity.id));
            }
            return Flow::Continue;
        };
        if tend::shown(event.entity.id) && tend::draw(event.entity, event.draw) {
            draw_favour_meter(host, event);
            return Flow::Cancel;
        }
        // Without its texture a doll would be invisible: then the game draws its body.
        let drawn = match doll.look {
            model::Look::Base => model::draw_doll(host, event.entity, event.draw, doll.sprite, doll.held),
            model::Look::Boxes(m) => model::draw_model(host, event.entity, event.draw, doll.sprite, doll.held, m),
        };
        if first_time(&RENDER_SEEN, event.entity.id) {
            debug(host, &format!("render {} {:?}: drawn={drawn}", event.entity.id, doll.name));
            if !drawn {
                // Which sprites the atlas has: a quad with no area draws nothing to see.
                let flat = [[0.0f32; 3]; 4];
                for sprite in [
                    doll.sprite,
                    "alice_dolls:entity/shanghai",
                    "alice_dolls:item/shanghai_doll",
                    "lunatic:entity/character/alice_margatroid",
                    "block/stone",
                ] {
                    let found = event.draw.quad(sprite, flat, [0.0; 4], 0xFF_FF_FF);
                    debug(host, &format!("  atlas has {sprite}: {found}"));
                }
            }
        }
        if drawn {
            // Cancelling skips the name tag too, so the love meter is drawn here.
            draw_favour_meter(host, event);
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }
}

/// How far off a doll's love meter shows without looking at it, in blocks.
const METER_RANGE: f64 = 6.0;
/// The gap between the top of a doll's model and the bottom of the letters, in blocks, and how big a
/// pixel of them is.
const METER_GAP: f32 = 0.1;
const METER_SCALE: f32 = 0.025;
/// How tall the letters are, in their own pixels.
const METER_TEXT: f32 = 9.0;

/// How high above its feet the top of a doll's letters is: they stand on top of its model's head, hat
/// and all, whatever its hitbox.
fn meter_height(doll: &Doll) -> f32 {
    model::measure(&doll.look).head + METER_GAP + METER_TEXT * METER_SCALE
}

/// The love meter a doll's name tag showed, drawn as vanilla draws a name tag: over its head,
/// facing the camera, when it is looked at or near.
fn draw_favour_meter(host: &dyn ClientHost, event: &mut RenderLivingPreEvent<'_>) {
    let id = event.entity.id;
    let Some((level, into, need, health, max)) = favour_shown(id) else { return };
    let Some(doll) = doll_of(host, id) else { return };
    let Some(camera) = host.camera() else { return };
    let looked_at = matches!(host.crosshair_target(), Some(mod_api::CrosshairTarget::Entity { entity, .. }) if entity.id() == id);
    let near = host.entity(id).and_then(|e| e.position(host)).is_some_and(|at| {
        let d2: f64 = (0..3).map(|i| (camera.position[i] - at[i]).powi(2)).sum();
        d2 < METER_RANGE * METER_RANGE
    });
    if !looked_at && !near {
        return;
    }
    let text = Text::literal(favour_tag(&titled(doll.name, &name_shown(id)), level, into, need) + &health_tag(health, max));
    let draw = &mut *event.draw;
    draw.push();
    draw.translate([0.0, meter_height(doll), 0.0]);
    // The pose is turned with the body; turn the letters back to face the camera.
    draw.rotate_about([0.0, 1.0, 0.0], event.entity.body_yaw - camera.yaw - 180.0, [0.0; 3]);
    draw.rotate_about([1.0, 0.0, 0.0], -camera.pitch, [0.0; 3]);
    draw.scale([METER_SCALE, -METER_SCALE, METER_SCALE]);
    let width = draw.text_width(&text).unwrap_or(0.0);
    let _ = draw.text(&text, [-width / 2.0, 0.0], 0xFF_FF_FF, false, Some(0));
    draw.pop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placed_doll_is_not_put_back_in_creative() {
        CREATIVE_PLACED.lock().unwrap().insert(77, ("alice_dolls:doll".into(), std::time::Instant::now()));
        assert!(refuses_creative_slot(77, 36, "alice_dolls:doll", 1));
        assert!(refuses_creative_slot(77, 45, "alice_dolls:doll", 1));
        assert!(!refuses_creative_slot(77, 20, "alice_dolls:doll", 1));
        assert!(!refuses_creative_slot(77, 36, "minecraft:dirt", 1));
        assert!(!refuses_creative_slot(78, 36, "alice_dolls:doll", 1));
        assert!(!refuses_creative_slot(77, 36, "minecraft:air", 0));
    }

    #[test]
    fn the_name_stands_on_top_of_each_dolls_model() {
        for doll in DOLLS.iter() {
            let bottom = meter_height(doll) - METER_TEXT * METER_SCALE;
            let head = model::measure(&doll.look).head;
            assert!((bottom - head - METER_GAP).abs() < 1e-5, "{}", doll.name);
            println!("{} {head}", doll.name);
            assert!(if is_goliath(doll.name) { head > 2.5 } else { (0.8..2.2).contains(&head) }, "{} {head}", doll.name);
        }
    }

    #[test]
    fn a_mount_is_anothers_only_while_another_player_rides_it() {
        let broom = 4_000_000_001;
        assert!(!goals::ridden_by_other(broom, 1));
        goals::set_rider(broom, Some(2));
        assert!(goals::ridden_by_other(broom, 1));
        assert!(!goals::ridden_by_other(broom, 2));
        goals::set_rider(broom, None);
        assert!(!goals::ridden_by_other(broom, 1));
        // A struck one throws its rider once.
        goals::strike_mount(broom);
        assert!(goals::take_struck(broom) && !goals::take_struck(broom));
    }

    #[test]
    fn structure_addon_rock_is_voided_like_stone() {
        for rock in ["structure_addon:marble", "structure_addon:marble_cobble", "structure_addon:chalk", "structure_addon:gneiss_cobble"] {
            assert!(goals::voided(rock), "{rock}");
        }
        assert!(goals::voided("minecraft:stone"));
        // Its bricks are made, not dug, and what isn't rock is kept.
        assert!(!goals::voided("structure_addon:marble_bricks"));
        assert!(!goals::voided("structure_addon:lignite"));
        assert!(!goals::voided("minecraft:diamond_ore"));
    }

    #[test]
    fn patchoulis_orb_hurts_no_doll() {
        let (mine, theirs, mob) = (900_301, 900_302, 900_399);
        goals::set_state(mine, goals::PATROL, true, 1);
        goals::set_state(theirs, goals::PATROL, true, 2);
        assert_eq!(goals::orb_damage(mine, 40.0), 0.0);
        assert_eq!(goals::orb_damage(theirs, 40.0), 0.0);
        assert_eq!(goals::orb_damage(mob, 40.0), 40.0);
    }

    #[test]
    fn a_doll_is_one_doll_by_its_own_id() {
        let owner = 0x00a1_1ce0_0000_0000_0000_0000_0000_0043_u128;
        let shanghai = doll_named(goals::SHANGHAI).unwrap();
        let data = DollData { owner, ..DollData::default() };
        let (one, two) = (new_tag(), new_tag());
        assert!(one != two && one != 0 && two != 0);
        // One Shanghai loaded four times, its UUID no help, and a second Shanghai.
        for id in [900_201, 900_202, 900_203, 900_204, 900_210] {
            remember(id, shanghai, &data);
        }
        for id in [900_201, 900_202, 900_203] {
            TAGS.lock().unwrap().insert(id, one);
        }
        assert_eq!(claim_tag(900_210, two), Vec::<u32>::new());
        let mut gone = claim_tag(900_204, one);
        gone.sort_unstable();
        assert_eq!(gone, vec![900_201, 900_202, 900_203]);
        assert_eq!(owned_dolls(owner), vec![900_204, 900_210]);
        assert_eq!(claim_tag(900_204, one), Vec::<u32>::new());
        forget(900_204);
        forget(900_210);
        assert!(owned_dolls(owner).is_empty());
    }

    #[test]
    fn a_dolls_own_id_is_saved_with_it() {
        let data = DollData { owner: 5, tag: 0x1234_5678_9abc_def0, ..DollData::default() };
        assert_eq!(decode(&encode(&data).unwrap()).unwrap().tag, data.tag);
        // One saved before it had one gets one in its next tick.
        let old = DollData { owner: 5, ..DollData::default() };
        assert_eq!(decode(&encode(&old).unwrap()).unwrap().tag, 0);
    }

    #[test]
    fn a_doll_loaded_again_is_one_doll() {
        let owner = 0x00a1_1ce0_0000_0000_0000_0000_0000_0042_u128;
        let (one, two) = (0x7777_u128 << 64 | 1, 0x7777_u128 << 64 | 2);
        let patchouli = doll_named(goals::PATCHOULI).unwrap();
        let data = DollData { owner, ..DollData::default() };
        // One Patchouli, loaded three times (ids 900_101, 900_105, 900_109), and a second one.
        remember(900_101, patchouli, &data);
        remember(900_120, patchouli, &data);
        assert_eq!(claim(900_101, one), None);
        assert_eq!(claim(900_120, two), None);
        for (id, was) in [(900_105, 900_101), (900_109, 900_105)] {
            remember(id, patchouli, &data);
            assert_eq!(claim(id, one), Some(was));
            assert!(known(was).is_none());
            assert_eq!(active_like(owner, goals::PATCHOULI), 2);
            assert_eq!(owned_dolls(owner), vec![id, 900_120]);
        }
        // Its own tick again changes nothing.
        assert_eq!(claim(900_109, one), None);
        assert_eq!(owned_dolls(owner), vec![900_109, 900_120]);
        forget(900_109);
        forget(900_120);
        assert_eq!(active_like(owner, goals::PATCHOULI), 0);
    }

    #[test]
    fn a_dead_doll_is_not_known_again_by_its_last_ticks() {
        assert!(stands(Some(Some(0.5))) && stands(Some(None)));
        assert!(!stands(Some(Some(0.0))) && !stands(None));
    }

    #[test]
    fn a_forgotten_doll_leaves_no_waiting_work() {
        let id = 900_077;
        SEEN.lock().unwrap().insert(id, Seen { dimension: "minecraft:overworld".into(), at: [0.0; 3], mode: 0, enabled: true, hostile: false, when: Instant::now() });
        LATER.lock().unwrap().entry(id).or_default().push((Instant::now() + ORDER_WAIT, Box::new(|_: &Mod, _: &mut dyn ServerHost| {})));
        forget(id);
        assert!(seen(id).is_none());
        assert!(!LATER.lock().unwrap().contains_key(&id));
    }

    #[test]
    fn big_stacks_saved_before_the_counts_still_read() {
        let mut old: Vec<Option<ItemStack>> = vec![None; 54];
        old[0] = Some(ItemStack::new("minecraft:dirt", 99));
        old.resize(EXTRA_SLOT, None);
        old.push(Some(ItemStack::new("minecraft:dirt", 29)));
        let read = merge_big(old);
        assert_eq!(read[0].as_ref().map(|s| s.count), Some(128));
        // Two big stacks of one item each keep their own count now.
        let mut two: Vec<Option<ItemStack>> = vec![None; 54];
        two[3] = Some(ItemStack::new("minecraft:dirt", 128));
        two[7] = Some(ItemStack::new("minecraft:dirt", 200));
        two[8] = Some(ItemStack::new("minecraft:dirt", 99));
        let mut back = merge_big(split_big(&two));
        back.resize(two.len(), None);
        assert_eq!(back, two);
    }

    #[test]
    fn moscow_grows_a_slot_and_two_to_a_stack_a_level() {
        let moscow = DOLLS.iter().find(|d| d.name == goals::MOSCOW).unwrap();
        let russia = DOLLS.iter().find(|d| d.name == goals::RUSSIA).unwrap();
        // The least favour for a level, from the curve itself.
        let at = |level: u32| {
            let (mut lo, mut hi) = (0u32, u32::MAX);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if favour_level(mid).0 >= level { hi = mid } else { lo = mid + 1 }
            }
            lo
        };
        let (l3, l5) = (at(3), at(5));
        assert_eq!(slots_at(moscow, l3, 3), 54);
        assert_eq!(slots_at(moscow, l5, 3), 56);
        assert_eq!(slots_at(russia, l5, 0), 36);
        let data = DollData { favour: l5, form_level: 3, ..DollData::default() };
        assert_eq!(moscow_stack(&data), 132);
        assert_eq!(stack_limit(goals::MOSCOW, &data), Some(132));
        assert_eq!(stack_limit(goals::RUSSIA, &data), None);
        // Never past what a doll item can carry.
        let far = DollData { favour: u32::MAX, form_level: 0, ..DollData::default() };
        assert!(slots_for(moscow, &far) <= EXTRA_SLOT);
        assert!(moscow_stack(&far) <= MOSCOW_MAX_STACK);
    }

    #[test]
    fn growing_keeps_what_she_wears_last() {
        let mut items: Vec<Option<ItemStack>> = vec![None; 54];
        items[0] = Some(ItemStack::new("minecraft:dirt", 200));
        items[53] = Some(ItemStack::new("minecraft:iron_helmet", 1));
        items[49] = Some(ItemStack::new("minecraft:shield", 1));
        assert!(grow_items(&mut items, 56));
        assert_eq!(items.len(), 56);
        assert_eq!(items[55].as_ref().map(|s| &*s.item), Some("minecraft:iron_helmet"));
        assert_eq!(items[51].as_ref().map(|s| &*s.item), Some("minecraft:shield"));
        assert!(items[53].is_none() && items[49].is_none());
        assert!(!grow_items(&mut items, 56));
        // 64 slots of the biggest stacks come back out of her item as they went in.
        let moscow = DOLLS.iter().find(|d| d.name == goals::MOSCOW).unwrap();
        let mut full: Vec<Option<ItemStack>> = (0..64)
            .map(|i| Some(ItemStack::new(if i % 2 == 0 { "minecraft:dirt" } else { "minecraft:stone" }, MOSCOW_MAX_STACK)))
            .collect();
        full[63] = None;
        assert_eq!(items_in(&doll_item(moscow, &full), 64), full);
    }

    #[test]
    fn dolls_go_for_the_nearest_orb() {
        let at = [0.0, 64.0, 0.0];
        assert_eq!(nearest_point(at, []), None);
        assert_eq!(nearest_point(at, [[10.0, 64.0, 0.0], [-3.0, 65.0, 2.0], [0.0, 70.0, 9.0]]), Some([-3.0, 65.0, 2.0]));
    }

    #[test]
    fn special_modes_go_round_to_standby() {
        let round = |name, mut mode| {
            let mut seen = Vec::new();
            while let Some(next) = next_secret(name, mode) {
                seen.push(next);
                if next == goals::STANDBY {
                    break;
                }
                mode = next;
            }
            seen
        };
        assert_eq!(round(goals::NETHERITE_HORAI, goals::FOLLOW), [goals::SECRET, goals::SECRET_ALL, goals::GIGA, goals::STANDBY]);
        assert_eq!(round(goals::HORAI, goals::STANDBY), [goals::GIGA, goals::STANDBY]);
        assert_eq!(round(goals::REIMU, goals::PATROL), [goals::STRONG_PATROL, goals::STANDBY]);
        assert!(next_secret(goals::MOSCOW, goals::PATROL).is_none());
    }

    #[test]
    fn a_phantom_clone_remembers_its_original() {
        let data = DollData { phantom: true, copy_of: 0xF000_0000_0000_0007, ..DollData::default() };
        assert_eq!(decode(&encode(&data).unwrap()).unwrap().copy_of, data.copy_of);
    }

    #[test]
    fn doll_limits() {
        assert_eq!(doll_limit(goals::DIAMOND_HORAI), Some(("Horai Doll", 1)));
        assert_eq!(doll_limit(goals::MARISA).map(|l| l.1), Some(2));
        assert_eq!(doll_limit(goals::WAKASAGI).map(|l| l.1), Some(2));
        assert_eq!(doll_limit(goals::SHANGHAI), None);
        assert!(same_limited(goals::HORAI, goals::NETHERITE_HORAI));
        assert!(!same_limited(goals::REIMU, goals::MARISA));
        let owner = 0x5eed_u128;
        let horai = DOLLS.iter().find(|d| d.name == goals::NETHERITE_HORAI).unwrap();
        let data = DollData { owner, ..DollData::default() };
        remember(900_001, horai, &data);
        assert_eq!(active_like(owner, goals::HORAI), 1);
        assert_eq!(active_like(owner + 1, goals::HORAI), 0);
        forget(900_001);
        assert_eq!(active_like(owner, goals::HORAI), 0);
    }

    #[test]
    fn small_dolls_and_goliaths_take_a_name_after_their_title() {
        let shanghai = DOLLS.iter().find(|d| d.name == goals::SHANGHAI).unwrap();
        let goliath = DOLLS.iter().find(|d| d.name == goals::GOLIATH).unwrap();
        let alice = DOLLS.iter().find(|d| d.name == goals::ALICE).unwrap();
        assert!(nameable(shanghai) && nameable(goliath) && !nameable(alice));
        assert_eq!(titled("Shanghai Doll", ""), "Shanghai Doll");
        assert_eq!(titled("Shanghai Doll", "Bob"), "Shanghai Doll \"Bob\"");
        assert_eq!(favour_tag(&titled("Goliath Doll", "Big Bob"), 2, 125, 306), "Goliath Doll \"Big Bob\"  Lv 2 ■■■■□□□□□□ 40%");
        assert_eq!(clean_nickname("  \"Bob\"  "), "Bob");
        assert_eq!(clean_nickname(&"a".repeat(80)).len(), NICKNAME_MAX);

        let mut tag = ItemStack::new("minecraft:name_tag", 1);
        assert_eq!(tag_text(&tag), None);
        tag.extra = Some(Box::new(StackData { custom_name: Some(Tag::String("Bob".into())), ..StackData::default() }));
        assert_eq!(tag_text(&tag).as_deref(), Some("Bob"));

        // The name goes with the doll into its item, and comes back out when it is placed.
        let k = |doll: &'static Doll| Known {
            doll,
            owner: 1,
            items: vec![None; INVENTORY],
            baubles: vec![None; goals::BAUBLE_SLOTS],
            extensions: vec![None; remote::SLOTS],
            favour: 0,
            form_level: 0,
            trades: Vec::new(),
            filter: vec![None; filter::CELLS],
            whitelist: false,
            nickname: "Bob".to_owned(),
            tag: 0,
        };
        let item = &belongings(&k(shanghai))[0];
        assert_eq!(name_in(shanghai, item), "Bob");
        assert_eq!(item.extra.as_ref().unwrap().custom_name, Some(Tag::String("Shanghai Doll \"Bob\"".into())));
        // A character doll keeps no name.
        assert_eq!(name_in(alice, &belongings(&k(alice))[0]), "");
        // A doll item renamed in an anvil names the doll placed from it.
        let mut renamed = ItemStack::new(shanghai.item, 1);
        renamed.extra = Some(Box::new(StackData { custom_name: Some(Tag::String("Shanghai Doll Ann".into())), ..StackData::default() }));
        assert_eq!(name_in(shanghai, &renamed), "Ann");
    }

    #[test]
    fn guignol_smelts_from_one_row_to_the_other() {
        let g = goals::GRAND_GUIGNOL;
        assert!(output_slot(g, 27, 9) && output_slot(g, 27, 17));
        assert!(!output_slot(g, 27, 8) && !output_slot(g, 27, 18) && !output_slot(goals::RUSSIA, 36, 9));
        let mut items = vec![None; 27];
        let ore = |n| ItemStack::new("minecraft:raw_iron", n);
        // Thirteen slots to put things in, nine over and four under the output row.
        assert_eq!(picked_room(g, &items, &ore(1), 64), 13 * 64);
        assert_eq!(store_picked(g, &mut items, &ore(1000), 64), 1000 - 13 * 64);
        assert!(items[GUIGNOL_OUT].iter().all(Option::is_none) && items[22..].iter().all(Option::is_none));
    }

    #[test]
    fn chips_deepen_stacks_and_burn() {
        let chips = |n: usize| {
            let mut e = vec![None; remote::SLOTS];
            e[..n].fill(Some(ItemStack::new(STACK_CHIP, 1)));
            DollData { extensions: e, ..DollData::default() }
        };
        assert_eq!([0, 1, 2].map(|n| stack_limit(goals::RUSSIA, &chips(n))), [None, Some(96), Some(128)]);
        assert_eq!(stack_limit(goals::MOSCOW, &chips(2)), Some(stack_limit(goals::MOSCOW, &chips(0)).unwrap() + 64));
        assert!(bauble_guards(FIRE_CHIP, "minecraft:lava") && !bauble_guards(FIRE_CHIP, "minecraft:fall"));
        let mut n = 0;
        assert_eq!([(); 6].map(|_| third_blow(&mut n)), [false, false, true, false, false, true]);
        assert!(remote::fits(goals::JOON, STACK_CHIP) && !remote::fits(goals::JOON, FIRE_CHIP));
        assert!(remote::fits(goals::SHANGHAI, FIRE_CHIP) && !remote::fits(goals::SHANGHAI, STACK_CHIP));
    }

    #[test]
    fn germany_keeps_what_she_plants() {
        assert!(["minecraft:oak_sapling", "minecraft:mangrove_propagule", "minecraft:warped_fungus"].iter().all(|i| is_sapling(i)));
        assert!(!is_sapling("minecraft:oak_log") && !is_sapling("minecraft:red_mushroom"));
    }

    #[test]
    fn a_dolls_data_survives_saving() {
        let mut items = vec![None; INVENTORY];
        items[3] = Some(ItemStack::new("minecraft:torch", 12));
        let data = DollData {
            owner: u128::MAX - 41,
            mode: goals::RIDE,
            enabled: false,
            chat_level: 3,
            items,
            bound: 99 << 70 | 5,
            keep_rock: true,
            no_deposit: true,
            no_collect: false,
            filter: { let mut f = vec![None; filter::CELLS]; f[2] = Some(ItemStack::new("minecraft:dirt", 5)); f },
            whitelist: true,
            baubles: { let mut b = vec![None; goals::BAUBLE_SLOTS]; b[0] = Some(ItemStack::new("alice_dolls:item_magnet_bauble", 1)); b },
            extensions: { let mut e = vec![None; remote::SLOTS]; e[8] = Some(ItemStack::new(remote::RECEIVER, 1)); e },
            anchor: Some([10, -40, 7]),
            xp: 1234,
            favour: 4321,
            form_level: 3,
            form: goals::SHANGHAI.into(),
            giga: Some([-10, 63, 200]),
            tag: 77,
            copy_of: 78,
            summoned: true,
            standby_at: Some([4, 70, -9]),
            standby_in: Some("minecraft:the_nether".to_owned()),
            chip_at: Some(([4, 71, -9], "minecraft:the_nether".to_owned())),
            patrol_from: Some(([5, 72, -8], "minecraft:overworld".to_owned())),
            energy: 31_500,
            nickname: "Little Bob".to_owned(),
            phantom: true,
            hostile: true,
            guignol: false,
            trades: vec![joon::Trade::from_parts(vec![
                Some(ItemStack::new("minecraft:emerald", 3)),
                None,
                None,
                Some(ItemStack::new("minecraft:gold_ingot", 1)),
                Some(ItemStack::new("minecraft:bread", 2)),
                None,
                Some(ItemStack::new("minecraft:apple", 4)),
            ])],
        };
        assert_eq!(decode(&encode(&data).unwrap()).unwrap(), data);
        let data = DollData { owner: 7 << 64, ..DollData::default() };
        assert_eq!(decode(&encode(&data).unwrap()).unwrap(), data);
    }

    #[test]
    fn extension_parts_ride_in_the_dolls_item() {
        let nitori = DOLLS.iter().find(|d| d.name == goals::NITORI).unwrap();
        let mut extensions = vec![None; remote::SLOTS];
        extensions[0] = Some(ItemStack::new(remote::RECEIVER, 1));
        extensions[8] = Some(ItemStack::new(remote::CAMERA, 1));
        let k = Known {
            doll: nitori,
            owner: 1,
            items: vec![None; nitori.slots],
            baubles: vec![None; goals::BAUBLE_SLOTS],
            extensions: extensions.clone(),
            favour: 5,
            form_level: 0,
            trades: Vec::new(),
            filter: Vec::new(),
            whitelist: false,
            nickname: String::new(),
            tag: 0,
        };
        let item = &belongings(&k)[0];
        assert_eq!(extensions_in(item), extensions);
        assert_eq!(items_in(item, nitori.slots), vec![None; nitori.slots]);
        assert_eq!(baubles_in(item), vec![None; goals::BAUBLE_SLOTS]);
        assert_eq!(favour_in(item).0, 5);
        // Clear of Joon's trades.
        assert!(EXTENSIONS_IN_ITEM > joon::MORE_TRADES_IN_ITEM && EXTENSIONS_IN_ITEM < FAVOUR_IN_ITEM);
    }

    #[test]
    fn a_doll_gone_from_the_head_stops_guarding() {
        assert!(rider_fresh(100, 100));
        assert!(rider_fresh(110, 100));
        assert!(!rider_fresh(111, 100), "taken onto the back: no longer seen on the head");
        assert!(rider_fresh(2, u32::MAX - 1), "across the counter's wrap");
    }

    #[test]
    fn baubles_guard_their_harm() {
        assert!(bauble_guards("alice_dolls:fire_protect_bauble", "minecraft:lava"));
        assert!(bauble_guards("alice_dolls:fire_protect_bauble", "minecraft:on_fire"));
        assert!(!bauble_guards("alice_dolls:fire_protect_bauble", "minecraft:fall"));
        assert!(bauble_guards("alice_dolls:fall_protect_bauble", "minecraft:fall"));
        assert!(bauble_guards("alice_dolls:projectile_protect_bauble", "minecraft:arrow"));
    }

    #[test]
    fn grand_guignol_cooks_as_a_furnace_would() {
        assert_eq!(cooked("minecraft:beef"), Some("minecraft:cooked_beef"));
        assert_eq!(cooked("minecraft:raw_iron"), Some("minecraft:iron_ingot"));
        assert_eq!(cooked("minecraft:oak_log"), Some("minecraft:charcoal"));
        assert_eq!(cooked("minecraft:blue_terracotta"), Some("minecraft:blue_glazed_terracotta"));
        assert_eq!(cooked("minecraft:blue_glazed_terracotta"), None);
        assert_eq!(cooked("minecraft:cooked_beef"), None);
        assert_eq!(cooked("thkaguyamod:point_item"), None);
    }

    #[test]
    fn only_mobs_with_heads_leave_them() {
        assert_eq!(mob_head("minecraft:wither_skeleton"), Some("minecraft:wither_skeleton_skull"));
        assert_eq!(mob_head("minecraft:piglin"), Some("minecraft:piglin_head"));
        assert_eq!(mob_head("minecraft:spider"), None);
        assert_eq!(mob_head("minecraft:husk"), None);
    }

    #[test]
    fn an_anchor_chip_keeps_nitori_where_she_went_on_patrol() {
        assert!(DOLLS.iter().all(|d| remote::fits(d.name, ANCHOR_CHIP) == (d.name == goals::NITORI)));
        let home = "minecraft:overworld";
        let mut data = DollData { mode: goals::PATROL, ..DollData::default() };
        assert_eq!(chip_spot(&data, home, [0.5, 64.0, 0.5]), None);
        data.extensions[0] = Some(ItemStack::new(ANCHOR_CHIP, 1));
        // With no chip and no anchor she is lost a hundred blocks from where she began.
        let mut plain = DollData { mode: goals::PATROL, ..DollData::default() };
        plain.patrol_from = patrol_spot(&plain, home, [0.5, 64.0, 0.5]);
        assert_eq!(patrol_spot(&plain, home, [70.0, 64.0, 0.0]), plain.patrol_from, "it stays where she began");
        let from = plain.patrol_from.clone().unwrap();
        assert!(!strayed(&from, home, [99.0, 64.0, 0.0]));
        assert!(strayed(&from, home, [101.0, 64.0, 0.0]) && strayed(&from, "minecraft:the_nether", [0.0, 64.0, 0.0]));
        plain.mode = goals::FOLLOW;
        assert_eq!(patrol_spot(&plain, home, [70.0, 64.0, 0.0]), None);
        data.chip_at = chip_spot(&data, home, [0.5, 64.0, -0.5]);
        assert_eq!(data.chip_at, Some(([0, 64, -1], home.to_owned())));
        // She flies off to build, and it stays.
        assert_eq!(chip_spot(&data, home, [40.0, 90.0, 3.0]), data.chip_at);
        assert_eq!(chip_spot(&data, "minecraft:the_nether", [9.0, 70.0, 9.0]), Some(([9, 70, 9], "minecraft:the_nether".to_owned())));
        data.mode = goals::FOLLOW;
        assert_eq!(chip_spot(&data, home, [40.0, 90.0, 3.0]), None);
    }

    #[test]
    fn a_shulk_chip_fits_every_doll() {
        assert!(DOLLS.iter().all(|d| remote::fits(d.name, SHULK_CHIP)));
        let mut item = ItemStack::new("alice_dolls:yukari_doll", 1);
        assert!(!worn::has_shulk_chip(&item));
        let mut holder = ItemStack::new("minecraft:paper", 1);
        holder.extra = Some(Box::new(StackData { container: vec![(0, ItemStack::new(SHULK_CHIP, 1))], ..StackData::default() }));
        item.extra = Some(Box::new(StackData { container: vec![(EXTENSIONS_IN_ITEM, holder)], ..StackData::default() }));
        assert!(worn::has_shulk_chip(&item));
    }

    #[test]
    fn a_doll_is_put_down_in_front() {
        let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-6);
        assert!(near(ahead([0.0, 64.0, 0.0], 0.0), [0.0, 64.0, 1.5]));
        assert!(near(ahead([0.0, 64.0, 0.0], 90.0), [-1.5, 64.0, 0.0]));
    }

    #[test]
    fn a_max_doll_point_is_worth_four_doll_points() {
        assert_eq!(POINT_FAVOUR, 15);
        assert_eq!(point_favour("thkaguyamod:max_doll_point"), Some(4 * POINT_FAVOUR));
    }

    #[test]
    fn a_goliath_below_half_health_hits_twice_as_hard() {
        assert_eq!(goals::goliath_fury(66.0, 66.0), 1.0);
        assert_eq!(goals::goliath_fury(33.0, 66.0), 1.0);
        assert_eq!(goals::goliath_fury(32.9, 66.0), 2.0);
    }

    #[test]
    fn a_goliaths_foe_is_remembered_for_half_a_minute() {
        goals::goliath_struck_rolled(91_001, 91_002, true);
        assert_eq!(goals::goliath_foe(91_001), Some(91_002));
        assert_eq!(goals::goliath_foe(91_003), None);
        goals::goliath_struck_rolled(91_004, 91_002, false);
        goals::goliath_struck_rolled(91_004, 91_002, true);
        assert_eq!(goals::goliath_foe(91_004), None);
    }

    #[test]
    fn the_new_dolls_are_dolls() {
        for (name, item) in [
            (goals::YUKARI, "alice_dolls:yukari_doll"),
            (goals::PATCHOULI, "alice_dolls:patchouli_doll"),
            (goals::ALICE, "alice_dolls:alice_doll"),
            (goals::JOON, "alice_dolls:joon_doll"),
        ] {
            assert_eq!(doll_named(name).map(|d| d.item), Some(item));
            assert!(goals::is_doll_item(item));
        }
    }

    #[test]
    fn point_and_power_items_are_worth_favour() {
        assert_eq!(point_favour("thkaguyamod:point_item"), Some(POINT_FAVOUR));
        assert_eq!(point_favour("thkaguyamod:full_power_item"), Some(40));
        assert_eq!(point_favour("thkaguyamod:laevateinn"), None);
        assert_eq!(point_favour("minecraft:paper"), None);
    }

    #[test]
    fn the_favour_tag_shows_level_and_progress() {
        assert_eq!(favour_tag("Shanghai Doll", 2, 125, 306), "Shanghai Doll  Lv 2 ■■■■□□□□□□ 40%");
        assert_eq!(favour_tag("Horai Doll", 0, 0, 100), "Horai Doll  Lv 0 □□□□□□□□□□ 0%");
        assert_eq!(health_tag(41, 72), "  HP 41/72");
        assert_eq!(health_tag(80, 72), "  HP 72/72");
        assert_eq!(health_tag(5, 0), "");
    }

    #[test]
    fn a_doll_on_standby_keeps_to_its_block() {
        // Put on standby: the block it stands on.
        assert_eq!(standby_block(goals::STANDBY, None, [10.7, 64.0, -3.2]), Some([10, 64, -4]));
        // Knocked a few blocks off: still its block.
        assert_eq!(standby_block(goals::STANDBY, Some([10, 64, -4]), [13.0, 64.0, -4.0]), Some([10, 64, -4]));
        // Taken far off: still its block, and it goes back to it.
        assert_eq!(standby_block(goals::STANDBY, Some([10, 64, -4]), [40.5, 70.0, 0.5]), Some([10, 64, -4]));
        assert!(goals::far_off_standby([10, 64, -4], [40.5, 70.0, 0.5]));
        assert!(goals::far_off_standby([10, 64, -4], [10.5, 90.0, -3.5]));
        assert!(!goals::far_off_standby([10, 64, -4], [13.0, 64.0, -4.0]));
        // Fallen straight down: it stays where it landed.
        assert!(!goals::far_off_standby([10, 64, -4], [10.5, 30.0, -3.5]));
        // Patchouli's other mode keeps to its block too.
        assert_eq!(standby_block(goals::SNIPE, Some([10, 64, -4]), [40.5, 70.0, 0.5]), Some([10, 64, -4]));
        // Any other mode lets it go.
        assert_eq!(standby_block(goals::FOLLOW, Some([10, 64, -4]), [10.5, 64.0, -3.5]), None);
        assert!(!goals::off_standby_block([10, 64, -4], [10.6, 64.0, -3.4]));
        assert!(goals::off_standby_block([10, 64, -4], [11.2, 64.0, -3.5]));
        assert!(goals::off_standby_block([10, 64, -4], [10.5, 65.5, -3.5]));
        assert!(!goals::off_standby_block([10, 64, -4], [10.5, 61.0, -3.5]));
        // It is saved with the doll.
        let data = DollData { standby_at: Some([10, 64, -4]), standby_in: Some("minecraft:overworld".to_owned()), ..DollData::default() };
        assert_eq!(decode(&encode(&data).unwrap()).unwrap(), data);
    }

    #[test]
    fn worn_armour_turns_aside_blows_as_a_players_does() {
        let piece = |id: &str| Some(ItemStack::new(id, 1));
        let iron = [piece("minecraft:iron_helmet"), piece("minecraft:iron_chestplate"), piece("minecraft:iron_leggings"), piece("minecraft:iron_boots")];
        assert_eq!(armour_of(&iron), (15.0, 0.0));
        let netherite = [piece("minecraft:netherite_helmet"), None, None, piece("minecraft:netherite_boots")];
        assert_eq!(armour_of(&netherite), (6.0, 6.0));
        assert_eq!(armour_of(&[None, None, None, None]), (0.0, 0.0));
        // Full iron against a 10-point blow: 15 - 10/2 = 10 points, 40% off.
        assert!((damage_after_armour(10.0, 15.0, 0.0) - 6.0).abs() < 1e-4);
        // Full diamond against a 2-point blow: 20 - 2/4 = 19.5 points, 78% off.
        assert!((damage_after_armour(2.0, 20.0, 8.0) - 0.44).abs() < 1e-4);
        assert!(armour_bypassed("minecraft:fall") && !armour_bypassed("minecraft:mob_attack"));
    }

    #[test]
    fn aya_looks_where_the_camera_would() {
        let (yaw, pitch) = goals::yaw_pitch([0.0, 0.0, 0.0], [0.0, 0.0, 5.0]);
        assert!(yaw.abs() < 1e-4 && pitch.abs() < 1e-4);
        let (yaw, _) = goals::yaw_pitch([0.0, 0.0, 0.0], [-5.0, 0.0, 0.0]);
        assert!((yaw - 90.0).abs() < 1e-3);
        let (_, pitch) = goals::yaw_pitch([0.0, 0.0, 0.0], [0.0, -5.0, 5.0]);
        assert!((pitch - 45.0).abs() < 1e-3);
    }

    #[test]
    fn alices_panel_names_the_plain_modes() {
        assert_eq!(doing(goals::STANDBY), "Standby");
        assert_eq!(doing(goals::PATROL), "Patrol");
        assert_eq!(doing(goals::FOLLOW), "Follow");
        assert_eq!(doing(goals::RIDE), "Rideon");
        assert_eq!(doing(goals::GIGA), "Giga quarry");
        assert_eq!(doing(200), "Busy");
        // The two rows of buttons don't overlap.
        let buttons = [A_ALL, A_STANDBY, A_PATROL, A_FOLLOW, A_RIDE, A_AI_ON, A_AI_OFF, A_NONE, A_BELL, A_OPEN, A_SEND, A_REFRESH];
        let set: std::collections::HashSet<usize> = buttons.iter().copied().collect();
        assert_eq!(set.len(), buttons.len());
        assert!(buttons.iter().all(|&b| b < 18) && A_CANCEL < 18);
    }

    #[test]
    fn favour_levels_take_three_quarters_more_each_time() {
        assert_eq!(favour_step(0), 100);
        assert_eq!(favour_step(1), 175);
        assert_eq!(favour_step(2), 306);
        assert_eq!(favour_level(0), (0, 0, 100));
        assert_eq!(favour_level(99), (0, 99, 100));
        assert_eq!(favour_level(100), (1, 0, 175));
        assert_eq!(favour_level(100 + 175 + 306), (3, 0, 536));
    }

    #[test]
    fn each_level_adds_flat_then_a_tenth() {
        assert_eq!(goals::levelled_attack(5.0, 0), 5.0);
        assert!((goals::levelled_attack(5.0, 1) - 8.56).abs() < 1e-4);
        assert!((goals::levelled_attack(5.0, 2) - 12.3692).abs() < 1e-4);
        assert!((goals::levelled_health(30.0, 1) - 36.75).abs() < 1e-4);
        assert!((goals::level_boost(2) - 1.21).abs() < 1e-9);
    }

    #[test]
    fn a_doll_items_favour_survives_being_picked_up() {
        let horai = DOLLS.iter().find(|d| d.name == goals::HORAI).unwrap();
        let k = Known {
            doll: horai,
            owner: 1,
            items: vec![None; horai.slots],
            baubles: vec![None; goals::BAUBLE_SLOTS],
            extensions: vec![None; remote::SLOTS],
            favour: 777,
            form_level: 3,
            trades: Vec::new(),
            filter: Vec::new(),
            whitelist: false,
            nickname: String::new(),
            tag: 0,
        };
        let item = &belongings(&k)[0];
        assert_eq!(favour_in(item), (777, 3));
        // An empty blacklist, the default, adds nothing; a filter comes back cell by cell.
        assert!(!item.container().iter().any(|(i, _)| *i == FILTER_IN_ITEM));
        let mut filter = vec![None; filter::CELLS];
        filter[0] = Some(ItemStack::new("minecraft:dirt", 1));
        filter[filter::CELLS - 1] = Some(ItemStack::new("minecraft:cobblestone", 3));
        let k = Known { filter: filter.clone(), whitelist: true, ..k };
        let item = &belongings(&k)[0];
        assert_eq!(filter_in(item), (filter, true));
        assert_eq!(favour_in(item), (777, 3));
        assert_eq!(items_in(item, horai.slots), vec![None; horai.slots]);
        assert_eq!(baubles_in(item), vec![None; goals::BAUBLE_SLOTS]);
    }

    #[test]
    fn horai_and_goliath_grow_into_their_next_forms() {
        assert_eq!(next_form(goals::HORAI), Some(goals::DIAMOND_HORAI));
        assert_eq!(next_form(goals::DIAMOND_HORAI), Some(goals::NETHERITE_HORAI));
        assert_eq!(next_form(goals::NETHERITE_HORAI), None);
        assert_eq!(next_form(goals::GOLIATH), Some(goals::NETHERITE_GOLIATH));
        assert_eq!(next_form(goals::SHANGHAI), Some(goals::GOLIATH));
        assert_eq!(next_form(goals::RUSSIA), Some(goals::MOSCOW));
        assert_eq!(earlier_forms(goals::NETHERITE_HORAI), vec![goals::DIAMOND_HORAI, goals::HORAI]);
        assert_eq!(earlier_forms(goals::GOLIATH), vec![goals::SHANGHAI]);
        assert_eq!(earlier_forms(goals::MOSCOW), vec![goals::RUSSIA]);
        assert!(earlier_forms(goals::SHANGHAI).is_empty());
        assert!(!pacifier_drawn(goals::GOLIATH) && !pacifier_drawn(goals::EIRIN) && !pacifier_drawn(goals::YUKARI));
        assert!(pacifier_drawn(goals::SHANGHAI));
        assert_eq!(form_back(goals::NETHERITE_HORAI, 2), Some(goals::HORAI));
        assert_eq!(form_back(goals::GOLIATH, 0), None);
        assert!(doll_named(goals::NETHERITE_GOLIATH).is_some());
    }

    #[test]
    fn dolls_eat_real_food_and_leave_harmful_food_alone() {
        assert_eq!(goals::food_heal("minecraft:cooked_beef"), Some(8.0));
        assert_eq!(goals::food_heal("minecraft:bread"), Some(5.0));
        assert_eq!(goals::food_heal("minecraft:rotten_flesh"), Some(4.0));
        assert_eq!(goals::food_heal("minecraft:pufferfish"), None);
        assert_eq!(goals::food_heal("minecraft:torch"), None);
    }

    #[test]
    fn a_moscow_dolls_big_stacks_and_far_slots_survive_saving_and_her_item() {
        let mut items = vec![None; 54];
        items[0] = Some(ItemStack::new("minecraft:cobblestone", 128));
        items[40] = Some(ItemStack::new("minecraft:diamond_sword", 128));
        items[53] = Some(ItemStack::new("minecraft:dirt", 5));
        let data = DollData { items: items.clone(), ..DollData::default() };
        let back = decode(&encode(&data).unwrap()).unwrap();
        assert_eq!(back.items[..54], items[..]);
        let moscow = DOLLS.iter().find(|d| d.name == goals::MOSCOW).unwrap();
        assert_eq!(items_in(&doll_item(moscow, &items), 54), items);
    }

    #[test]
    fn a_doll_saved_by_the_first_version_keeps_its_mode() {
        let saved = |standby: i8| -> Compound {
            [
                ("owner_high".into(), Tag::Long(0)),
                ("owner_low".into(), Tag::Long(9)),
                ("standby".into(), Tag::Byte(standby)),
            ]
            .into()
        };
        assert_eq!(decode(&saved(1)).unwrap().mode, goals::STANDBY);
        let following = decode(&saved(0)).unwrap();
        assert_eq!(following.mode, goals::FOLLOW);
        assert!(following.enabled);
        assert_eq!(following.chat_level, DEFAULT_CHAT_LEVEL);
        assert_eq!(following.items, vec![None; INVENTORY]);
    }

    #[test]
    fn a_picked_up_doll_keeps_its_inventory_in_its_item() {
        let russia = doll_named(goals::RUSSIA).unwrap();
        let mut items = vec![None; russia.slots];
        items[0] = Some(ItemStack::new("minecraft:torch", 12));
        items[35] = Some(ItemStack::new("minecraft:iron_ingot", 3));
        let stack = doll_item(russia, &items);
        assert_eq!(stack.item.as_str(), russia.item);
        assert_eq!(stack.container().len(), 2);
        assert_eq!(items_in(&stack, russia.slots), items);
        // An empty doll's item is a plain one, which stacks.
        assert!(doll_item(russia, &vec![None; russia.slots]).extra.is_none());
        // Into fewer slots, what is past them takes the empty ones.
        let fewer = items_in(&stack, 9);
        assert_eq!(fewer.iter().flatten().count(), 2);
    }

    #[test]
    fn a_tooltip_names_items_as_the_game_does() {
        assert_eq!(item_label("minecraft:iron_ingot"), "Iron Ingot");
        assert_eq!(item_label("torch"), "Torch");
    }

    #[test]
    fn what_does_not_fit_is_left_over() {
        let mut items = vec![Some(ItemStack::new("minecraft:torch", 60)), None];
        assert_eq!(room_for(&items, &ItemStack::new("minecraft:torch", 1), 64), 68);
        let left = store_some(&mut items, &ItemStack::new("minecraft:torch", 80), 64);
        assert_eq!(left, 12);
        assert_eq!(items[1].as_ref().map(|s| s.count), Some(64));
    }

    #[test]
    fn every_doll_has_its_own_name_and_item_and_whole_rows() {
        for (i, a) in DOLLS.iter().enumerate() {
            assert!(a.slots % 9 == 0 && a.slots <= 54, "{}", a.name);
            for b in &DOLLS[i + 1..] {
                assert_ne!(a.name, b.name);
                assert_ne!(a.item, b.item);
            }
        }
        assert_eq!(health_of(doll_named(goals::GOLIATH).unwrap()), 60.0);
        assert_eq!(health_of(doll_named(goals::NETHERITE_GOLIATH).unwrap()), 63.0);
        assert_eq!(health_of(doll_named(goals::REIMU).unwrap()), 24.0);
        assert_eq!(health_of(doll_named(goals::HORAI).unwrap()), 14.0);
        assert_eq!(health_of(doll_named(goals::MOSCOW).unwrap()), 14.0);
    }

    #[test]
    fn each_doll_is_found_by_its_item_and_its_name() {
        for doll in &DOLLS {
            assert_eq!(doll_for_item(doll.item), Some(doll));
            assert_eq!(doll_named(doll.name), Some(doll));
        }
        assert_eq!(doll_named("Shanghai"), None);
    }

    #[test]
    fn the_modes_go_round_in_the_originals_order() {
        assert!(follow_only(goals::SATORI) && follow_only(goals::ALICE) && follow_only(goals::JOON) && follow_only(goals::YUKARI));
        assert!(!follow_only(goals::REIMU));
        assert_eq!(next_mode(goals::STANDBY), goals::PATROL);
        assert_eq!(next_mode(goals::PATROL), goals::FOLLOW);
        assert_eq!(next_mode(goals::FOLLOW), goals::RIDE);
        assert_eq!(next_mode(goals::RIDE), goals::STANDBY);
        // The strong modes work as patrol and riding, at twice the strength while the doll is on.
        assert_eq!(strong_mode(goals::REIMU).map(goals::base_mode), Some(goals::PATROL));
        assert_eq!(strong_mode(goals::MARISA).map(goals::base_mode), Some(goals::RIDE));
        assert_eq!(strong_mode(goals::PATCHOULI), None);
        assert_eq!((next_mode(goals::STRONG_PATROL), next_mode(goals::STRONG_RIDE)), (goals::STANDBY, goals::STANDBY));
        let id = 9_870_001;
        goals::set_state(id, goals::RIDE, true, 1);
        assert_eq!((goals::riding(id), goals::strength(id)), (true, 1.0));
        goals::set_state(id, goals::STRONG_RIDE, true, 1);
        assert_eq!((goals::riding(id), goals::strength(id)), (true, 2.0));
        goals::set_state(id, goals::STRONG_RIDE, false, 1);
        assert_eq!((goals::riding(id), goals::strength(id)), (false, 1.0));
        goals::STATES.lock().unwrap().remove(&id);
    }

    #[test]
    fn a_doll_is_summoned_quiet_named_and_with_its_health() {
        let nbt = doll_nbt(&DOLLS[1]);
        assert!(matches!(nbt.get(&"Silent".into()), Some(Tag::Byte(1))));
        assert!(matches!(nbt.get(&"CustomName".into()), Some(Tag::String(_))));
        assert!(matches!(nbt.get(&"Health".into()), Some(Tag::Float(b)) if *b == health_of(&DOLLS[1]).to_bits()));
    }

    #[test]
    fn the_secret_mode_digs_the_best_ores_first_and_coal_last() {
        for ore in ["minecraft:ancient_debris", "minecraft:diamond_ore", "minecraft:deepslate_diamond_ore", "minecraft:gold_ore",
            "minecraft:deepslate_gold_ore", "minecraft:nether_gold_ore", "minecraft:emerald_ore", "minecraft:deepslate_emerald_ore"]
        {
            assert_eq!(goals::ore_rank(ore), 0, "{ore}");
        }
        for ore in ["minecraft:iron_ore", "minecraft:redstone_ore", "minecraft:lapis_ore", "minecraft:copper_ore", "minecraft:nether_quartz_ore"] {
            assert_eq!(goals::ore_rank(ore), 1, "{ore}");
        }
        assert_eq!(goals::ore_rank("minecraft:coal_ore"), 2);
        assert_eq!(goals::ore_rank("minecraft:deepslate_coal_ore"), 2);
    }

    #[test]
    fn coal_and_iron_come_out_as_with_fortune_three() {
        assert_eq!(goals::fortune_drop("minecraft:coal_ore"), Some("minecraft:coal"));
        assert_eq!(goals::fortune_drop("minecraft:deepslate_coal_ore"), Some("minecraft:coal"));
        assert_eq!(goals::fortune_drop("minecraft:iron_ore"), Some("minecraft:raw_iron"));
        assert_eq!(goals::fortune_drop("minecraft:deepslate_iron_ore"), Some("minecraft:raw_iron"));
        assert_eq!(goals::fortune_drop("minecraft:diamond_ore"), None);
        // Fortune III: a roll of 0 to 4, at least one, at most four.
        let counts: Vec<u32> = (0..5).map(goals::fortune_count).collect();
        assert_eq!(counts, [1, 1, 2, 3, 4]);
    }

    #[test]
    fn wakasagis_hook_pulls_a_tenth_of_the_way_and_lifts() {
        let p = goals::hook_pull([0.0, 64.0, 0.0], [10.0, 64.0, -5.0]);
        assert!((p[0] + 1.0).abs() < 1e-9 && (p[2] - 0.5).abs() < 1e-9);
        assert!((p[1] - 0.2).abs() < 1e-9);
    }

    #[test]
    fn dolls_in_their_other_mode_leave_some_players_alone() {
        let (id, owner, spared, other) = (9_870_011, 1, 71 << 90, 72 << 90);
        goals::leave_alone(spared, true);
        for (mode, alone) in [
            (goals::SNIPE, true),
            (goals::STRONG_PATROL, true),
            (goals::STRONG_RIDE, true),
            (goals::PATROL, false),
            (goals::RIDE, false),
        ] {
            goals::set_state(id, mode, true, owner);
            goals::doll_hurt_by(id, goals::Foe::Player(spared));
            assert_eq!(goals::leaves_alone(id, spared), alone);
            assert_eq!(goals::grudges_of(id, owner).contains(&goals::Foe::Player(spared)), !alone);
            assert!(!goals::leaves_alone(id, other));
        }
        goals::leave_alone(spared, false);
        goals::set_state(id, goals::SNIPE, true, owner);
        assert!(!goals::leaves_alone(id, spared));
        goals::STATES.lock().unwrap().remove(&id);
    }

    #[test]
    fn grudges_are_kept_and_shared_with_the_owners_dolls() {
        goals::doll_hurt_by(90_001, goals::Foe::Player(7));
        goals::owner_hurt_by(8, goals::Foe::Mob(90_002));
        assert!(goals::grudges_of(90_001, 0).contains(&goals::Foe::Player(7)));
        // A doll whose owner (8) was hurt by a mob holds that against it too.
        assert!(goals::grudges_of(90_003, 8).contains(&goals::Foe::Mob(90_002)));
        // Its own owner is never its foe.
        goals::doll_hurt_by(90_004, goals::Foe::Player(9));
        assert!(!goals::grudges_of(90_004, 9).contains(&goals::Foe::Player(9)));
    }

    #[test]
    fn the_gap_is_no_bauble_any_more() {
        assert!(!goals::is_bauble("alice_dolls:wireless_io"));
        assert!(goals::is_bauble("minecraft:totem_of_undying"));
    }

    #[test]
    fn a_catch_gives_one_to_six_experience() {
        let seen: std::collections::HashSet<u32> = (0..500).map(fishing_xp).collect();
        assert_eq!(seen, (1..=6).collect());
    }

    #[test]
    fn wakasagi_fishes_with_lure_and_luck_three_from_level_three() {
        assert_eq!(goals::fishing_enchantments(None, 2), (0, 0));
        assert_eq!(goals::fishing_enchantments(None, goals::NATURAL_FISHER_LEVEL), (3, 3));
        assert_eq!(goals::fishing_enchantments(Some((5, 1)), 3), (5, 3));
        assert_eq!(goals::fishing_enchantments(Some((1, 2)), 1), (1, 2));
    }

    #[test]
    fn the_giga_quarry_covers_twenty_by_twenty_round_her() {
        let corner = goals::giga_corner([5, 64, 5]);
        assert_eq!(corner, [-5, 63, -5]);
        let cells = goals::giga_cells(corner, 40);
        assert_eq!(cells.len(), 400);
        let distinct: std::collections::HashSet<[i32; 3]> = cells.iter().copied().collect();
        assert_eq!(distinct.len(), 400);
        assert!(cells.iter().all(|c| c[1] == 40 && (-5..15).contains(&c[0]) && (-5..15).contains(&c[2])));
        // Each next cell is beside the last: she walks a snake, not back across the pit.
        assert!(cells.windows(2).all(|w| (w[0][0] - w[1][0]).abs() + (w[0][2] - w[1][2]).abs() == 1));
    }

    #[test]
    fn a_players_uuid_reads_from_its_four_ints() {
        assert_eq!(goals::uuid_of([1, 2, 3, 4]), 1 << 96 | 2 << 64 | 3 << 32 | 4);
        assert_eq!(goals::uuid_of([-1, 0, 0, -1]), 0xffff_ffff << 96 | 0xffff_ffff);
    }

    #[test]
    fn yukaris_tag_names_her_owner() {
        assert_eq!(owner_tag(0xab), "alice_dolls.owner.000000000000000000000000000000ab");
    }

    #[test]
    fn every_twenty_jobs_earn_love() {
        let id = 0x00ab_cdef;
        let count = |v: Vec<u32>| v.into_iter().filter(|&w| w == id).count();
        let mut earned = 0;
        for _ in 0..goals::JOBS_PER_LOVE * 2 - 1 {
            goals::worked(id);
        }
        earned += count(goals::take_worked());
        assert_eq!(earned, 1);
        goals::worked(id);
        earned += count(goals::take_worked());
        assert_eq!(earned, 2);
    }

    #[test]
    fn the_void_switch_is_where_the_screen_shows_it() {
        // A Horai's 18 slots, the bauble grid under them, then the switch row.
        let mut shown: Vec<Option<ItemStack>> = vec![None; 18 + goals::BAUBLE_CELLS];
        shown.extend(switch_row(true));
        assert_eq!(switch_slot(18), 49);
        assert_eq!(shown[switch_slot(18)].as_ref().map(|s| &*s.item), Some("minecraft:cobblestone"));
        let mut shown: Vec<Option<ItemStack>> = vec![None; 18 + goals::BAUBLE_CELLS];
        shown.extend(switch_row(false));
        assert_eq!(shown[switch_slot(18)].as_ref().map(|s| &*s.item), Some("minecraft:lava_bucket"));
    }

    #[test]
    fn yuuka_bakes_her_wheat_into_bread() {
        let total = |items: &[Option<ItemStack>], item: &str| -> u32 {
            items.iter().flatten().filter(|s| &*s.item == item).map(|s| s.count).sum()
        };
        let mut items = vec![
            Some(ItemStack::new("minecraft:wheat", 64)),
            Some(ItemStack::new("minecraft:wheat", 2)),
            None,
            Some(ItemStack::new("minecraft:bread", 63)),
            Some(ItemStack::new("minecraft:wheat_seeds", 5)),
        ];
        assert_eq!(goals::bake_bread(&mut items), 22);
        assert_eq!(total(&items, "minecraft:wheat"), 0);
        assert_eq!(total(&items, "minecraft:bread"), 63 + 22);
        assert_eq!(total(&items, "minecraft:wheat_seeds"), 5);
        // Under three, nothing.
        let mut items = vec![Some(ItemStack::new("minecraft:wheat", 2)), None];
        assert_eq!(goals::bake_bread(&mut items), 0);
        assert_eq!(total(&items, "minecraft:wheat"), 2);
        // No room for the bread: the wheat stays wheat.
        let mut items = vec![Some(ItemStack::new("minecraft:wheat", 64))];
        assert_eq!(goals::bake_bread(&mut items), 0);
        assert_eq!(total(&items, "minecraft:wheat"), 64);
        assert_eq!(total(&items, "minecraft:bread"), 0);
    }

    #[test]
    fn trampled_farmland_is_remembered_near_where_it_was() {
        goals::trampled([1000, 64, 1000], 0);
        goals::trampled([1003, 64, 1000], 0);
        goals::trampled([1001, 64, 1000], 1);
        assert_eq!(goals::trampled_near([1000, 65, 1000], 0, 6), vec![[1000, 64, 1000], [1003, 64, 1000]]);
        assert_eq!(goals::trampled_near([1000, 65, 1000], 1, 6), vec![[1001, 64, 1000]]);
        assert!(goals::trampled_near([1000, 65, 1000], 0, 0).is_empty());
        assert!(goals::trampled_near([0, 64, 0], 0, 6).is_empty());
    }

    #[test]
    fn bonemeal_grows_a_crop_two_to_five_ages() {
        assert_eq!(goals::bloom_age(0, 7, 0), 2);
        assert_eq!(goals::bloom_age(0, 7, 3), 5);
        assert_eq!(goals::bloom_age(6, 7, 3), 7);
        assert_eq!(goals::bloom_age(0, 3, 9), 3);
    }
}

/// Nitori's screen: a power bar beside it, as Mekanism's machines have, with her FE under the
/// mouse, and her battery slot marked.
pub(crate) fn nitori_power(draw: &mut dyn mod_api::DrawContext, rect: [f32; 4], mouse: [f32; 2], battery_slot: Option<usize>, fe: Option<(u32, u32)>) {
    let [x, y, w, _] = rect;
    // Her battery slot, in her menu's bauble grid, edged in power green.
    if let Some(i) = battery_slot {
        let (sx, sy) = (x + 8.0 + 18.0 * (i % 9) as f32, y + 18.0 + 18.0 * (i / 9) as f32);
        for r in [[sx - 1.0, sy - 1.0, 18.0, 1.0], [sx - 1.0, sy + 16.0, 18.0, 1.0], [sx - 1.0, sy, 1.0, 16.0], [sx + 16.0, sy, 1.0, 16.0]] {
            draw.fill(r, 0xFF3B_FB98);
        }
    }
    let Some((have, max)) = fe else { return };
    // The bar: a frame, dark inside, green from the bottom.
    let (bx, by, bw, bh) = (x + w + 2.0, y + 4.0, 8.0, 60.0);
    draw.fill([bx - 1.0, by - 1.0, bw + 2.0, bh + 2.0], 0xFF37_3737);
    draw.fill([bx, by, bw, bh], 0xFF10_1810);
    let h = (bh * have.min(max) as f32 / max.max(1) as f32).round();
    if h > 0.0 {
        draw.fill([bx, by + bh - h, bw, h], 0xFF36_E38A);
        draw.fill([bx + 1.0, by + bh - h, 2.0, h], 0xFF7F_F5B8);
    }
    draw.text("FE", [bx - 1.0, by + bh + 3.0], 0xFF36_E38A, true);
    let [mx, my] = mouse;
    if mx >= bx - 1.0 && mx <= bx + bw + 1.0 && my >= by - 1.0 && my <= by + bh + 1.0 {
        let line = format!("Nitori: {have} / {max} FE");
        let tw = draw.text_width(&line);
        draw.fill([mx + 8.0, my - 14.0, tw + 6.0, 12.0], 0xF010_0010);
        draw.text(&line, [mx + 11.0, my - 12.0], 0xFFFF_FFFF, true);
    }
}
