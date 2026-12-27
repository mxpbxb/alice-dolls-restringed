//! Nitori builds her owner's Horizonmatica placements. Horizonmatica is a client mod: what is
//! placed where lives in its files on the owner's computer. So the server tells the owner's
//! client where each of their Nitoris is; the client reads the placement round her, finds the
//! blocks not built yet, and sends them back; her goal builds them from her row, for power from
//! the battery in her battery slot.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use mod_api::{ClientHost, HostBlockStates, HostTransaction, ServerHost};

use crate::horizonmatica::{self, Mirror, Placement, Rotation};
use crate::net;
use crate::stacks::DollStack;

/// How far from her a block of her list may be (the server drops the rest).
pub(crate) const JOB_RANGE: f64 = 64.0;
/// How far round a placement's box she still counts as at it.
const NEAR_BOX: i32 = 3;

// ---------------------------------------------------------------- server

/// Blocks to build that clients sent: (player, doll, blocks).
static INCOMING: Mutex<Vec<(u128, u32, Vec<([i32; 3], String)>)>> = Mutex::new(Vec::new());

pub(crate) fn receive_jobs(player: u128, id: u32, jobs: Vec<([i32; 3], String)>) {
    if let Ok(mut q) = INCOMING.lock()
        && q.len() < 64
    {
        q.push((player, id, jobs));
    }
}

pub(crate) fn take_jobs() -> Vec<(u128, u32, Vec<([i32; 3], String)>)> {
    INCOMING.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

/// `take` FE out of `battery` and `give` FE into it: what it holds then, its most, and the battery.
pub(crate) fn settle(host: &mut dyn ServerHost, battery: &DollStack, take: u32, give: u32) -> Option<(u32, u32, Option<DollStack>)> {
    let stack = battery.to_game(host)?;
    let (fe, cap, back) = host
        .transaction(|host, tx| {
            let place = host.scratch_stack(tx, stack).ok().flatten().ok_or(())?;
            let energy = place.capability(host, &mod_api::ITEM_ENERGY).ok_or(())?;
            if take > 0 {
                energy.extract(host, tx, take);
            }
            if give > 0 {
                energy.insert(host, tx, give);
            }
            let (fe, cap) = (energy.amount(host), energy.capacity(host));
            drop(energy);
            let back = host.scratch_take(tx, &place);
            Ok::<_, ()>((fe, cap, back))
        })
        .ok()?;
    Some((fe, cap, back.and_then(|s| DollStack::from_game(host, &s))))
}

/// Battery items that held no power, told to their owner once per doll and item.
static WARNED: LazyLock<Mutex<HashMap<u32, String>>> = LazyLock::new(Default::default);

pub(crate) fn warn_once(id: u32, item: &str) -> bool {
    WARNED.lock().is_ok_and(|mut w| w.insert(id, item.to_owned()).as_deref() != Some(item))
}

// ---------------------------------------------------------------- client

/// The owner's Nitoris the server told this client of: (doll, dimension, where she is).
static AT: Mutex<Vec<(u32, String, [f64; 3])>> = Mutex::new(Vec::new());

pub(crate) fn receive_at(data: &[u8]) {
    if let Some(at) = net::decode_nitori_at(data)
        && let Ok(mut q) = AT.lock()
        && q.len() < 32
    {
        q.push(at);
    }
}

/// Placements read from their schematics: by the line of Horizonmatica's file that places them,
/// with the schematic file's time (a changed file is read again).
static PLACED: LazyLock<Mutex<HashMap<String, (Option<std::time::SystemTime>, Option<std::sync::Arc<Placement>>)>>> =
    LazyLock::new(Default::default);

/// Horizonmatica's key for the world played and its dimension (its `store::world_key`).
fn world_key(host: &dyn ClientHost) -> Option<String> {
    let server = host.client_session().client_server();
    let world = match server {
        Some(s) if !s.integrated_local => format!("server_{}", s.address.unwrap_or_default()),
        Some(s) => format!("world_{}", s.save_folder.unwrap_or_default()),
        None => "world_".to_string(),
    };
    let dim = match host.camera().map(|c| c.dimension).as_deref() {
        Some("minecraft:overworld") | None => "Overworld".to_string(),
        Some("minecraft:the_nether") => "Nether".to_string(),
        Some("minecraft:the_end") => "End".to_string(),
        Some(other) => other.to_string(),
    };
    let key = format!("placed.{world}.{dim}");
    Some(key.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).collect())
}

/// What Horizonmatica keeps under `key`: in its data folder, or where versions before 0.4.0 kept it.
fn read_value(dir: &std::path::Path, key: &str) -> Option<String> {
    let file: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c.to_ascii_lowercase() } else { '_' })
        .collect();
    std::fs::read_to_string(dir.join("horizon-mod-data").join("horizonmatica").join(file))
        .or_else(|_| std::fs::read_to_string(dir.join("horizon-mods").join(".horizon-mod-data").join("horizonmatica").join(key)))
        .ok()
}

/// A world's placements (Horizonmatica's `v2` lines): file, origin, rotation, mirror.
fn parse_world(text: &str) -> Vec<(String, [i32; 3], Rotation, Mirror)> {
    let mut lines = text.lines();
    if lines.next() != Some("v2") {
        return Vec::new();
    }
    lines.next();
    lines
        .filter_map(|line| {
            let parts: Vec<&str> = line.splitn(7, '|').collect();
            if parts.len() != 7 || parts[6].is_empty() {
                return None;
            }
            let n = |i: usize| parts[i].parse::<i32>().ok();
            Some((
                parts[6].to_string(),
                [n(0)?, n(1)?, n(2)?],
                Rotation::parse(parts[3]).unwrap_or_default(),
                Mirror::parse(parts[4]).unwrap_or_default(),
            ))
        })
        .collect()
}

fn placement(dir: &std::path::Path, line: (String, [i32; 3], Rotation, Mirror)) -> Option<std::sync::Arc<Placement>> {
    let (file, origin, rotation, mirror) = line;
    let key = format!("{file}|{origin:?}|{rotation:?}|{mirror:?}");
    let path: PathBuf = dir.join("schematics").join(&file);
    let time = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let mut placed = PLACED.lock().ok()?;
    if let Some((t, p)) = placed.get(&key)
        && *t == time
    {
        return p.clone();
    }
    let p = std::fs::read(&path)
        .ok()
        .and_then(|bytes| horizonmatica::formats::load(&bytes).ok())
        .and_then(|(schematic, _)| Placement::placed(file, schematic, origin, rotation, mirror).ok())
        .map(std::sync::Arc::new);
    if placed.len() > 32 {
        placed.clear();
    }
    placed.insert(key, (time, p.clone()));
    p
}

/// Each placement's blocks to build, worked out once (the state names were made for every block
/// each time she asked, every two seconds, and that stuttered): where, the state, its name.
type Wanted = std::sync::Arc<Vec<([i32; 3], mod_api::BlockState, String)>>;
static WANTED: LazyLock<Mutex<Vec<(std::sync::Arc<Placement>, Wanted)>>> = LazyLock::new(Default::default);

fn wanted(host: &dyn ClientHost, placed: &std::sync::Arc<Placement>) -> Wanted {
    if let Some(w) = WANTED.lock().ok().and_then(|all| all.iter().find(|(p, _)| std::sync::Arc::ptr_eq(p, placed)).map(|(_, w)| w.clone())) {
        return w;
    }
    let mut ids: HashMap<String, Option<mod_api::BlockState>> = HashMap::new();
    let mut list = Vec::new();
    placed.for_each_block(
        |_| true,
        |w, state| {
            if state.is_air() || state.is_void() {
                return;
            }
            let full = state.to_string_full();
            if let Some(want) = *ids.entry(full.clone()).or_insert_with(|| host.block_state_id(&full)) {
                list.push((w, want, full));
            }
        },
    );
    let list = std::sync::Arc::new(list);
    if let Ok(mut all) = WANTED.lock() {
        if all.len() >= 8 {
            all.remove(0);
        }
        all.push((placed.clone(), list.clone()));
    }
    list
}

/// The blocks of the placement Nitori stands at that aren't built yet, lowest first and nearest
/// her first: those where nothing but air, water or plants stands, as this client sees the world.
fn jobs_at(host: &dyn ClientHost, dimension: &str, at: [f64; 3]) -> Vec<([i32; 3], String)> {
    if host.camera().map(|c| c.dimension).as_deref() != Some(dimension) {
        return Vec::new();
    }
    let Some(level) = host.local_player().and_then(|p| p.level(host)) else { return Vec::new() };
    let Some(key) = world_key(host) else { return Vec::new() };
    let dir = host.instance_dir();
    let Some(text) = read_value(&dir, &key) else { return Vec::new() };
    let feet = at.map(|v| v.floor() as i32);
    let around = |p: &Placement| {
        let (lo, hi) = p.bounds();
        (0..3).all(|i| feet[i] >= lo[i] - NEAR_BOX && feet[i] <= hi[i] + NEAR_BOX)
    };
    let Some(placed) = parse_world(&text).into_iter().filter_map(|line| placement(&dir, line)).find(|p| around(p)) else {
        return Vec::new();
    };
    let d2 = |p: &[i32; 3]| (0..3).map(|i| (f64::from(p[i]) + 0.5 - at[i]).powi(2)).sum::<f64>();
    let mut jobs: Vec<([i32; 3], String)> = Vec::new();
    // Only those within her reach: the server drops the rest.
    for (w, want, full) in wanted(host, &placed).iter().filter(|(w, _, _)| d2(w) <= JOB_RANGE * JOB_RANGE) {
        let Some(have) = level.block_state(host, *w) else { continue };
        if have == *want || !host.block_states().replaceable(have).unwrap_or(false) {
            continue;
        }
        jobs.push((*w, full.clone()));
    }
    jobs.sort_by(|a, b| a.0[1].cmp(&b.0[1]).then(d2(&a.0).total_cmp(&d2(&b.0))));
    jobs.truncate(net::MAX_JOBS);
    jobs
}

/// Each Nitori the server told of: the blocks round her still to build, sent back.
pub(crate) fn client_tick(host: &mut dyn ClientHost) {
    let at: Vec<(u32, String, [f64; 3])> = AT.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    for (id, dimension, pos) in at {
        let jobs = jobs_at(host, &dimension, pos);
        let _ = host.send_payload_to_server(&mod_api::PayloadId(net::NITORI_JOBS.into()), mod_api::PayloadBytes(net::encode_jobs(id, &jobs)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horizonmaticas_placements_are_read_as_it_wrote_them() {
        let text = "v2\n1\n10|64|-5|none|none|1|house.litematic\n0|70|0|cw_90|left_right|3|tower.schem\nbroken|line";
        let lines = parse_world(text);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].0, "house.litematic");
        assert_eq!(lines[0].1, [10, 64, -5]);
        assert_eq!(lines[1].0, "tower.schem");
        assert!(parse_world("house|1|2|3|none|none").is_empty());
    }
}
