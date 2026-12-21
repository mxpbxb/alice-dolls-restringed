//! Kappa Tech's PE Generator in Nitori's slots. Filled once with point items from her own
//! inventory, it then makes its own Point Energy for ever: it waits a while after she last flew,
//! then fills a point at a time. While it holds any, her flight costs no power, but a point for
//! every 20 seconds aloft.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use mod_api::Tag;

use crate::stacks::{DollStack, StackData};

/// The three kinds: (item, most PE, seconds idle before it fills, seconds a point).
pub(crate) const KINDS: [(&str, u32, u32, u32); 3] = [
    ("kappa_tech:pe_generator_recharge", 6, 3, 2),
    ("kappa_tech:pe_generator_balanced", 10, 5, 4),
    ("kappa_tech:pe_generator_capacity", 16, 10, 6),
];
/// Ticks of flight a point pays for.
pub(crate) const FLIGHT_TICKS: u32 = 400;
/// What fills it before it first works: each one point.
const POINT_ITEMS: [&str; 4] = ["thkaguyamod:point_item", "arcadiandream:point_item", "thkaguyamod:max_doll_point", "arcadiandream:max_point_item"];

const PE_KEY: &str = "kappa_pe";
const PRIMED_KEY: &str = "kappa_pe_primed";

pub(crate) fn kind(item: &str) -> Option<(u32, u32, u32)> {
    KINDS.iter().find(|k| k.0 == item).map(|k| (k.1, k.2, k.3))
}

/// What a generator stack holds, and whether it has been filled once.
pub(crate) fn read(stack: &DollStack) -> (u32, bool) {
    let data = stack.extra.as_ref().and_then(|e| e.opaque_components.get(&"minecraft:custom_data".into()));
    let int = |key: &str| match data.and_then(|d| d.get(key)) {
        Some(Tag::Int(v)) => u32::try_from(*v).unwrap_or(0),
        Some(Tag::Byte(v)) => u32::try_from(*v).unwrap_or(0),
        _ => 0,
    };
    (int(PE_KEY), int(PRIMED_KEY) != 0)
}

pub(crate) fn write(stack: &mut DollStack, pe: u32, primed: bool) {
    let extra = stack.extra.get_or_insert_with(|| Box::new(StackData::default()));
    let mut data = match extra.opaque_components.get(&"minecraft:custom_data".into()) {
        Some(Tag::Compound(c)) => c.clone(),
        _ => Default::default(),
    };
    data.insert(PE_KEY.into(), Tag::Int(pe as i32));
    data.insert(PRIMED_KEY.into(), Tag::Byte(i8::from(primed)));
    extra.opaque_components.insert("minecraft:custom_data".into(), Tag::Compound(data));
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pe {
    pub pe: u32,
    pub max: u32,
    /// Seconds since she last flew on it, and toward the next point.
    idle: u32,
    filling: u32,
    /// Ticks flown on the point being spent.
    flown: u32,
}

static PE: LazyLock<Mutex<HashMap<u32, Pe>>> = LazyLock::new(Default::default);

pub(crate) fn of(id: u32) -> Option<Pe> {
    PE.lock().ok()?.get(&id).copied()
}

/// A tick of flight for Nitori `id`: whether her generator paid for it.
pub(crate) fn fly(id: u32) -> bool {
    let Ok(mut all) = PE.lock() else { return false };
    let Some(p) = all.get_mut(&id).filter(|p| p.pe > 0) else { return false };
    p.idle = 0;
    p.filling = 0;
    p.flown += 1;
    if p.flown >= FLIGHT_TICKS {
        p.flown = 0;
        p.pe -= 1;
    }
    true
}

/// Every `seconds`, from her charge: her generator (in `baubles`) fills from point items in
/// `items` until full once, then makes its own. Whether a slot changed.
pub(crate) fn step(id: u32, baubles: &mut [Option<DollStack>], items: &mut [Option<DollStack>], seconds: u32) -> bool {
    let Some(slot) = baubles.iter().position(|s| s.as_ref().is_some_and(|s| kind(&s.item).is_some())) else {
        PE.lock().ok().map(|mut p| p.remove(&id));
        return false;
    };
    let Some(stack) = baubles[slot].as_mut() else { return false };
    let Some((max, wait, every)) = kind(&stack.item) else { return false };
    let (stored, mut primed) = read(stack);
    let Ok(mut all) = PE.lock() else { return false };
    let p = all.entry(id).or_insert(Pe { pe: stored.min(max), max, ..Pe::default() });
    p.max = max;
    p.pe = p.pe.min(max);
    let mut changed = false;
    if !primed {
        // Unfilled: a point item from her inventory each time, until it is full.
        if let Some(points) = items.iter_mut().find(|s| s.as_ref().is_some_and(|s| POINT_ITEMS.contains(&s.item.as_str()))) {
            if let Some(s) = points.as_mut() {
                s.count -= 1;
                if s.count == 0 {
                    *points = None;
                }
            }
            p.pe += 1;
            changed = true;
        }
        if p.pe >= max {
            primed = true;
        }
    } else {
        p.idle += seconds;
        if p.idle >= wait && p.pe < max {
            p.filling += seconds;
            while p.filling >= every && p.pe < max {
                p.filling -= every;
                p.pe += 1;
            }
        }
    }
    if read(stack) != (p.pe, primed) {
        write(stack, p.pe, primed);
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_fills_from_points_then_makes_its_own() {
        let mut baubles = vec![None, Some(DollStack::new(KINDS[0].0, 1))];
        let mut items = vec![Some(DollStack::new("thkaguyamod:point_item", 10))];
        for _ in 0..6 {
            step(7, &mut baubles, &mut items, 2);
        }
        assert_eq!(items[0].as_ref().map(|s| s.count), Some(4));
        assert_eq!(read(baubles[1].as_ref().unwrap()), (6, true));
        for _ in 0..FLIGHT_TICKS * 6 {
            assert!(fly(7));
        }
        assert!(!fly(7), "empty: she pays in FE again");
        step(7, &mut baubles, &mut items, 2);
        assert_eq!(of(7).map(|p| p.pe), Some(0), "it waits before it fills");
        step(7, &mut baubles, &mut items, 2);
        assert_eq!(of(7).map(|p| p.pe), Some(1));
        assert_eq!(items[0].as_ref().map(|s| s.count), Some(4), "no more points once it is filled");
    }
}
