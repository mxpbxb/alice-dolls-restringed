//! Kappa Tech's PE Generator in Nitori's slots. Filled once with point items from her own
//! inventory, it then makes its own Point Energy for ever: it waits a while after she last flew,
//! then fills a point at a time. While it holds any, her flight costs no power, but a point for
//! every 20 seconds aloft.
//!
//! Standing on a Doll Charger, she also fills it from the PE the charger keeps (Kappa Tech's): she
//! asks on `kappa_tech:charger_pe`, a compound of ints `want` and `given` kept with her, and Kappa
//! Tech answers in `given` out of the charger's store.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use mod_api::{AttachmentCodec, AttachmentError, AttachmentType, Compound, Holder, ServerHost, Tag};

use crate::stacks::{DollStack, StackData};

/// The kinds: (item, most PE, seconds idle before it fills, seconds a fill, PE a fill). The Max PE
/// Generator is creative's: always full, it never runs down.
pub(crate) const KINDS: [(&str, u32, u32, u32, u32); 4] = [
    ("kappa_tech:pe_generator_recharge", 60, 3, 2, 10),
    ("kappa_tech:pe_generator_balanced", 100, 5, 4, 10),
    ("kappa_tech:pe_generator_capacity", 160, 10, 6, 10),
    (MAX_GENERATOR, 250, 0, 1, 250),
];
pub(crate) const MAX_GENERATOR: &str = "kappa_tech:pe_generator_creative";
/// Ticks of flight a point pays for: a tenth of what it was when generators held a tenth as much.
pub(crate) const FLIGHT_TICKS: u32 = 40;
/// A point item fills an unprimed generator by this much.
const PE_A_POINT: u32 = 10;
/// What fills it before it first works: each one point.
const POINT_ITEMS: [&str; 4] = ["thkaguyamod:point_item", "arcadiandream:point_item", "thkaguyamod:max_doll_point", "arcadiandream:max_point_item"];

const PE_KEY: &str = "kappa_pe";
const PRIMED_KEY: &str = "kappa_pe_primed";

pub(crate) fn kind(item: &str) -> Option<(u32, u32, u32, u32)> {
    KINDS.iter().find(|k| k.0 == item).map(|k| (k.1, k.2, k.3, k.4))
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
    /// The Max PE Generator: flight never takes from it.
    pub endless: bool,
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
    if p.endless {
        return true;
    }
    p.idle = 0;
    p.filling = 0;
    p.flown += 1;
    if p.flown as f32 >= FLIGHT_TICKS as f32 * crate::goals::stretch(id) {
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
    let Some((max, wait, every, per)) = kind(&stack.item) else { return false };
    let (stored, mut primed) = read(stack);
    let Ok(mut all) = PE.lock() else { return false };
    let p = all.entry(id).or_insert(Pe { pe: stored.min(max), max, ..Pe::default() });
    p.max = max;
    p.pe = p.pe.min(max);
    p.endless = stack.item == MAX_GENERATOR;
    let mut changed = false;
    if p.endless {
        p.pe = max;
        primed = true;
    } else if !primed {
        // Unfilled: a point item from her inventory each time, until it is full.
        if let Some(points) = items.iter_mut().find(|s| s.as_ref().is_some_and(|s| POINT_ITEMS.contains(&s.item.as_str()))) {
            if let Some(s) = points.as_mut() {
                s.count -= 1;
                if s.count == 0 {
                    *points = None;
                }
            }
            p.pe = (p.pe + PE_A_POINT).min(max);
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
                p.pe = (p.pe + per).min(max);
            }
        }
    }
    if read(stack) != (p.pe, primed) {
        write(stack, p.pe, primed);
        changed = true;
    }
    changed
}

/// What one ask takes from a charger at most.
pub(crate) const CHARGER_ASK: u32 = 20;

static CHARGER: AttachmentType<(i32, i32)> = AttachmentType {
    namespace: "kappa_tech",
    name: "charger_pe",
    default: || (0, 0),
    codec: Some(AttachmentCodec { encode: encode_ask, decode: decode_ask }),
    copy_on_death: false,
    sync: false,
};

fn encode_ask(a: &(i32, i32)) -> Result<Compound, AttachmentError> {
    Ok([("want".into(), Tag::Int(a.0)), ("given".into(), Tag::Int(a.1))].into())
}

fn decode_ask(data: &Compound) -> Result<(i32, i32), AttachmentError> {
    match (data.get(&"want".into()), data.get(&"given".into())) {
        (Some(Tag::Int(w)), Some(Tag::Int(g))) => Ok((*w, *g)),
        _ => Err(AttachmentError::Decode),
    }
}

/// PE put into her generator from outside: what it took. Filled, it counts as filled once.
pub(crate) fn give(id: u32, baubles: &mut [Option<DollStack>], amount: u32) -> u32 {
    let Some(stack) = baubles.iter_mut().flatten().find(|s| kind(&s.item).is_some()) else { return 0 };
    let Some((max, ..)) = kind(&stack.item) else { return 0 };
    if stack.item == MAX_GENERATOR {
        return 0;
    }
    let (stored, primed) = read(stack);
    let Ok(mut all) = PE.lock() else { return 0 };
    let p = all.entry(id).or_insert(Pe { pe: stored.min(max), max, ..Pe::default() });
    let took = amount.min(max.saturating_sub(p.pe));
    p.pe += took;
    write(stack, p.pe, primed || p.pe >= max);
    took
}

/// The room in her generator, none without one (or with the Max one).
pub(crate) fn room(id: u32, baubles: &[Option<DollStack>]) -> u32 {
    let Some(stack) = baubles.iter().flatten().find(|s| kind(&s.item).is_some()) else { return 0 };
    let Some((max, ..)) = kind(&stack.item) else { return 0 };
    if stack.item == MAX_GENERATOR {
        return 0;
    }
    let pe = of(id).map_or_else(|| read(stack).0, |p| p.pe);
    max.saturating_sub(pe)
}

/// Standing on a Doll Charger (`on_charger`): what Kappa Tech gave goes into her generator, and she
/// asks for more while there is room. Whether a slot changed.
pub(crate) fn from_charger(host: &mut dyn ServerHost, id: u32, baubles: &mut [Option<DollStack>], on_charger: bool) -> bool {
    let holder = Holder::Entity(id);
    let (want, given) = CHARGER.get_existing(host, holder).ok().flatten().unwrap_or((0, 0));
    let mut changed = false;
    if given > 0 {
        changed = give(id, baubles, given as u32) > 0;
    }
    let ask = if on_charger { room(id, baubles).min(CHARGER_ASK) as i32 } else { 0 };
    if given > 0 || ask != want {
        let _ = CHARGER.set(host, holder, (ask, 0));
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
        assert_eq!(read(baubles[1].as_ref().unwrap()), (60, true));
        assert_eq!(FLIGHT_TICKS * 60, 400 * 6, "as long aloft as before: ten times the PE, spent ten times as fast");
        for _ in 0..FLIGHT_TICKS * 60 {
            assert!(fly(7));
        }
        assert!(!fly(7), "empty: she pays in FE again");
        step(7, &mut baubles, &mut items, 2);
        assert_eq!(of(7).map(|p| p.pe), Some(0), "it waits before it fills");
        step(7, &mut baubles, &mut items, 2);
        assert_eq!(of(7).map(|p| p.pe), Some(10));
        assert_eq!(items[0].as_ref().map(|s| s.count), Some(4), "no more points once it is filled");
    }

    #[test]
    fn a_charger_fills_it_and_counts_as_filling_it_once() {
        let mut baubles = vec![Some(DollStack::new(KINDS[1].0, 1))];
        assert_eq!(room(9, &baubles), 100);
        assert_eq!(give(9, &mut baubles, 40), 40);
        assert_eq!(read(baubles[0].as_ref().unwrap()), (40, false));
        assert_eq!(give(9, &mut baubles, 90), 60, "no more than its room");
        assert_eq!(read(baubles[0].as_ref().unwrap()), (100, true));
        assert_eq!(room(9, &baubles), 0);
        let mut max = vec![Some(DollStack::new(MAX_GENERATOR, 1))];
        assert_eq!((room(10, &max), give(10, &mut max, 5)), (0, 0));
    }

    #[test]
    fn the_max_generator_is_always_full() {
        let mut baubles = vec![Some(DollStack::new(MAX_GENERATOR, 1))];
        let mut items = vec![];
        step(8, &mut baubles, &mut items, 2);
        assert_eq!(read(baubles[0].as_ref().unwrap()), (250, true));
        for _ in 0..FLIGHT_TICKS * 300 {
            assert!(fly(8));
        }
        assert_eq!(of(8).map(|p| p.pe), Some(250));
    }
}
