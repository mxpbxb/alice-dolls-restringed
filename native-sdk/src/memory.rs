//! The dolls remembered with the world, so a doll left in a chunk that isn't loaded is still on her
//! owner's lists after a restart, and can still be called back.
//!
//! A remembered doll stands in `KNOWN`, `SEEN` and `TAGS` under an entity id of its own
//! (`FIRST..LAST`, which no entity has) until the doll herself ticks: she is known by her tag, and
//! `claim_tag` forgets the stand-in.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use mod_api::ServerHost;

use crate::{DollData, KNOWN, SEEN, SEEN_FRESH, Seen, TAGS, doll_named, forget, remember, tend};

const FIRST: u32 = 0xE000_0000;
const LAST: u32 = 0xF000_0000;
/// Most dolls remembered.
const MAX: usize = 4096;
/// How often the list is written, in ticks, when it changed.
const EVERY: u64 = 100;

#[derive(Clone, Debug, PartialEq)]
struct Memo {
    tag: u64,
    owner: u128,
    kind: String,
    nickname: String,
    dimension: String,
    at: [i32; 3],
    mode: u8,
    enabled: bool,
    hostile: bool,
    copy_of: u64,
}

#[derive(Default)]
struct State {
    world: Option<PathBuf>,
    /// What the file holds.
    written: String,
    ticks: u64,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
/// Phantom clones cleared while their chunk wasn't loaded, by tag: gone as soon as they tick.
static CLEARED: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(Default::default);

/// How many looks in a row (one a second) each remembered phantom wasn't where she was left, with her
/// chunk loaded.
static MISSED: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Default::default);
const GONE_AFTER: u32 = 15;

/// Whether `id` stands for a doll not loaded since the server started.
pub(crate) fn is_memo(id: u32) -> bool {
    (FIRST..LAST).contains(&id)
}

pub(crate) fn clear_later(tag: u64) {
    if tag != 0 {
        CLEARED.lock().ok().map(|mut c| c.insert(tag));
    }
}

/// Whether the doll with `tag` was cleared while she was away; she is told of it once.
pub(crate) fn take_cleared(tag: u64) -> bool {
    CLEARED.lock().is_ok_and(|mut c| c.remove(&tag))
}

fn encode(memos: &[Memo], cleared: &[u64]) -> String {
    let mut out = String::from("1\n");
    for m in memos {
        let [x, y, z] = m.at;
        out.push_str(&format!(
            "d\t{:016x}\t{:032x}\t{:016x}\t{}\t{}\t{}\t{x}\t{y}\t{z}\t{}\t{}\t{}\n",
            m.tag, m.owner, m.copy_of, m.mode, u8::from(m.enabled), u8::from(m.hostile), m.dimension, m.kind, m.nickname
        ));
    }
    for tag in cleared {
        out.push_str(&format!("c\t{tag:016x}\n"));
    }
    out
}

fn decode(text: &str) -> (Vec<Memo>, Vec<u64>) {
    let (mut memos, mut cleared) = (Vec::new(), Vec::new());
    let mut lines = text.lines();
    if lines.next() != Some("1") {
        return (memos, cleared);
    }
    for line in lines {
        let f: Vec<&str> = line.split('\t').collect();
        let hex = |i: usize| f.get(i).and_then(|s| u64::from_str_radix(s, 16).ok());
        if f[0] == "c" {
            cleared.extend(hex(1));
            continue;
        }
        if f[0] != "d" || f.len() != 13 {
            continue;
        }
        let read = || {
            Some(Memo {
                tag: hex(1).filter(|t| *t != 0)?,
                owner: u128::from_str_radix(f[2], 16).ok()?,
                copy_of: hex(3)?,
                mode: f[4].parse().ok()?,
                enabled: f[5] == "1",
                hostile: f[6] == "1",
                at: [f[7].parse().ok()?, f[8].parse().ok()?, f[9].parse().ok()?],
                dimension: f[10].to_owned(),
                kind: f[11].to_owned(),
                nickname: f[12].to_owned(),
            })
        };
        memos.extend(read());
    }
    memos.truncate(MAX);
    (memos, cleared)
}

fn file(world: &Path) -> PathBuf {
    world.join("horizon-mod-data").join("alice_dolls_native").join("dolls.txt")
}

/// Every doll known now, as remembered.
fn now() -> Vec<Memo> {
    let known: Vec<(u32, u128, &'static str, String, u64)> = KNOWN
        .lock()
        .map(|k| k.iter().map(|(id, k)| (*id, k.owner, k.doll.name, k.nickname.clone(), k.tag)).collect())
        .unwrap_or_default();
    let tags = TAGS.lock().map(|t| t.clone()).unwrap_or_default();
    let seen = SEEN.lock().map(|s| s.clone()).unwrap_or_default();
    let mut memos: Vec<Memo> = known
        .into_iter()
        .filter(|(id, ..)| !tend::is_phantom(*id) && !crate::summons::is(*id))
        .filter_map(|(id, owner, kind, nickname, tag)| {
            let tag = tags.get(&id).copied().unwrap_or(tag);
            let s = seen.get(&id)?;
            (tag != 0).then(|| Memo {
                tag,
                owner,
                kind: kind.to_owned(),
                nickname: nickname.replace(['\t', '\n', '\r'], " "),
                dimension: s.dimension.clone(),
                at: s.at.map(|v| v.floor() as i32),
                mode: s.mode,
                enabled: s.enabled,
                hostile: s.hostile,
                copy_of: tend::copy_of(id),
            })
        })
        .collect();
    memos.sort_by_key(|m| m.tag);
    memos.dedup_by_key(|m| m.tag);
    memos.truncate(MAX);
    memos
}

/// The remembered dolls that aren't here yet, each under an id of its own.
fn stand_in(memos: Vec<Memo>) {
    let here: HashSet<u64> = TAGS.lock().map(|t| t.values().copied().collect()).unwrap_or_default();
    let when = Instant::now().checked_sub(SEEN_FRESH + Duration::from_secs(1)).unwrap_or_else(Instant::now);
    for (n, m) in memos.into_iter().filter(|m| !here.contains(&m.tag)).enumerate() {
        let Some(doll) = doll_named(&m.kind) else { continue };
        let id = FIRST + n as u32;
        remember(id, doll, &DollData { owner: m.owner, nickname: m.nickname.clone(), tag: m.tag, mode: m.mode, ..DollData::default() });
        TAGS.lock().ok().map(|mut t| t.insert(id, m.tag));
        let at = m.at.map(|v| f64::from(v) + 0.5);
        let at = [at[0], at[1] - 0.5, at[2]];
        if m.copy_of != 0 {
            let data = DollData { copy_of: m.copy_of, nickname: m.nickname, ..DollData::default() };
            tend::clone_back(id, &data, &m.dimension);
        }
        let seen = Seen { dimension: m.dimension, at, mode: m.mode, enabled: m.enabled, hostile: m.hostile, when };
        SEEN.lock().ok().map(|mut s| s.insert(id, seen));
    }
}

/// Another world is open (or the first): what was known of the last one's dolls goes, and this
/// one's are remembered.
fn change_world(world: Option<PathBuf>) {
    let seen: HashMap<u32, Seen> = SEEN.lock().map(|s| s.clone()).unwrap_or_default();
    let old: Vec<u32> = KNOWN
        .lock()
        .map(|k| k.keys().copied().filter(|id| seen.get(id).is_some_and(|s| s.when.elapsed() >= SEEN_FRESH)).collect())
        .unwrap_or_default();
    for id in old {
        forget(id);
    }
    let text = world.as_deref().and_then(|w| std::fs::read_to_string(file(w)).ok()).unwrap_or_default();
    let (memos, cleared) = decode(&text);
    CLEARED.lock().ok().map(|mut c| *c = cleared.into_iter().collect());
    stand_in(memos);
    if let Ok(mut s) = STATE.lock() {
        s.world = world;
        s.written = text;
    }
}

fn save() {
    let mut cleared: Vec<u64> = CLEARED.lock().map(|c| c.iter().copied().collect()).unwrap_or_default();
    cleared.sort_unstable();
    let text = encode(&now(), &cleared);
    let Ok(mut s) = STATE.lock() else { return };
    let Some(world) = s.world.clone() else { return };
    if text != s.written && crate::tend_keep::write_atomic(&file(&world), text.as_bytes()) {
        s.written = text;
    }
}

/// One more look at the phantoms remembered, with those whose chunk is loaded: the ones to forget.
fn missing(memos: &[u32], loaded: &HashSet<u32>) -> Vec<u32> {
    let Ok(mut missed) = MISSED.lock() else { return Vec::new() };
    missed.retain(|id, _| loaded.contains(id));
    let gone: Vec<u32> = memos
        .iter()
        .copied()
        .filter(|id| loaded.contains(id))
        .filter(|id| {
            let n = missed.entry(*id).or_default();
            *n += 1;
            *n >= GONE_AFTER
        })
        .collect();
    for id in &gone {
        missed.remove(id);
    }
    gone
}

/// Remembered phantoms that died are forgotten: her chunk has long been loaded, and she isn't in it.
/// One that is somewhere else after all is known again from her first tick.
fn drop_missing(host: &dyn ServerHost) {
    let ids: Vec<u32> = KNOWN.lock().map(|k| k.keys().copied().filter(|id| is_memo(*id)).collect()).unwrap_or_default();
    let ids: Vec<u32> = ids.into_iter().filter(|id| tend::is_clone(*id)).collect();
    let seen: Vec<(u32, Seen)> =
        SEEN.lock().map(|s| ids.iter().filter_map(|id| Some((*id, s.get(id)?.clone()))).collect()).unwrap_or_default();
    let loaded: HashSet<u32> = seen
        .into_iter()
        .filter(|(_, s)| {
            let chunk = [(s.at[0].floor() as i32) >> 4, (s.at[2].floor() as i32) >> 4];
            host.level(&s.dimension).is_some_and(|level| host.chunk(level, chunk).is_some())
        })
        .map(|(id, _)| id)
        .collect();
    for id in missing(&ids, &loaded) {
        forget(id);
    }
}

/// Each server tick.
pub(crate) fn tick(host: &mut dyn ServerHost) {
    let (tick, was) = match STATE.lock() {
        Ok(mut s) => {
            s.ticks += 1;
            (s.ticks, if s.ticks % 20 == 1 { Some(s.world.clone()) } else { None })
        }
        Err(_) => return,
    };
    if let Some(was) = was {
        let world = host.world_dir();
        if world != was {
            change_world(world);
            return;
        }
        drop_missing(host);
    }
    if tick % EVERY == 0 {
        save();
    }
}

/// The server stops: the list as it is, and the next world starts from nothing.
pub(crate) fn stopping() {
    save();
    if let Ok(mut s) = STATE.lock() {
        *s = State::default();
    }
}

/// The dolls called with the bell or the panel that never came: a remembered one that isn't where
/// she was left is forgotten. Returns her title.
pub(crate) fn not_there(tag: u64) -> Option<String> {
    let id = TAGS.lock().ok()?.iter().find(|(id, t)| **t == tag && is_memo(**id)).map(|(id, _)| *id)?;
    let k = forget(id)?;
    Some(crate::titled(k.doll.name, &k.nickname))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::goals;

    #[test]
    fn a_phantom_not_where_she_was_left_is_forgotten() {
        let (here, away) = (LAST - 1, LAST - 2);
        let loaded = HashSet::from([here]);
        for _ in 1..GONE_AFTER {
            assert!(missing(&[here, away], &loaded).is_empty());
        }
        // Her chunk unloads: the count starts again.
        assert!(missing(&[here, away], &HashSet::new()).is_empty());
        for _ in 1..GONE_AFTER {
            assert!(missing(&[here, away], &loaded).is_empty());
        }
        assert_eq!(missing(&[here, away], &loaded), vec![here]);
    }

    fn memo(tag: u64) -> Memo {
        Memo {
            tag,
            owner: 77 << 90,
            kind: goals::PATCHOULI.to_owned(),
            nickname: "Patchy two".into(),
            dimension: "minecraft:the_nether".into(),
            at: [-12, 64, 900],
            mode: goals::PATROL,
            enabled: true,
            hostile: false,
            copy_of: 0,
        }
    }

    #[test]
    fn the_list_reads_back_as_written() {
        let all = vec![memo(5), Memo { nickname: String::new(), copy_of: 5, ..memo(u64::MAX) }];
        assert_eq!(decode(&encode(&all, &[9])), (all, vec![9]));
        assert_eq!(decode("nonsense"), (vec![], vec![]));
        assert_eq!(decode("1\nd\tbroken\n").0, vec![]);
    }

    #[test]
    fn a_remembered_doll_is_the_one_that_comes_back() {
        let tag = 0x5EED_0000_0000_0001;
        stand_in(vec![memo(tag)]);
        let id = *TAGS.lock().unwrap().iter().find(|(_, t)| **t == tag).unwrap().0;
        assert!(is_memo(id));
        assert_eq!(crate::known(id).unwrap().nickname, "Patchy two");
        assert!(crate::seen(id).unwrap().when.elapsed() >= SEEN_FRESH);
        // Not one of the two an owner may have out: she may not be there any more.
        assert_eq!(crate::active_like(77 << 90, goals::PATCHOULI), 0);
        assert_eq!(crate::claim_tag(900_777, tag), vec![id]);
        assert!(crate::known(id).is_none());
        forget(900_777);
    }
}
