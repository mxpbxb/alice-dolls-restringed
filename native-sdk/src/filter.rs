//! A doll's void filter, on a screen of its own from her menu: up to 18 items, each with a number.
//! On a blacklist she voids the items on it: all of one set to 1, and past the number of one set to
//! 2 or more. On a whitelist she keeps only the items on it (one set to 2 or more, up to that
//! number) and voids the rest. Put an item there from your cursor (its count is the number, and
//! it stays on your cursor); click a set one for one more, right-click for one less, shift-click
//! to clear it. An empty list voids nothing.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use mod_api::{Holder, ItemPlace, ServerHost, Tag, Text};

use crate::doll_menu;
use crate::stacks::{DollStack as ItemStack, StackData};
use crate::{DOLL, DollData, Mod, goals};

/// How many items a filter holds.
pub(crate) const CELLS: usize = 18;
const MODE: usize = 18;
const HELP: usize = 22;
const BACK: usize = 26;
/// The most a filter's number goes to.
const MOST: u32 = 64;

/// The end of the filter screen's title, by which the client knows it.
pub const TITLE_END: &str = " - Void filter";

/// Who has which doll's filter open: player -> (window, doll).
static OPEN: LazyLock<Mutex<HashMap<u128, (i32, u32)>>> = LazyLock::new(Default::default);

pub(crate) fn open_of(player: u128) -> Option<(i32, u32)> {
    OPEN.lock().ok()?.get(&player).copied()
}

pub(crate) fn closed(player: u128, window: i32) {
    let Ok(mut open) = OPEN.lock() else { return };
    if let Some((w, doll)) = open.get(&player).copied()
        && w == window
    {
        open.remove(&player);
        if !open.values().any(|(_, d)| *d == doll) {
            doll_menu::forget_buttons(doll);
        }
    }
}

/// How many of `item` a doll keeps by its filter: None, all of it.
pub(crate) fn keep_of(filter: &[Option<ItemStack>], whitelist: bool, item: &str) -> Option<u32> {
    let n = filter.iter().flatten().find(|s| s.item == item).map(|s| s.count);
    match (whitelist, n) {
        (false, None) => None,
        (false, Some(n)) => Some(if n <= 1 { 0 } else { n }),
        (true, None) => Some(0),
        (true, Some(n)) => (n > 1).then_some(n),
    }
}

/// What `items` holds past its filter, voided, in the slots `plain` allows: whether anything was.
pub(crate) fn void_over(
    items: &mut [Option<ItemStack>],
    plain: impl Fn(usize, &str) -> bool,
    filter: &[Option<ItemStack>],
    whitelist: bool,
) -> bool {
    if filter.iter().all(Option::is_none) {
        return false;
    }
    let mut kept: HashMap<String, u32> = HashMap::new();
    let mut changed = false;
    for (i, slot) in items.iter_mut().enumerate() {
        let Some(stack) = slot.as_ref() else { continue };
        if !plain(i, &stack.item) {
            continue;
        }
        let Some(keep) = keep_of(filter, whitelist, &stack.item) else { continue };
        let have = kept.entry(stack.item.clone()).or_default();
        let room = keep.saturating_sub(*have);
        if stack.count <= room {
            *have += stack.count;
            continue;
        }
        *have += room;
        changed = true;
        if room == 0 {
            *slot = None;
        } else if let Some(s) = slot.as_mut() {
            s.count = room;
        }
    }
    changed
}

fn named(item: &str, text: &str) -> Option<ItemStack> {
    let mut s = ItemStack::new(item, 1);
    s.extra = Some(Box::new(StackData { custom_name: Some(Tag::String(text.into())), ..StackData::default() }));
    Some(s)
}

fn cells(data: &DollData) -> Vec<Option<ItemStack>> {
    let mut row = vec![named("minecraft:gray_stained_glass_pane", " "); 27];
    for i in 0..CELLS {
        row[i] = data.filter.get(i).cloned().flatten().map(|mut s| {
            let n = s.count;
            let text = match (data.whitelist, n) {
                (false, 0..=1) => "Voids all of it".to_owned(),
                (false, n) => format!("Keeps {n}, voids the rest"),
                (true, 0..=1) => "Keeps all of it".to_owned(),
                (true, n) => format!("Keeps {n}, voids the rest"),
            };
            s.extra = Some(Box::new(StackData { custom_name: Some(Tag::String(text.as_str().into())), ..StackData::default() }));
            s
        });
    }
    row[MODE] = if data.whitelist {
        named("minecraft:white_wool", "Whitelist: keeps only these, voids the rest (click: blacklist)")
    } else {
        named("minecraft:black_wool", "Blacklist: voids these, keeps the rest (click: whitelist)")
    };
    row[HELP] = named(
        "minecraft:paper",
        "Put an item here from your cursor: its count is the number. Click: one more; right-click: one less; shift-click: clear",
    );
    row[BACK] = named("minecraft:arrow", "Back to her menu");
    row
}

impl Mod {
    pub(crate) fn open_filter(&self, host: &mut dyn ServerHost, player: u128, id: u32) {
        let Ok(data) = DOLL.get(host, Holder::Entity(id)) else { return };
        if !crate::may_open(player, &data) {
            return;
        }
        let name = crate::doll_of(host, id).map_or("Doll", |d| d.name);
        doll_menu::set_buttons(id, cells(&data));
        let title = Text::literal(format!("{name}{TITLE_END}"));
        let Some(window) = doll_menu::open_filter(host, player, id, title) else { return };
        OPEN.lock().ok().map(|mut o| o.insert(player, (window, id)));
    }

    pub(crate) fn filter_clicked(&self, host: &mut dyn ServerHost, player: u128, window: i32, id: u32, slot: usize, shift: bool, right: bool) {
        let holder = Holder::Entity(id);
        if host.entity(id).is_none() || !DOLL.has(host, holder).unwrap_or(false) {
            OPEN.lock().ok().map(|mut o| o.remove(&player));
            host.close_menu(player);
            return;
        }
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        if !crate::may_open(player, &data) {
            return;
        }
        data.filter.resize(CELLS, None);
        match slot {
            i if i < CELLS => {
                let cursor = host
                    .player(player)
                    .and_then(|p| p.container_menu(host))
                    .map(|menu| ItemPlace::PlayerCursor { menu });
                let held = cursor.as_ref().and_then(|c| {
                    let res = c.resource(host)?;
                    let mut s = ItemStack::from_game(host, res.as_stack())?;
                    s.count = c.amount(host).clamp(1, MOST);
                    s.extra = None;
                    Some(s)
                });
                if let Some(held) = held {
                    for (j, other) in data.filter.iter_mut().enumerate() {
                        if j != i && other.as_ref().is_some_and(|o| o.item == held.item) {
                            *other = None;
                        }
                    }
                    data.filter[i] = Some(held);
                } else if let Some(set) = data.filter[i].as_mut() {
                    if shift {
                        data.filter[i] = None;
                    } else if right {
                        if set.count <= 1 {
                            data.filter[i] = None;
                        } else {
                            set.count -= 1;
                        }
                    } else {
                        set.count = (set.count + 1).min(MOST);
                    }
                } else {
                    return;
                }
            }
            MODE => data.whitelist = !data.whitelist,
            BACK => {
                OPEN.lock().ok().map(|mut o| o.remove(&player));
                self.open_panel(host, player, id);
                return;
            }
            _ => return,
        }
        doll_menu::set_buttons(id, cells(&data));
        let _ = crate::worn::save(host, holder, data);
        doll_menu::refresh_filter(host, player, id, window);
    }

    /// Once a second: what doll `id` carries past its filter, voided.
    pub(crate) fn void_filtered(&self, host: &mut dyn ServerHost, id: u32, data: &mut DollData) {
        if goals::chest_open() == Some(id) || data.filter.iter().all(Option::is_none) {
            return;
        }
        if crate::doll_of(host, id).is_none_or(|d| d.name == goals::JOON) {
            return;
        }
        let mut items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        let n = items.len();
        let plain = |i: usize, item: &str| doll_menu::plain_slot(n, i) && !crate::kept_slot(n, i, item) && crate::doll_for_item(item).is_none();
        if !void_over(&mut items, plain, &data.filter.clone(), data.whitelist) {
            return;
        }
        goals::put_inventory(id, items.clone());
        data.items = items;
        if let Some(doll) = crate::doll_of(host, id) {
            crate::remember(id, doll, data);
        }
        let _ = DOLL.set(host, Holder::Entity(id), data.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(item: &str, n: u32) -> Option<ItemStack> {
        Some(ItemStack::new(item, n))
    }

    #[test]
    fn a_blacklist_set_to_one_voids_all_and_to_two_keeps_two() {
        let filter = vec![s("minecraft:dirt", 1), s("minecraft:cobblestone", 2)];
        let mut items = vec![s("minecraft:dirt", 30), s("minecraft:cobblestone", 1), s("minecraft:cobblestone", 5), s("minecraft:diamond", 3)];
        assert!(void_over(&mut items, |_, _| true, &filter, false));
        assert_eq!(items, vec![None, s("minecraft:cobblestone", 1), s("minecraft:cobblestone", 1), s("minecraft:diamond", 3)]);
    }

    #[test]
    fn a_whitelist_keeps_only_its_items() {
        let filter = vec![s("minecraft:diamond", 1), s("minecraft:coal", 10)];
        let mut items = vec![s("minecraft:dirt", 30), s("minecraft:diamond", 64), s("minecraft:coal", 64)];
        assert!(void_over(&mut items, |_, _| true, &filter, true));
        assert_eq!(items, vec![None, s("minecraft:diamond", 64), s("minecraft:coal", 10)]);
    }

    #[test]
    fn an_empty_filter_voids_nothing_and_kept_slots_are_left() {
        let mut items = vec![s("minecraft:dirt", 30)];
        assert!(!void_over(&mut items, |_, _| true, &[None, None], true));
        let filter = vec![s("minecraft:dirt", 1)];
        assert!(!void_over(&mut items, |_, _| false, &filter, false));
        assert_eq!(items, vec![s("minecraft:dirt", 30)]);
    }
}
