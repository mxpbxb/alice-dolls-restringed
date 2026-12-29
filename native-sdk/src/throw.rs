//! Throwing items out of a menu whose slots a mod backs. The game answers only plain and shift
//! clicks there; a throw (the drop key, or a click outside with a stack held) comes to the mod.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use mod_api::{Hand, HostTransaction, ItemPlace, MenuClickedEvent, MenuRef, MenuSlotPlace, PlayerRef, ServerHost};

/// Each player's open menu and what backs it, to show it afresh after a throw.
static BACKED: LazyLock<Mutex<HashMap<u128, (i32, Vec<MenuSlotPlace>)>>> = LazyLock::new(Default::default);

/// Notes that `places` back `window` now.
pub(crate) fn backed(player: u128, window: i32, places: Vec<MenuSlotPlace>) {
    if let Ok(mut backed) = BACKED.lock() {
        backed.insert(player, (window, places));
    }
}

pub(crate) fn closed(player: u128, window: i32) {
    if let Ok(mut backed) = BACKED.lock()
        && backed.get(&player).is_some_and(|(w, _)| *w == window)
    {
        backed.remove(&player);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum From {
    Cursor,
    Slot(usize),
}

/// What a click throws, and whether all of it: outside, the held stack (left) or one of it
/// (right); the drop key over a slot, one of its stack, or all with Control.
fn thrown(slot: i32, button: i32, mode: i32) -> Option<(From, bool)> {
    match (mode, slot, button) {
        (0, -999, 0 | 1) => Some((From::Cursor, button == 0)),
        (4, 0.., 0 | 1) => Some((From::Slot(slot as usize), button == 1)),
        _ => None,
    }
}

/// The menu slot of the held item this menu shows the inside of: it takes no click.
fn locked(places: &[MenuSlotPlace], selected: Option<usize>) -> Option<usize> {
    let held = places.iter().any(|p| matches!(p, MenuSlotPlace::HeldItem { hand: Hand::Main, .. }));
    held.then(|| places.len() + 27 + selected.unwrap_or(0))
}

/// A click the game left to the mods, in a menu of this mod's: a throw is done here.
pub(crate) fn clicked(host: &mut dyn ServerHost, event: &MenuClickedEvent) {
    let Some((from, all)) = thrown(event.slot, event.button, event.mode) else { return };
    let Some((window, places)) = BACKED.lock().ok().and_then(|b| b.get(&event.uuid).cloned()) else { return };
    if window != event.window {
        return;
    }
    let Some(player) = host.player(event.uuid) else { return };
    let Some(menu) = host.menu(event.uuid, window) else { return };
    if player.game_mode(host) == Some(mod_api::GameMode::Spectator) {
        return;
    }
    let locked = locked(&places, player.selected_slot(host));
    if throw(host, player, menu, from, all, locked) {
        show(host, player, window, places);
    }
}

fn throw(host: &mut dyn ServerHost, player: PlayerRef, menu: MenuRef, from: From, all: bool, locked: Option<usize>) -> bool {
    let place = match from {
        From::Cursor => menu.cursor(),
        // The drop key is for an empty hand, as in the game's own menus.
        From::Slot(slot) if locked != Some(slot) && menu.cursor().amount(host) == 0 => ItemPlace::MenuSlot { menu, slot },
        From::Slot(_) => return false,
    };
    let Some(resource) = place.resource(host) else { return false };
    let Some(mut stack) = place.stack(host) else { return false };
    let count = if all { place.amount(host) } else { 1 };
    if count == 0 {
        return false;
    }
    // Out of its slot first: what the slot will not give is not thrown.
    let taken = host.transaction(|host, tx| if place.extract(host, tx, &resource, count) == count { Ok(()) } else { Err(()) });
    if taken.is_err() {
        return false;
    }
    stack.set_count(count);
    // Thrown, unless something stops it: then it goes back where it was. A mod that stops a throw
    // may hand the item back itself, and it must not come back twice.
    let item = stack.item().id(host);
    let before = carried(host, player, &item);
    if !matches!(player.drop_stack(host, stack, true), Ok(None)) && carried(host, player, &item) <= before {
        let _ = host.transaction(|host, tx| if place.insert(host, tx, &resource, count) == count { Ok(()) } else { Err(()) });
    }
    true
}

/// How many of `item` the player's own slots hold.
fn carried(host: &mut dyn ServerHost, player: PlayerRef, item: &str) -> u32 {
    let mut n = 0;
    for slot in 0..36 {
        let place = ItemPlace::PlayerSlot { player: player.uuid(), slot };
        if place.stack(host).is_some_and(|s| s.item().id(host) == item) {
            n += place.amount(host);
        }
    }
    n
}

/// The whole menu and the held stack sent again. The game sends them when a menu's backing gets
/// shorter, so the last slot is let go and taken back at once.
fn show(host: &mut dyn ServerHost, player: PlayerRef, window: i32, places: Vec<MenuSlotPlace>) {
    let fewer = places[..places.len().saturating_sub(1)].to_vec();
    if player.back_mod_menu_slots(host, window, fewer).is_ok() && player.back_mod_menu_slots(host, window, places).is_err() {
        host.close_menu(player.uuid());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_throws_are_answered() {
        assert_eq!(thrown(-999, 0, 0), Some((From::Cursor, true)));
        assert_eq!(thrown(-999, 1, 0), Some((From::Cursor, false)));
        assert_eq!(thrown(5, 0, 4), Some((From::Slot(5), false)));
        assert_eq!(thrown(5, 1, 4), Some((From::Slot(5), true)));
        // The drop key outside, a plain, shift, swap or drag click: not a throw.
        for (slot, button, mode) in [(-999, 0, 4), (5, 0, 0), (5, 0, 1), (5, 3, 2), (-999, 0, 5), (-1, 0, 4)] {
            assert_eq!(thrown(slot, button, mode), None);
        }
    }

    #[test]
    fn the_held_item_itself_is_never_thrown() {
        let held = [MenuSlotPlace::HeldItem { hand: Hand::Main, slot: 0 }; 54];
        assert_eq!(locked(&held, Some(4)), Some(54 + 27 + 4));
        let off = [MenuSlotPlace::HeldItem { hand: Hand::Off, slot: 0 }; 54];
        assert_eq!(locked(&off, Some(4)), None);
    }
}
