//! The Satori Doll: she reads the land and minds.
//!
//! Her item used on nothing opens her screen (`satori_ui`), as does the open-back key while she rides
//! her owner's head or is worn on their back. From it she looks for a structure (no farther than
//! `STRUCTURE_REACH`) or a biome (as far as `BIOME_REACH`), a little each tick, and gives up rather
//! than make the server lag. On her owner's head she also tells where another player is (unless
//! their third eye is closed), and, when they punch a block crouching, who placed it and who last
//! opened it and took from it. On their back she shows them who is near (on their screen alone,
//! `satori_ui::outline`).

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mod_api::{BiomeSearch, Compound, ServerHost, StructureSearch, Tag, Text};

use crate::net::{self, SatoriAct, SatoriView};
use crate::players::DollPlayerAccess;
use crate::{goals, known, worn};

pub(crate) const ITEM: &str = "alice_dolls:satori_doll";
/// Koishi's: a player wearing it can't be read.
const CLOSED_EYE: &str = "thkaguyamod:closed_third_eye";

/// The farthest a structure she finds may be, in blocks.
pub(crate) const STRUCTURE_REACH: i32 = 320;
/// The placement-cell rings she searches for a structure, one search a tick, wider each time.
const RINGS: [i32; 10] = [0, 1, 2, 3, 4, 6, 8, 12, 16, 20];
/// The farthest she looks for a biome, in blocks.
pub(crate) const BIOME_REACH: i32 = 8192;
/// A biome search is a square of tiles round her owner, each this far from its middle to its side.
const TILE: i32 = 512;
const BIOME_STEP: i32 = 32;
const BIOME_HEIGHT_STEP: i32 = 64;
/// How long her biome search may take of one tick.
const BUDGET: Duration = Duration::from_millis(8);
/// One search taking this long: she stops.
const TOO_SLOW: Duration = Duration::from_millis(50);
/// The server's ticks taking this long on average, in milliseconds: she stops (or doesn't start).
const LAGGING_MS: f64 = 45.0;
const NAME: &str = "Satori Doll";

#[derive(Debug)]
enum Job {
    Structure { id: String, dim: String, origin: [i32; 3], ring: usize },
    Biome { id: String, dim: String, origin: [i32; 3], ring: i32, tile: usize, best: Option<([i32; 3], i64)> },
}

#[derive(Default)]
struct State {
    jobs: HashMap<u128, Job>,
    acts: Vec<(u128, SatoriAct)>,
    asked: Vec<u128>,
    opened: Vec<u128>,
    /// Who has her screen up.
    open: HashSet<u128>,
    /// When each player was last told about a block they punched.
    answered: HashMap<u128, Instant>,
    /// Punched blocks CoreProtect Horizon was asked about: who asked, the tag, what Satori herself
    /// knows, and the tick to say that if no answer took the tag.
    looks: Vec<(u128, String, Vec<String>, u64)>,
    /// Who placed each block (by dimension and position), and when (Unix seconds).
    placed: HashMap<(String, [i32; 3]), (String, u64)>,
    /// Who last opened each container, and who last took something out of it.
    opener: HashMap<(String, [i32; 3]), (String, u64)>,
    taker: HashMap<(String, [i32; 3]), (String, u64)>,
    /// A container each player has open: where, and what it held (item id to count).
    looking: HashMap<u128, (String, [i32; 3], HashMap<String, i64>)>,
    loaded: bool,
    changed: bool,
    ticks: u64,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn tell(host: &mut dyn ServerHost, player: u128, text: &str) {
    host.tell(player, Text::literal(format!("{NAME} : {text}")));
}

// ---- Where she is ----

/// A Satori Doll of `player`'s rides their head.
pub(crate) fn on_head(player: u128) -> bool {
    goals::riders().into_iter().any(|id| known(id).is_some_and(|k| k.owner == player && k.doll.name == goals::SATORI))
}

/// All she does, she does from the back as from the head.
fn with_her(player: u128) -> bool {
    on_back(player) || on_head(player)
}

fn on_back(player: u128) -> bool {
    worn::wears(player, goals::SATORI) || crate::summons::sight(player)
}

// ---- From the hooks and packets ----

/// Her item used on nothing: her screen, next tick.
pub(crate) fn used(player: u128) {
    let mut st = state();
    if st.opened.len() < 64 && !st.opened.contains(&player) {
        st.opened.push(player);
    }
}

/// The open-back key: her screen, if she is on their head or back.
pub(crate) fn asked(player: u128) {
    let mut st = state();
    if st.asked.len() < 64 && !st.asked.contains(&player) {
        st.asked.push(player);
    }
}

pub(crate) fn act(player: u128, a: SatoriAct) {
    let mut st = state();
    if st.acts.len() < 256 {
        st.acts.push((player, a));
    }
}

fn send(host: &mut dyn ServerHost, player: u128, view: Option<&SatoriView>) {
    crate::send_doll_packet(host, player, net::SATORI, &net::encode_satori(view));
}

fn registry(host: &dyn ServerHost, registry: &str) -> Vec<String> {
    let mut ids: Vec<String> = host.registry_entries(registry).unwrap_or_default().into_iter().map(|i| i.to_string()).collect();
    ids.sort();
    ids
}

fn open(host: &mut dyn ServerHost, player: u128) {
    let structures = registry(host, "minecraft:worldgen/structure");
    let biomes = registry(host, "minecraft:worldgen/biome");
    let mut players: Vec<(u128, String)> =
        host.server_players().into_iter().filter(|p| p.uuid != player).map(|p| (p.uuid, p.name.clone())).collect();
    players.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    let view = SatoriView { structures, biomes, players, on_head: with_her(player) };
    send(host, player, Some(&view));
    state().open.insert(player);
}

/// The block a point is in.
fn block_at(p: [f64; 3]) -> [i32; 3] {
    [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32]
}

/// A registry id as words: `minecraft:village_plains` is "Village Plains"; another mod's id keeps
/// its mod in brackets.
pub(crate) fn pretty(id: &str) -> String {
    let (ns, path) = id.trim_start_matches('#').split_once(':').unwrap_or(("minecraft", id));
    let words: Vec<String> = path
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
        })
        .collect();
    let name = words.join(" ");
    if ns == "minecraft" { name } else { format!("{name} ({ns})") }
}

/// Which way `to` is from `from`, on the compass (north is -z).
pub(crate) fn direction(from: [i32; 3], to: [i32; 3]) -> &'static str {
    let (dx, dz) = (f64::from(to[0] - from[0]), f64::from(to[2] - from[2]));
    if dx.abs() < 1.0 && dz.abs() < 1.0 {
        return "right here";
    }
    // 0 degrees north, clockwise.
    let deg = (dx.atan2(-dz).to_degrees() + 360.0) % 360.0;
    const WAYS: [&str; 8] = ["north", "north-east", "east", "south-east", "south", "south-west", "west", "north-west"];
    WAYS[(((deg + 22.5) / 45.0) as usize) % 8]
}

fn flat_distance(a: [i32; 3], b: [i32; 3]) -> i64 {
    let (dx, dz) = (i64::from(a[0] - b[0]), i64::from(a[2] - b[2]));
    dx * dx + dz * dz
}

/// How long ago `then` was, in words.
pub(crate) fn ago(then: u64, now: u64) -> String {
    let s = now.saturating_sub(then);
    let (n, unit) = match s {
        0..60 => return "just now".into(),
        60..3600 => (s / 60, "minute"),
        3600..86_400 => (s / 3600, "hour"),
        _ => (s / 86_400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// The server's average tick, in milliseconds, over the ticks it has.
fn average_tick_ms(host: &dyn ServerHost) -> f64 {
    let times: Vec<u64> = host.tick_times().into_iter().filter(|&t| t > 0).collect();
    if times.is_empty() {
        return 0.0;
    }
    times.iter().sum::<u64>() as f64 / times.len() as f64 / 1_000_000.0
}

fn lagging(host: &dyn ServerHost) -> bool {
    average_tick_ms(host) > LAGGING_MS
}

fn where_is(host: &dyn ServerHost, player: u128) -> Option<(String, [i32; 3])> {
    host.server_players().into_iter().find(|p| p.uuid == player).map(|p| (p.dimension.clone(), block_at(p.position)))
}

fn handle(host: &mut dyn ServerHost, player: u128, a: SatoriAct) {
    match a {
        SatoriAct::Close => {
            state().open.remove(&player);
        }
        SatoriAct::Structure(id) | SatoriAct::Biome(id) if id.is_empty() => {}
        SatoriAct::Structure(id) => start(host, player, id, true),
        SatoriAct::Biome(id) => start(host, player, id, false),
        SatoriAct::Player(target) => read_mind(host, player, target),
    }
}

/// A new search, put in `jobs` (it takes the place of the one running).
fn start_into(host: &mut dyn ServerHost, jobs: &mut HashMap<u128, Job>, player: u128, id: String, structure: bool) {
    let Some((dim, origin)) = where_is(host, player) else { return };
    if lagging(host) {
        tell(host, player, "The server is lagging, so I won't look now.");
        return;
    }
    let what = pretty(&id);
    let job = if structure {
        tell(host, player, &format!("Looking for a {what} within {STRUCTURE_REACH} blocks..."));
        Job::Structure { id, dim, origin, ring: 0 }
    } else {
        tell(host, player, &format!("Looking for {what}..."));
        Job::Biome { id, dim, origin, ring: 0, tile: 0, best: None }
    };
    if jobs.insert(player, job).is_some() {
        tell(host, player, "(I stopped my last search.)");
    }
}

fn start(host: &mut dyn ServerHost, player: u128, id: String, structure: bool) {
    let mut jobs = std::mem::take(&mut state().jobs);
    start_into(host, &mut jobs, player, id, structure);
    let mut st = state();
    for (p, j) in jobs {
        st.jobs.insert(p, j);
    }
}

fn read_mind(host: &mut dyn ServerHost, player: u128, target: u128) {
    if !with_her(player) {
        tell(host, player, "Wear me on your back or head and I'll tell you where they are.");
        return;
    }
    let Some(t) = host.server_players().into_iter().find(|p| p.uuid == target) else {
        tell(host, player, "They aren't here any more.");
        return;
    };
    if worn::wears_item(host, target, CLOSED_EYE) {
        tell(host, player, &format!("I can't read {}'s mind: their third eye is closed.", t.name));
        return;
    }
    let [x, y, z] = block_at(t.position);
    let mut text = format!("{} is at {x}, {y}, {z} in {}", t.name, pretty(&t.dimension));
    if let Some((dim, from)) = where_is(host, player)
        && dim == t.dimension
    {
        let d = (flat_distance(from, [x, y, z]) as f64).sqrt().round();
        text += &format!(", {d} blocks {}", direction(from, [x, y, z]));
    }
    tell(host, player, &format!("{text}."));
}

// ---- The searches ----

/// The tiles of ring `k` round the middle one, as steps of a tile across.
fn ring_tiles(k: i32) -> Vec<(i32, i32)> {
    if k == 0 {
        return vec![(0, 0)];
    }
    let mut out = Vec::with_capacity(8 * k as usize);
    for i in -k..=k {
        out.push((i, -k));
        out.push((i, k));
    }
    for j in -k + 1..k {
        out.push((-k, j));
        out.push((k, j));
    }
    out
}

/// What a job has come to.
enum Step {
    Going,
    Done(String),
}

fn found_biome(what: &str, origin: [i32; 3], pos: [i32; 3], d: i64) -> String {
    let [x, y, z] = pos;
    format!("The nearest {what} is at {x}, {y}, {z}: {} blocks {}.", (d as f64).sqrt().round(), direction(origin, pos))
}

fn step(host: &mut dyn ServerHost, job: &mut Job) -> Step {
    match job {
        Job::Structure { id, dim, origin, ring } => {
            let Some(level) = host.level(dim) else { return Step::Done("I can't see that world.".into()) };
            let what = pretty(id);
            let started = Instant::now();
            let found = level.find_nearest_structure(&*host, id, StructureSearch::new(*origin, RINGS[*ring]));
            let took = started.elapsed();
            if let Some(f) = found {
                let d = (flat_distance(*origin, f.position) as f64).sqrt();
                if d > f64::from(STRUCTURE_REACH) {
                    return Step::Done(format!("There's no {what} within {STRUCTURE_REACH} blocks."));
                }
                let [x, _, z] = f.position;
                return Step::Done(format!(
                    "The nearest {what} is at {x}, {z}: {} blocks {}.",
                    d.round(),
                    direction(*origin, f.position)
                ));
            }
            if took > TOO_SLOW {
                return Step::Done(format!("Looking for a {what} was making the server lag, so I stopped."));
            }
            *ring += 1;
            if *ring >= RINGS.len() {
                return Step::Done(format!("There's no {what} within {STRUCTURE_REACH} blocks."));
            }
            Step::Going
        }
        Job::Biome { id, dim, origin, ring, tile, best } => {
            let Some(level) = host.level(dim) else { return Step::Done("I can't see that world.".into()) };
            let what = pretty(id);
            let started = Instant::now();
            while started.elapsed() < BUDGET {
                let tiles = ring_tiles(*ring);
                if let Some(&(i, j)) = tiles.get(*tile) {
                    let middle = [origin[0] + 2 * TILE * i, origin[1], origin[2] + 2 * TILE * j];
                    let one = Instant::now();
                    let found = level.find_closest_biome(&*host, id, BiomeSearch::new(middle, TILE, BIOME_STEP, BIOME_HEIGHT_STEP));
                    if one.elapsed() > TOO_SLOW {
                        return Step::Done(format!("Looking for {what} was making the server lag, so I stopped."));
                    }
                    if let Some(f) = found {
                        let d = flat_distance(*origin, f.position);
                        if best.is_none_or(|(_, b)| d < b) {
                            *best = Some((f.position, d));
                        }
                    }
                    *tile += 1;
                    continue;
                }
                // A ring done: the next can hold nothing nearer than its inner edge.
                let inner = i64::from((2 * *ring + 1) * TILE);
                if let Some((pos, d)) = *best
                    && d <= inner * inner
                {
                    return Step::Done(found_biome(&what, *origin, pos, d));
                }
                *ring += 1;
                *tile = 0;
                if (2 * *ring - 1) * TILE > BIOME_REACH {
                    return Step::Done(match *best {
                        Some((pos, d)) => found_biome(&what, *origin, pos, d),
                        None => format!("There's no {what} within {BIOME_REACH} blocks."),
                    });
                }
            }
            Step::Going
        }
    }
}

pub(crate) fn server_tick(host: &mut dyn ServerHost) {
    answer_looks(host);
    let (acts, asked, opened, mut jobs) = {
        let mut st = state();
        st.ticks += 1;
        if !st.loaded
            && let Some(dir) = host.world_dir()
        {
            load(&mut st, &dir);
        }
        if st.changed
            && st.ticks % 6000 == 0
            && let Some(dir) = host.world_dir()
        {
            save(&mut st, &dir);
        }
        (std::mem::take(&mut st.acts), std::mem::take(&mut st.asked), std::mem::take(&mut st.opened), std::mem::take(&mut st.jobs))
    };
    for player in opened {
        open(host, player);
    }
    for player in asked {
        if with_her(player) {
            open(host, player);
        }
    }
    for (player, a) in acts {
        match a {
            SatoriAct::Structure(id) if !id.is_empty() => start_into(host, &mut jobs, player, id, true),
            SatoriAct::Biome(id) if !id.is_empty() => start_into(host, &mut jobs, player, id, false),
            a => handle(host, player, a),
        }
    }
    if !jobs.is_empty() {
        if lagging(host) {
            for (player, _) in jobs.drain() {
                tell(host, player, "The server is lagging, so I stopped looking.");
            }
        } else {
            let mut done = Vec::new();
            for (player, job) in jobs.iter_mut() {
                if host.player(*player).is_none() {
                    done.push((*player, None));
                    continue;
                }
                if let Step::Done(text) = step(host, job) {
                    done.push((*player, Some(text)));
                }
            }
            for (player, text) in done {
                jobs.remove(&player);
                if let Some(text) = text {
                    tell(host, player, &text);
                }
            }
        }
    }
    let mut st = state();
    for (player, job) in jobs {
        st.jobs.entry(player).or_insert(job);
    }
}

// ---- What she remembers of blocks ----

/// Blocks a player placed.
pub(crate) fn placed(dim: &str, positions: &[[i32; 3]], name: &str) {
    let mut st = state();
    let t = now();
    for &pos in positions {
        st.placed.insert((dim.to_owned(), pos), (name.to_owned(), t));
    }
    st.changed = true;
}

/// A block broken: whoever placed it, and who opened it, are forgotten.
pub(crate) fn broken(dim: &str, pos: [i32; 3]) {
    let mut st = state();
    let key = (dim.to_owned(), pos);
    let had = st.placed.remove(&key).is_some() | st.opener.remove(&key).is_some() | st.taker.remove(&key).is_some();
    st.changed |= had;
}

fn tag_str(t: Option<&Tag>) -> Option<String> {
    match t? {
        Tag::String(s) => Some(s.to_string_lossy()),
        _ => None,
    }
}

fn tag_int(t: Option<&Tag>) -> Option<i64> {
    Some(match t? {
        Tag::Byte(v) => i64::from(*v),
        Tag::Short(v) => i64::from(*v),
        Tag::Int(v) => i64::from(*v),
        Tag::Long(v) => *v,
        _ => return None,
    })
}

/// What a container's data holds: each item and how many.
pub(crate) fn counts(data: &Compound) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    if let Some(Tag::List(items)) = data.get(&"Items".into()) {
        for item in items {
            let Tag::Compound(item) = item else { continue };
            let Some(id) = tag_str(item.get(&"id".into())) else { continue };
            let n = tag_int(item.get(&"count".into())).or_else(|| tag_int(item.get(&"Count".into()))).unwrap_or(1);
            *out.entry(id).or_insert(0) += n;
        }
    }
    out
}

/// Whether anything was taken: some item fewer than before.
pub(crate) fn took_any(before: &HashMap<String, i64>, after: &HashMap<String, i64>) -> bool {
    before.iter().any(|(id, &n)| after.get(id).copied().unwrap_or(0) < n)
}

fn container(host: &dyn ServerHost, dim: &str, pos: [i32; 3]) -> Option<HashMap<String, i64>> {
    let level = host.level(dim)?;
    let data = host.block_entity(level, pos)?.data(host)?;
    Some(counts(&data))
}

/// Every container a player has opened that Satori remembers: its dimension and block.
pub(crate) fn opened_containers() -> Vec<(String, [i32; 3])> {
    state().opener.keys().cloned().collect()
}

pub(crate) fn container_opened(host: &mut dyn ServerHost, player: u128, name: &str, dim: &str, pos: [i32; 3]) {
    let held = container(host, dim, pos);
    let mut st = state();
    st.opener.insert((dim.to_owned(), pos), (name.to_owned(), now()));
    st.changed = true;
    match held {
        Some(held) => {
            st.looking.insert(player, (dim.to_owned(), pos, held));
        }
        None => {
            st.looking.remove(&player);
        }
    }
}

pub(crate) fn container_closed(host: &mut dyn ServerHost, player: u128, name: &str) {
    let Some((dim, pos, before)) = state().looking.remove(&player) else { return };
    let Some(after) = container(host, &dim, pos) else { return };
    if took_any(&before, &after) {
        let mut st = state();
        st.taker.insert((dim, pos), (name.to_owned(), now()));
        st.changed = true;
    }
}

/// CoreProtect Horizon takes this tag, with the block after it (`x.y.z`), off a player and tells them
/// all it has logged there, as far back as its log goes.
const LOOK_TAG: &str = "coreprotect_horizon.look.";
/// Ticks it has to take the tag before Satori says what she knows herself.
const LOOK_WAIT: u64 = 3;

fn answer_looks(host: &mut dyn ServerHost) {
    let due: Vec<(u128, String, Vec<String>, u64)> = {
        let mut st = state();
        let now = st.ticks;
        let (due, wait) = std::mem::take(&mut st.looks).into_iter().partition(|l| l.3 <= now);
        st.looks = wait;
        due
    };
    for (player, tag, lines, _) in due {
        let Some(p) = host.player(player) else { continue };
        if p.entity().tags(host).unwrap_or_default().contains(&tag) {
            let _ = p.entity().remove_tag(host, &tag);
            for l in lines {
                tell(host, player, &l);
            }
        }
    }
}

/// A block punched: if they crouch with her on their head or back, what CoreProtect Horizon has of it,
/// or without that what she knows herself. True when she answered (the punch goes no further).
pub(crate) fn punched(host: &mut dyn ServerHost, player: u128, dim: &str, pos: [i32; 3], block: &str) -> bool {
    if !with_her(player) {
        return false;
    }
    let key = (dim.to_owned(), pos);
    let t = now();
    let lines = {
        let mut st = state();
        let now_i = Instant::now();
        if st.answered.get(&player).is_some_and(|at| now_i.duration_since(*at) < Duration::from_millis(500)) {
            return true;
        }
        st.answered.insert(player, now_i);
        let what = pretty(block);
        let mut lines = vec![match st.placed.get(&key) {
            Some((who, at)) => format!("{who} placed this {what}, {}.", ago(*at, t)),
            None => format!("I don't know who placed this {what}."),
        }];
        if let Some((who, at)) = st.opener.get(&key) {
            lines.push(format!("{who} opened it last, {}.", ago(*at, t)));
        }
        if let Some((who, at)) = st.taker.get(&key) {
            lines.push(format!("{who} last took something from it, {}.", ago(*at, t)));
        }
        lines
    };
    let tag = format!("{LOOK_TAG}{}.{}.{}", pos[0], pos[1], pos[2]);
    if let Some(p) = host.player(player) {
        let _ = p.entity().add_tag(host, &tag);
        let mut st = state();
        let at = st.ticks + LOOK_WAIT;
        st.looks.push((player, tag, lines, at));
    }
    true
}

// ---- Saved in the world ----

fn file(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join("alice_dolls").join("satori.txt")
}

/// Lines `P|O|T <tab> dim <tab> x <tab> y <tab> z <tab> name <tab> time`.
fn load(st: &mut State, dir: &std::path::Path) {
    st.loaded = true;
    let Ok(text) = std::fs::read_to_string(file(dir)) else { return };
    read_into(st, &text);
}

fn read_into(st: &mut State, text: &str) {
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [kind, dim, x, y, z, name, at] = f[..] else { continue };
        let (Ok(x), Ok(y), Ok(z), Ok(at)) = (x.parse(), y.parse(), z.parse(), at.parse()) else { continue };
        let (key, value) = ((dim.to_owned(), [x, y, z]), (name.to_owned(), at));
        match kind {
            "P" => st.placed.insert(key, value),
            "O" => st.opener.insert(key, value),
            "T" => st.taker.insert(key, value),
            _ => None,
        };
    }
}

fn write_out(st: &State) -> String {
    let mut out = String::new();
    for (kind, map) in [("P", &st.placed), ("O", &st.opener), ("T", &st.taker)] {
        for ((dim, [x, y, z]), (name, at)) in map {
            out += &format!("{kind}\t{dim}\t{x}\t{y}\t{z}\t{name}\t{at}\n");
        }
    }
    out
}

fn save(st: &mut State, dir: &std::path::Path) {
    let path = file(dir);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, write_out(st)).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
        st.changed = false;
    }
}

pub(crate) fn server_stopping(host: &mut dyn ServerHost) {
    let mut st = state();
    if st.changed
        && let Some(dir) = host.world_dir()
    {
        save(&mut st, &dir);
    }
}

pub(crate) fn server_stopped() {
    *state() = State::default();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_ways_and_times_read_well() {
        assert_eq!(pretty("minecraft:village_plains"), "Village Plains");
        assert_eq!(pretty("lunatic:youkai_mountain"), "Youkai Mountain (lunatic)");
        assert_eq!(direction([0, 0, 0], [0, 0, -50]), "north");
        assert_eq!(direction([0, 0, 0], [50, 0, 50]), "south-east");
        assert_eq!(direction([0, 0, 0], [-50, 0, 0]), "west");
        assert_eq!(ago(100, 110), "just now");
        assert_eq!(ago(0, 3 * 3600), "3 hours ago");
        assert_eq!(ago(0, 86_400), "1 day ago");
    }

    #[test]
    fn biome_rings_cover_each_tile_once() {
        let mut seen = HashSet::new();
        for k in 0..4 {
            for t in ring_tiles(k) {
                assert!(seen.insert(t), "{t:?}");
                assert_eq!(t.0.abs().max(t.1.abs()), k);
            }
        }
        assert_eq!(seen.len(), 49);
    }

    #[test]
    fn taking_is_fewer_of_something() {
        let a: HashMap<String, i64> = [("minecraft:diamond".into(), 3)].into();
        let b: HashMap<String, i64> = [("minecraft:diamond".into(), 2), ("minecraft:dirt".into(), 9)].into();
        assert!(took_any(&a, &b));
        assert!(!took_any(&b, &[("minecraft:diamond".into(), 2), ("minecraft:dirt".into(), 10)].into()));
    }

    #[test]
    fn records_save_and_load() {
        let mut st = State::default();
        st.placed.insert(("minecraft:overworld".into(), [1, -2, 3]), ("Reimu".into(), 42));
        st.taker.insert(("minecraft:the_nether".into(), [0, 64, 0]), ("Marisa".into(), 7));
        let mut back = State::default();
        read_into(&mut back, &write_out(&st));
        assert_eq!(back.placed, st.placed);
        assert_eq!(back.taker, st.taker);
    }
}
