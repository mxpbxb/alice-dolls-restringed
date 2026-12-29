//! Doll menus borrow the entity's journaled attachment as their backing inventory.
//!
//! A doll is a data-defined mob (`alice_dolls:doll`), and the engine finds an entity's
//! capabilities by its type among the built-in ones only: a doll's own `ENTITY_ITEMS` is never
//! found, and a menu backed by it closed at once. Each open doll menu is backed instead by a
//! stand-in, an invisible marker armour stand at the doll, whose items are the doll's.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use mod_api::{Compound, Tag};
use mod_api::{
    EntityRef, Holder, Host, HostTransaction, ItemPlace, ItemResource, MenuReplace, MenuSlotPlace, Registrar,
    ResourceHandler, ServerHost, Text, Transaction,
};

use crate::players::max_stack_size;

use crate::{DOLL, DollData, KIND, bauble_block, doll_of, goals, remote, same_kind, stack_limit, switch_row};
use crate::stacks::DollStack;

const BAUBLES: usize = 512;
const FILLER: usize = BAUBLES + goals::BAUBLE_SLOTS;
const SWITCH: usize = FILLER + 2;
/// Moscow's ender chest tab, in the first cell of her bauble grid.
const ENDER_TAB: usize = SWITCH + 9;
/// Her extension parts' row, under everything else.
const EXTENSIONS: usize = ENDER_TAB + 1;
/// A doll menu's buttons (`panel`): shown in its first two rows, never taken.
const BUTTONS: usize = EXTENSIONS + remote::SLOTS;
pub(crate) const BUTTON_SLOTS: usize = 27;
/// The buttons each doll's open menu shows.
static PANEL_ROWS: LazyLock<Mutex<HashMap<u32, Vec<Option<DollStack>>>>> = LazyLock::new(Default::default);

pub(crate) fn set_buttons(doll: u32, row: Vec<Option<DollStack>>) {
    PANEL_ROWS.lock().ok().map(|mut p| p.insert(doll, row));
}

pub(crate) fn forget_buttons(doll: u32) {
    PANEL_ROWS.lock().ok().map(|mut p| p.remove(&doll));
}

/// A doll's menu: two rows of buttons, its bauble grid and its row of chips.
pub(crate) fn open_panel(host: &mut dyn ServerHost, uuid: u128, id: u32, title: Text, joon: bool) -> Option<i32> {
    let player = host.player(uuid)?;
    let doll = host.entity(id)?;
    let rows = if joon { 3 } else { 6 };
    let name = format!("alice_dolls_native:inventory_{rows}");
    let kind = host.menu_keys().into_iter().find(|kind| kind.id(host) == name)?;
    let window = player.open_mod_menu(host, kind, title, Vec::new(), None, MenuReplace::CloseFirst).ok()??;
    let Some(stand) = stand_in(host, uuid, doll, window) else {
        host.close_menu(uuid);
        release(host, uuid, None);
        return None;
    };
    if !bind_panel(host, uuid, stand, window, joon) {
        crate::debug(host, &format!("menu {id}: its slots would not bind"));
        host.close_menu(uuid);
        release(host, uuid, None);
        return None;
    }
    Some(window)
}

/// A doll's bauble grid with its row of chips under it, over the player's inventory and hotbar.
pub(crate) fn open_slots(host: &mut dyn ServerHost, uuid: u128, id: u32, title: Text) -> Option<i32> {
    let player = host.player(uuid)?;
    let doll = host.entity(id)?;
    let name = format!("alice_dolls_native:inventory_{}", (goals::BAUBLE_CELLS + remote::SLOTS).div_ceil(9));
    let kind = host.menu_keys().into_iter().find(|kind| kind.id(host) == name)?;
    let window = player.open_mod_menu(host, kind, title, Vec::new(), None, MenuReplace::CloseFirst).ok()??;
    let bound = stand_in(host, uuid, doll, window).is_some_and(|entity| {
        let baubles = (0..goals::BAUBLE_CELLS).map(|cell| goals::bauble_cell(cell, 0).flatten().map_or(FILLER, |slot| BAUBLES + slot));
        let parts = (0..remote::SLOTS).map(|column| EXTENSIONS + column);
        let places = baubles.chain(parts).map(|slot| MenuSlotPlace::EntityItems { entity, slot }).collect();
        back(host, uuid, window, places)
    });
    if !bound {
        host.close_menu(uuid);
        release(host, uuid, None);
        return None;
    }
    Some(window)
}

/// The menu's slots backed; why not, when the game refuses, goes in the log.
fn back(host: &mut dyn ServerHost, uuid: u128, window: i32, places: Vec<MenuSlotPlace>) -> bool {
    let Some(player) = host.player(uuid) else { return false };
    crate::throw::backed(uuid, window, places.clone());
    match player.back_mod_menu_slots(host, window, places) {
        Ok(()) => true,
        Err(why) => {
            crate::debug(host, &format!("menu {window}: its slots were refused: {why:?}"));
            false
        }
    }
}

/// A doll's void filter screen: its 27 cells all buttons, shown and never taken.
pub(crate) fn open_filter(host: &mut dyn ServerHost, uuid: u128, id: u32, title: Text) -> Option<i32> {
    let player = host.player(uuid)?;
    let doll = host.entity(id)?;
    let kind = host.menu_keys().into_iter().find(|kind| kind.id(host) == "alice_dolls_native:inventory_3")?;
    let window = player.open_mod_menu(host, kind, title, Vec::new(), None, MenuReplace::CloseFirst).ok()??;
    let Some(stand) = stand_in(host, uuid, doll, window) else {
        host.close_menu(uuid);
        release(host, uuid, None);
        return None;
    };
    if !bind_filter(host, uuid, stand, window) {
        host.close_menu(uuid);
        release(host, uuid, None);
        return None;
    }
    Some(window)
}

pub(crate) fn refresh_filter(host: &mut dyn ServerHost, uuid: u128, id: u32, window: i32) -> bool {
    let stand = STAND_OF.lock().ok().and_then(|s| s.get(&uuid).map(|(_, stand, _)| *stand));
    let backs_it = stand.is_some_and(|s| STAND_FOR.lock().is_ok_and(|f| f.get(&s) == Some(&id)));
    match stand.filter(|_| backs_it).and_then(|s| host.entity(s)) {
        Some(entity) => bind_filter(host, uuid, entity, window),
        None => false,
    }
}

fn bind_filter(host: &mut dyn ServerHost, uuid: u128, entity: EntityRef, window: i32) -> bool {
    let places = (0..BUTTON_SLOTS).map(|i| MenuSlotPlace::EntityItems { entity, slot: BUTTONS + i }).collect();
    back(host, uuid, window, places)
}

/// The menu's slots backed again, so the client sees the buttons as they are now.
pub(crate) fn refresh_panel(host: &mut dyn ServerHost, uuid: u128, id: u32, window: i32, joon: bool) -> bool {
    let stand = STAND_OF.lock().ok().and_then(|s| s.get(&uuid).map(|(_, stand, _)| *stand));
    let backs_it = stand.is_some_and(|s| STAND_FOR.lock().is_ok_and(|f| f.get(&s) == Some(&id)));
    match stand.filter(|_| backs_it).and_then(|s| host.entity(s)) {
        Some(entity) => bind_panel(host, uuid, entity, window, joon),
        None => false,
    }
}

fn bind_panel(host: &mut dyn ServerHost, uuid: u128, entity: EntityRef, window: i32, joon: bool) -> bool {
    let buttons = (0..18).map(|i| BUTTONS + i);
    let baubles = (0..if joon { 0 } else { goals::BAUBLE_CELLS }).map(|cell| match goals::bauble_cell(cell, 0).flatten() {
        Some(slot) => BAUBLES + slot,
        None => FILLER,
    });
    let parts = (0..remote::SLOTS).map(|column| EXTENSIONS + column);
    let places = buttons.chain(baubles).chain(parts).map(|slot| MenuSlotPlace::EntityItems { entity, slot }).collect();
    back(host, uuid, window, places)
}

/// The first bauble grid cell: where Moscow's ender chest tab sits.
pub(crate) const ENDER_CELL: usize = 0;
const ENDER_SLOTS: usize = 27;
/// The screen's slot the extension row starts at, under `view` storage slots, the bauble grid (Joon
/// has none) and the keep-or-void switch's row.
pub(crate) fn extension_row(view: usize, joon: bool, switch: bool) -> usize {
    view + if joon { 0 } else { goals::BAUBLE_CELLS } + usize::from(switch) * 9
}
/// The title of the ender chest screen Moscow opens.
pub(crate) const ENDER_TITLE: &str = "Ender Chest";

/// The stand-ins: stand -> doll, and player -> (dimension, stand) for the menu they have open.
static STAND_FOR: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);
static STAND_OF: LazyLock<Mutex<HashMap<u128, (String, u32, i32)>>> = LazyLock::new(Default::default);
/// Stand-ins holding a player's ender chest (stand -> player): its 27 slots are staged in the
/// stand's own doll data, journaled as a doll's are, and written back to the ender chest each
/// tick and when the screen closes.
static STAND_ENDER: LazyLock<Mutex<HashMap<u32, u128>>> = LazyLock::new(Default::default);
pub(crate) const STAND_TAG: &str = "alice_dolls_menu";

pub(crate) fn stand_nbt() -> Compound {
    [
        ("Invisible".into(), Tag::Byte(1)),
        ("Marker".into(), Tag::Byte(1)),
        ("NoGravity".into(), Tag::Byte(1)),
        ("Invulnerable".into(), Tag::Byte(1)),
        ("Silent".into(), Tag::Byte(1)),
        ("Tags".into(), Tag::List(vec![Tag::String(STAND_TAG.into())])),
    ]
    .into()
}

pub(crate) fn register(registrar: &mut dyn Registrar) {
    registrar.entity_capability(&mod_api::ENTITY_ITEMS, KIND, |host, entity, ()| {
        DOLL.has(host, Holder::Entity(entity.id())).ok().filter(|exists| *exists)?;
        Some(Box::new(DollInventory(entity, false)))
    });
    // Ahead of the game's own, and only for a stand standing in for a doll: any other stand is
    // the game's.
    registrar.entity_capability_before_game(&mod_api::ENTITY_ITEMS, "minecraft:armor_stand", |host, stand, ()| {
        let doll = STAND_FOR.lock().ok()?.get(&stand.id()).copied()?;
        if STAND_ENDER.lock().ok()?.contains_key(&stand.id()) {
            DOLL.has(host, Holder::Entity(stand.id())).ok().filter(|exists| *exists)?;
            return Some(Box::new(DollInventory(stand, true)));
        }
        DOLL.has(host, Holder::Entity(doll)).ok().filter(|exists| *exists)?;
        Some(Box::new(DollInventory(host.entity(doll)?, false)))
    });
}

/// The ender chest staged on stand-in `stand` written back to `player`'s, slot by changed slot.
fn flush_one(host: &mut dyn ServerHost, stand: u32, player: u128) {
    let Ok(data) = DOLL.get(host, Holder::Entity(stand)) else { return };
    let Some(who) = host.player(player) else { return };
    let current: HashMap<u32, mod_api::ItemStack> = who.ender_chest(host).unwrap_or_default().into_iter().collect();
    for (i, want) in data.items.iter().enumerate().take(ENDER_SLOTS) {
        let slot = i as u32;
        let have = current.get(&slot).and_then(|s| DollStack::from_game(host, s));
        if have != *want {
            let stack = want.as_ref().and_then(|w| w.to_game(host));
            let _ = who.set_ender_chest_slot(host, slot, stack);
        }
    }
}

/// In entity `id`'s tick: an ender chest staged on it (or on the stand-in of the doll it is)
/// written back.
pub(crate) fn tick_ender(host: &mut dyn ServerHost, id: u32) {
    let open: Vec<(u32, u128)> = match STAND_ENDER.lock() {
        Ok(e) if !e.is_empty() => e.iter().map(|(s, p)| (*s, *p)).collect(),
        _ => return,
    };
    for (stand, player) in open {
        let of_doll = STAND_FOR.lock().is_ok_and(|f| f.get(&stand) == Some(&id));
        if stand == id || of_doll {
            flush_one(host, stand, player);
        }
    }
}

/// Moscow's ender chest tab: `player`'s own ender chest on a screen of its own, by doll `id`.
pub(crate) fn open_ender(host: &mut dyn ServerHost, uuid: u128, id: u32) -> Option<i32> {
    let player = host.player(uuid)?;
    let doll = host.entity(id)?;
    let kind = host.menu_keys().into_iter().find(|kind| kind.id(host) == "alice_dolls_native:inventory_3")?;
    let window = player.open_mod_menu(host, kind, Text::literal(ENDER_TITLE), Vec::new(), None, MenuReplace::CloseFirst).ok()??;
    let Some(stand) = stand_in(host, uuid, doll, window) else {
        host.close_menu(uuid);
        return None;
    };
    let mut items: Vec<Option<DollStack>> = vec![None; ENDER_SLOTS];
    for (slot, stack) in player.ender_chest(host).unwrap_or_default() {
        if let Some(cell) = items.get_mut(slot as usize) {
            *cell = DollStack::from_game(host, &stack);
        }
    }
    let staged = DOLL.set(host, Holder::Entity(stand.id()), DollData { items, ..DollData::default() }).is_ok();
    STAND_ENDER.lock().ok()?.insert(stand.id(), uuid);
    let places = (0..ENDER_SLOTS).map(|slot| MenuSlotPlace::EntityItems { entity: stand, slot }).collect();
    if !staged || !back(host, uuid, window, places) {
        // Nothing was taken from the ender chest: the stand-in goes without writing back.
        STAND_ENDER.lock().ok().map(|mut e| e.remove(&stand.id()));
        host.close_menu(uuid);
        release(host, uuid, None);
        return None;
    }
    Some(window)
}

/// The stand-in for `player`'s doll menu, gone: the menu `window` closed (None: whichever it
/// backs, as another menu replaces it). An ender chest staged on it is written back first.
/// Whether it held an ender chest.
pub(crate) fn release(host: &mut dyn ServerHost, player: u128, window: Option<i32>) -> bool {
    let Some((_, stand, backs)) = STAND_OF.lock().ok().and_then(|s| s.get(&player).cloned()) else { return false };
    if window.is_some_and(|w| w != backs) {
        return false;
    }
    STAND_OF.lock().ok().map(|mut s| s.remove(&player));
    let ender = STAND_ENDER.lock().ok().and_then(|mut e| e.remove(&stand)).is_some();
    if ender {
        flush_one(host, stand, player);
    }
    STAND_FOR.lock().ok().map(|mut s| s.remove(&stand));
    if let Some(entity) = host.entity(stand) {
        entity.remove(host, mod_api::RemovalReason::Discarded);
    }
    ender
}

/// Whether some open screen is backed by doll `doll`.
pub(crate) fn backs(doll: u32) -> bool {
    STAND_FOR.lock().is_ok_and(|s| s.values().any(|d| *d == doll))
}

/// A new stand-in for doll `doll`, at it, for `player`'s menu.
fn stand_in(host: &mut dyn ServerHost, player: u128, doll: EntityRef, window: i32) -> Option<EntityRef> {
    release(host, player, None);
    let dimension = doll.level(host)?.dimension_id().to_owned();
    let at = doll.position(host)?;
    let stand = host.summon(&dimension, "minecraft:armor_stand", at, stand_nbt())?;
    STAND_FOR.lock().ok()?.insert(stand, doll.id());
    STAND_OF.lock().ok()?.insert(player, (dimension, stand, window));
    host.entity(stand)
}

pub(crate) fn open(
    host: &mut dyn ServerHost,
    uuid: u128,
    id: u32,
    title: Text,
    layout: goals::MenuLayout,
    has_switch: bool,
    replace: MenuReplace,
) -> Option<i32> {
    let player = host.player(uuid)?;
    let doll = host.entity(id)?;
    // Its storage alone (its baubles, chips and switches are in its menu), or, with no storage
    // shown, its bauble grid alone.
    let _ = has_switch;
    let storage = layout.slots > 0;
    let rows = if storage { layout.slots.div_ceil(9) } else { goals::BAUBLE_CELLS.div_ceil(9) };
    let total_rows = rows.max(3);
    let name = format!("alice_dolls_native:inventory_{total_rows}");
    let kind = host.menu_keys().into_iter().find(|kind| kind.id(host) == name)?;
    let window = player.open_mod_menu(host, kind, title, Vec::new(), None, replace).ok()??;
    let Some(stand) = stand_in(host, uuid, doll, window) else {
        crate::debug(host, &format!("inventory {id}: no stand-in for its menu"));
        host.close_menu(uuid);
        release(host, uuid, None);
        return None;
    };
    if !bind(host, uuid, stand, window, layout, false, false, !storage) {
        crate::debug(host, &format!("inventory {id}: its menu's slots would not bind"));
        host.close_menu(uuid);
        release(host, uuid, None);
        return None;
    }
    Some(window)
}

pub(crate) fn refresh(host: &mut dyn ServerHost, uuid: u128, id: u32, window: i32, layout: goals::MenuLayout, has_switch: bool) -> bool {
    let stand = STAND_OF.lock().ok().and_then(|s| s.get(&uuid).map(|(_, stand, _)| *stand));
    let backs_it = stand.is_some_and(|s| STAND_FOR.lock().is_ok_and(|f| f.get(&s) == Some(&id)));
    let _ = has_switch;
    match stand.filter(|_| backs_it).and_then(|s| host.entity(s)) {
        Some(entity) => bind(host, uuid, entity, window, layout, false, false, layout.slots == 0),
        None => false,
    }
}

fn bind(
    host: &mut dyn ServerHost,
    uuid: u128,
    entity: EntityRef,
    window: i32,
    layout: goals::MenuLayout,
    has_switch: bool,
    ender_tab: bool,
    with_baubles: bool,
) -> bool {
    let slots = (0..layout.slots).map(|slot| {
        let slot = layout.offset + slot;
        if slot < layout.total { slot } else { FILLER + 1 }
    });
    let baubles = (0..if with_baubles { goals::BAUBLE_CELLS } else { 0 })
        .map(|cell| match goals::bauble_cell(cell, 0).flatten() {
            Some(slot) => BAUBLES + slot,
            None if ender_tab && cell == ENDER_CELL => ENDER_TAB,
            None => FILLER,
        });
    let switch = (0..usize::from(has_switch) * 9).map(|column| SWITCH + column);
    // The grid on a screen of its own has no row of parts.
    let parts = std::iter::empty::<usize>();
    let places = slots.chain(baubles).chain(switch).chain(parts)
        .map(|slot| MenuSlotPlace::EntityItems { entity, slot })
        .collect();
    back(host, uuid, window, places)
}

/// The class a doll part or bauble is of: two of a class never go on one doll. Each is its own
/// class but the PE Generators, which are one.
fn part_class(item: &str) -> &str {
    if crate::pe::kind(item).is_some() { "pe_generator" } else { item }
}

fn same_class(a: &str, b: &str) -> bool {
    part_class(a) == part_class(b)
}

fn is_ooedo(host: &dyn Host, id: u32) -> bool {
    doll_of(host, id).is_some_and(|doll| doll.name == goals::OOEDO)
}

fn is_nitori(host: &dyn Host, id: u32) -> bool {
    doll_of(host, id).is_some_and(|doll| doll.name == goals::NITORI)
}

/// A doll's inventory, or (`.1`) an ender chest staged on a stand-in: plain slots, no armour
/// or shield places and no doll's stack limits.
struct DollInventory(EntityRef, bool);

impl DollInventory {
    fn holder(&self) -> Holder {
        Holder::Entity(self.0.id())
    }

    fn item(data: &DollData, index: usize) -> Option<&DollStack> {
        if index >= EXTENSIONS {
            data.extensions.get(index - EXTENSIONS)?.as_ref()
        } else if index >= BAUBLES {
            data.baubles.get(index - BAUBLES)?.as_ref()
        } else {
            data.items.get(index)?.as_ref()
        }
    }

    fn slot(data: &mut DollData, index: usize) -> Option<&mut Option<DollStack>> {
        if index >= EXTENSIONS {
            data.extensions.get_mut(index - EXTENSIONS)
        } else if index >= BAUBLES {
            data.baubles.get_mut(index - BAUBLES)
        } else {
            data.items.get_mut(index)
        }
    }

    fn capacity_for(&self, host: &dyn Host, data: &DollData, index: usize, resource: &ItemResource) -> u32 {
        let item = resource.item().id(host);
        if self.1 {
            if index >= data.items.len().min(ENDER_SLOTS) {
                return 0;
            }
            return host.max_stack_size(resource.item()).unwrap_or(64);
        }
        if index >= EXTENSIONS {
            // One of each part (and of each class of part), and only on the dolls it goes on.
            let others = data.extensions.iter().enumerate().filter(|(i, s)| *i != index - EXTENSIONS && s.as_ref().is_some_and(|s| same_class(&s.item, &item))).count();
            let chip = item == crate::STACK_CHIP;
            let twice = others >= if !chip { 1 } else if data.phantom { remote::SLOTS } else { crate::STACK_CHIPS };
            let fits = (chip && data.phantom) || doll_of(host, self.0.id()).is_some_and(|doll| remote::fits(doll.name, &item));
            return u32::from(index < EXTENSIONS + remote::SLOTS && fits && !twice);
        }
        if index >= BAUBLES {
            // One of each bauble, and one of each class: no two PE Generators, of any kind.
            let twice = data.baubles.iter().enumerate().any(|(i, s)| i != index - BAUBLES && s.as_ref().is_some_and(|s| same_class(&s.item, &item)));
            // Nitori's last bauble cell is her battery slot: any one item, which she draws power from.
            if index == BAUBLES + crate::NITORI_BATTERY && (is_nitori(host, self.0.id()) || is_ooedo(host, self.0.id())) {
                return u32::from(!twice);
            }
            // And one PE Generator, which powers her flight.
            if crate::pe::kind(&item).is_some() && index < FILLER && is_nitori(host, self.0.id()) {
                return u32::from(!twice);
            }
            return u32::from(index < FILLER && goals::is_bauble(&item) && !twice);
        }
        let total = data.items.len();
        if doll_of(host, self.0.id()).is_some_and(|doll| crate::output_slot(doll.name, total, index)) {
            return 0;
        }
        if index >= total || (data.phantom && index == 0) {
            return 0;
        }
        // Joon wears nothing: all her slots are storage.
        if total > goals::ARMOUR_SLOTS && !doll_of(host, self.0.id()).is_some_and(|doll| goals::wears_nothing(doll.name)) {
            if let Some(part) = (0..goals::ARMOUR_SLOTS).find(|&part| index == goals::armour_slot(total, part)) {
                return u32::from(goals::armour_part(&item) == Some(part));
            }
            if index == goals::shield_slot(total) {
                return u32::from(item == "minecraft:shield");
            }
        }
        crate::slot_max(host, doll_of(host, self.0.id()).map_or("", |doll| doll.name), data, &item)
    }

    fn shown_item(&self, data: &DollData, index: usize) -> Option<DollStack> {
        if !self.1 && (BUTTONS..BUTTONS + BUTTON_SLOTS).contains(&index) {
            return PANEL_ROWS.lock().ok()?.get(&self.0.id())?.get(index - BUTTONS)?.clone();
        }
        match index {
            FILLER => bauble_block(&[]).into_iter().next().flatten(),
            ENDER_TAB => Some(DollStack::new("minecraft:ender_chest", 1)),
            SWITCH..ENDER_TAB => switch_row(data.keep_rock).get(index - SWITCH)?.clone(),
            _ => Self::item(data, index).cloned(),
        }
    }
}

impl ResourceHandler<ItemResource> for DollInventory {
    fn size(&self, _: &mut dyn ServerHost) -> usize {
        BUTTONS + BUTTON_SLOTS
    }

    fn resource(&self, host: &mut dyn ServerHost, index: usize) -> Option<ItemResource> {
        let data = DOLL.get(host, self.holder()).ok()?;
        let mut item = self.shown_item(&data, index)?;
        item.count = 1;
        Some(ItemResource::of(&item.to_game(host)?))
    }

    fn amount(&self, host: &mut dyn ServerHost, index: usize) -> u32 {
        let Some(item) = DOLL.get(host, self.holder()).ok().and_then(|data| self.shown_item(&data, index)) else { return 0 };
        // Past an item's stack (Moscow's slots), the game's slot shows and hands out a stack's
        // worth and the rest stays; the client draws the real count, and `big_click` goes past it.
        item.count.min(max_stack_size(host, &item.item).unwrap_or(64).max(1))
    }

    fn capacity(&self, host: &mut dyn ServerHost, index: usize, resource: &ItemResource) -> u32 {
        let Ok(data) = DOLL.get(host, self.holder()) else { return 0 };
        self.capacity_for(host, &data, index, resource)
    }

    fn insert(
        &self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        index: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        if host.transaction_depth(tx).is_none() { return 0; }
        let Ok(mut data) = DOLL.get(host, self.holder()) else { return 0 };
        let limit = self.capacity_for(host, &data, index, resource);
        let Some(mut candidate) = DollStack::from_game(host, resource.as_stack()) else { return 0 };
        if !self.1 && crate::worn::is_herself(self.0.id(), &candidate) {
            return 0;
        }
        let Some(slot) = Self::slot(&mut data, index) else { return 0 };
        if slot.as_ref().is_some_and(|stack| !same_kind(stack, &candidate)) {
            return 0;
        }
        let count = slot.as_ref().map_or(0, |stack| stack.count);
        let inserted = amount.min(limit.saturating_sub(count));
        if inserted == 0 { return 0; }
        candidate.count = count + inserted;
        *slot = Some(candidate);
        if crate::worn::save(host, self.holder(), data) { inserted } else { 0 }
    }

    fn extract(
        &self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        index: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        if host.transaction_depth(tx).is_none() { return 0; }
        let Ok(mut data) = DOLL.get(host, self.holder()) else { return 0 };
        if !self.1 && data.phantom && index == 0 {
            return 0;
        }
        let Some(candidate) = DollStack::from_game(host, resource.as_stack()) else { return 0 };
        let Some(slot) = Self::slot(&mut data, index) else { return 0 };
        let Some(stack) = slot.as_mut().filter(|stack| same_kind(stack, &candidate)) else { return 0 };
        let extracted = amount.min(stack.count);
        if extracted == 0 { return 0; }
        stack.count -= extracted;
        if stack.count == 0 {
            *slot = None;
        }
        if crate::worn::save(host, self.holder(), data) { extracted } else { 0 }
    }
}

pub fn inventory_screen(menu: &str) -> Option<mod_api::Screen> {
    let rows = menu.strip_prefix("alice_dolls_native:inventory_")?.parse::<u8>().ok()?;
    if !(3..=7).contains(&rows) {
        return None;
    }
    let slots = (0..rows * 9)
        .map(|slot| Some([8.0 + 18.0 * f32::from(slot % 9), 18.0 + 18.0 * f32::from(slot / 9)]))
        .collect();
    Some(mod_api::Screen {
        width: 176.0,
        height: 114.0 + f32::from(rows) * 18.0,
        slots,
        inventory_y: 31.0 + f32::from(rows) * 18.0,
        inventory_x: 8.0,
        ..mod_api::Screen::default()
    })
}

/// Whether doll slot `d` of `total` is a plain storage slot: not past her slots, not an armour
/// or shield place.
pub(crate) fn plain_slot(total: usize, d: usize) -> bool {
    if d >= total {
        return false;
    }
    total <= goals::ARMOUR_SLOTS
        || ((0..goals::ARMOUR_SLOTS).all(|part| d != goals::armour_slot(total, part)) && d != goals::shield_slot(total))
}

/// One of `stack`, as the game's resource.
fn resource_of(host: &dyn Host, stack: &DollStack) -> Option<ItemResource> {
    let mut one = stack.clone();
    one.count = 1;
    Some(ItemResource::of(&one.to_game(host)?))
}

/// A click on Moscow's screen done here, past the game's slots (as Sophisticated Backpacks' stack
/// upgrades do): a menu slot stops at an item's stack, and hers hold more. `slot` is the screen's
/// slot: one of hers shown from `offset` (`view` of them), taken from or put into with the left
/// or (`right`) the right button; or with `shift`, one of the player's inventory, moved into her
/// onto stacks like it first and then into empty slots. Unstackable items stay one to a slot.
/// What the click changed; nothing is lost when it can't be done.
pub(crate) fn big_click(
    host: &mut dyn ServerHost,
    uuid: u128,
    doll: u32,
    offset: usize,
    view: usize,
    slot: usize,
    right: bool,
    shift: bool,
) -> bool {
    let Some(player) = host.player(uuid) else { return false };
    let Some(menu) = player.container_menu(host) else { return false };
    let holder = Holder::Entity(doll);
    // What the click moves is moved before it is saved: with her item gone it could not be.
    if !crate::worn::in_place(host, doll) {
        return false;
    }
    let Ok(mut data) = DOLL.get(host, holder) else { return false };
    let Some(name) = doll_of(host, doll).map(|d| d.name) else { return false };
    let Some(limit) = stack_limit(name, &data) else { return false };
    let limit_of = |host: &dyn Host, item: &str| match max_stack_size(host, item).unwrap_or(64) {
        1 => 1,
        _ => limit,
    };
    let total = data.items.len();
    let cursor = ItemPlace::PlayerCursor { menu };
    if shift {
        let from = ItemPlace::MenuSlot { menu, slot };
        let Some(res) = from.resource(host) else { return false };
        let have = from.amount(host);
        let Some(moving) = DollStack::from_game(host, res.as_stack()) else { return false };
        let limit = limit_of(host, &moving.item);
        let mut left = have;
        let mut plan: Vec<(usize, u32)> = Vec::new();
        for merge in [true, false] {
            for d in (0..total).filter(|&d| plain_slot(total, d) && !(data.phantom && d == 0) && !crate::output_slot(name, total, d)) {
                let count = match &data.items[d] {
                    Some(here) if merge && same_kind(here, &moving) => here.count,
                    None if !merge => 0,
                    _ => continue,
                };
                let put = left.min(limit.saturating_sub(count));
                if put > 0 {
                    plan.push((d, put));
                    left -= put;
                }
            }
        }
        let moved = have - left;
        if moved == 0 || host.transaction(|host, tx| if from.extract(host, tx, &res, moved) == moved { Ok(()) } else { Err(()) }).is_err() {
            return false;
        }
        for (d, put) in plan {
            match &mut data.items[d] {
                Some(here) => here.count += put,
                empty => *empty = Some(DollStack { count: put, ..moving.clone() }),
            }
        }
        return crate::worn::save(host, holder, data);
    }
    let d = offset + slot;
    if slot >= view || !plain_slot(total, d) || (data.phantom && d == 0) {
        return false;
    }
    let here = data.items[d].clone();
    match (cursor.resource(host), here) {
        (None, None) => return false,
        // An empty cursor takes a stack's worth (half of what is here with the right button, no
        // more than a stack).
        (None, Some(stack)) => {
            let max = max_stack_size(host, &stack.item).unwrap_or(64).max(1);
            let take = if right { stack.count.div_ceil(2) } else { stack.count }.min(max);
            let Some(res) = resource_of(host, &stack) else { return false };
            if host.transaction(|host, tx| if cursor.insert(host, tx, &res, take) == take { Ok(()) } else { Err(()) }).is_err() {
                return false;
            }
            data.items[d] = (stack.count > take).then(|| DollStack { count: stack.count - take, ..stack });
        }
        // Grand Guignol's second row: hers to fill.
        (Some(_), _) if crate::output_slot(name, total, d) => return false,
        (Some(res), here) => {
            let carried = cursor.amount(host);
            let Some(held) = DollStack::from_game(host, res.as_stack()) else { return false };
            match here {
                // Another item: swapped, when what is here fits on the cursor.
                Some(stack) if !same_kind(&stack, &held) => {
                    let max = max_stack_size(host, &stack.item).unwrap_or(64);
                    if stack.count > max || carried > limit_of(host, &held.item) {
                        return false;
                    }
                    let Some(back) = resource_of(host, &stack) else { return false };
                    let swapped = host.transaction(|host, tx| {
                        let ok = cursor.extract(host, tx, &res, carried) == carried
                            && cursor.insert(host, tx, &back, stack.count) == stack.count;
                        if ok { Ok(()) } else { Err(()) }
                    });
                    if swapped.is_err() {
                        return false;
                    }
                    data.items[d] = Some(DollStack { count: carried, ..held });
                }
                // The same item or an empty slot: all of the cursor (one with the right button), up
                // to her stack.
                here => {
                    let count = here.as_ref().map_or(0, |s| s.count);
                    let put = (if right { 1 } else { carried }).min(limit_of(host, &held.item).saturating_sub(count));
                    if put == 0 || host.transaction(|host, tx| if cursor.extract(host, tx, &res, put) == put { Ok(()) } else { Err(()) }).is_err() {
                        return false;
                    }
                    data.items[d] = Some(DollStack { count: count + put, ..here.unwrap_or(held) });
                }
            }
        }
    }
    crate::worn::save(host, holder, data)
}
