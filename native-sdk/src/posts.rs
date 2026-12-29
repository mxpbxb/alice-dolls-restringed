//! Alice stores her owner's dolls and deploys them again, from anywhere to anywhere.
//!
//! A doll's post is where it was put to work: on patrol, where it walked and the anchor it kept
//! to; on standby, the block it kept to. A doll picked up (by hand, by Alice's panel or into
//! Alice) carries its post in its item, and Alice's panel deploys a doll she carries back to its
//! post, however far off, the chunk loaded for it, or to where its owner stands, on standby or on
//! patrol. Its owner can also give a doll she carries a new standby post where they stand.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use mod_api::{Holder, ServerHost, Tag, Text};

use crate::players::{DollPlayerAccess, PlayerView};
use crate::stacks::{DollStack as ItemStack, StackData};
use crate::{
    AlicePanel, DOLL, DollData, Known, Mod, ORDER_WAIT, block_under, doll_for_item, goals, hold_chunk, panel_item, seen,
};

/// Where a doll item keeps its post, in its container: past its favour.
pub(crate) const POST_IN_ITEM: u8 = 251;

/// Where a doll works: the dimension and block, whether on patrol (else on standby), and the
/// anchor it patrols from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Post {
    pub dimension: String,
    pub at: [i32; 3],
    pub patrol: bool,
    pub anchor: Option<[i32; 3]>,
}

impl Post {
    fn encode(&self) -> String {
        let anchor = self.anchor.map_or("-".to_owned(), |a| format!("{},{},{}", a[0], a[1], a[2]));
        let [x, y, z] = self.at;
        format!("post:{}:{x}:{y}:{z}:{anchor}:{}", u8::from(self.patrol), self.dimension)
    }

    fn decode(text: &str) -> Option<Post> {
        let mut parts = text.strip_prefix("post:")?.splitn(6, ':');
        let patrol = parts.next()? == "1";
        let mut at = [0; 3];
        for v in &mut at {
            *v = parts.next()?.parse().ok()?;
        }
        let anchor = match parts.next()? {
            "-" => None,
            a => {
                let v: Vec<i32> = a.split(',').filter_map(|n| n.parse().ok()).collect();
                Some([*v.first()?, *v.get(1)?, *v.get(2)?])
            }
        };
        let dimension = parts.next().filter(|d| !d.is_empty())?.to_owned();
        Some(Post { dimension, at, patrol, anchor })
    }

    /// The post in a few words, as Alice's panel shows it.
    pub fn describe(&self) -> String {
        let [x, y, z] = self.at;
        let what = if self.patrol { "Patrol" } else { "Standby" };
        let mut text = format!("{what} at {x} {y} {z}");
        if self.dimension != "minecraft:overworld" {
            text.push_str(&format!(" in the {}", self.dimension.trim_start_matches("minecraft:").replace('_', " ")));
        }
        text
    }
}

/// The post a doll item carries.
pub(crate) fn post_in(stack: &ItemStack) -> Option<Post> {
    stack.container().iter().filter(|(i, _)| *i == POST_IN_ITEM).find_map(|(_, s)| match s.extra.as_deref()?.custom_name.as_ref()? {
        Tag::String(name) => Post::decode(&name.to_string_lossy()),
        _ => None,
    })
}

/// `stack` carrying `post`, in place of any it carried.
pub(crate) fn with_post(stack: &mut ItemStack, post: &Post) {
    let mut marker = ItemStack::new("minecraft:paper", 1);
    marker.extra = Some(Box::new(StackData { custom_name: Some(Tag::String(post.encode().as_str().into())), ..StackData::default() }));
    let data = stack.extra.get_or_insert_with(|| Box::new(StackData::default()));
    data.container.retain(|(i, _)| *i != POST_IN_ITEM);
    data.container.push((POST_IN_ITEM, marker));
}

/// Where doll `id` works now: on patrol where it is, with its anchor; on standby the block it keeps
/// to. None for a doll that follows, rides or is out of its level.
pub(crate) fn post_of(host: &dyn ServerHost, id: u32, data: &DollData) -> Option<Post> {
    let entity = host.entity(id)?;
    let dimension = entity.level(host)?.dimension_id().to_owned();
    let here = block_under(entity.position(host)?);
    match goals::base_mode(data.mode) {
        goals::PATROL => {
            // An Anchor Chip's spot, not where she had got to.
            let at = data.chip_at.as_ref().filter(|(_, d)| *d == dimension).map_or(here, |(p, _)| *p);
            Some(Post { dimension, at, patrol: true, anchor: data.anchor })
        },
        goals::STANDBY => {
            let at = match (data.standby_at, data.standby_in.as_deref()) {
                (Some(block), Some(d)) if d == dimension => block,
                (Some(block), None) => block,
                _ => here,
            };
            Some(Post { dimension, at, patrol: false, anchor: None })
        }
        _ => None,
    }
}

/// A doll's item, with what it carries (`crate::belongings`) and its post.
pub(crate) fn belongings_at(k: &Known, post: Option<&Post>) -> Vec<ItemStack> {
    let mut items = crate::belongings(k);
    if let (Some(post), Some(item)) = (post, items.first_mut()) {
        with_post(item, post);
    }
    items
}

// ---- Chunks loaded for a doll that is fetched ----

/// Dolls fetched from where they were left, in chunks that aren't loaded: the dimension and block
/// held for each, until when.
static HOLDS: LazyLock<Mutex<HashMap<u32, (String, [i32; 3], Instant)>>> = LazyLock::new(Default::default);

/// Doll `id`, last seen where no chunk is loaded now, has its chunk loaded, to be fetched.
pub(crate) fn hold_for(host: &mut dyn ServerHost, id: u32) {
    let Some(s) = seen(id) else { return };
    let block = block_under(s.at);
    if hold_chunk(host, &s.dimension, block, true)
        && let Ok(mut holds) = HOLDS.lock()
    {
        holds.insert(id, (s.dimension, block, Instant::now() + ORDER_WAIT));
    }
}

/// Doll `id` was fetched: its chunk is let go.
pub(crate) fn let_go(host: &mut dyn ServerHost, id: u32) {
    if let Some((dimension, block, _)) = HOLDS.lock().ok().and_then(|mut h| h.remove(&id)) {
        release(host, &dimension, block);
    }
}

/// Lets go of the chunk held at `block`, unless the bell, a fetch or a deploy still wants it.
fn release(host: &mut dyn ServerHost, dimension: &str, block: [i32; 3]) {
    let same = |d: &str, b: [i32; 3]| d == dimension && b == block;
    let called = crate::CALLED.lock().is_ok_and(|c| c.values().any(|o| same(&o.dimension, o.block)));
    let held = HOLDS.lock().is_ok_and(|h| h.values().any(|(d, b, _)| same(d, *b)));
    let deploying = DEPLOYS.lock().is_ok_and(|d| d.iter().any(|d| d.held && same(&d.dimension, d.block)));
    if !called && !held && !deploying {
        hold_chunk(host, dimension, block, false);
    }
}

// ---- Alice's stored dolls ----

/// The most dolls her stored view lists: four rows, with two rows of buttons under them.
const STORED_MAX: usize = 36;

const S_ALL: usize = crate::S_ALL;
const S_TO_POST: usize = crate::S_TO_POST;
const S_HERE: usize = crate::S_HERE;
const S_HERE_PATROL: usize = crate::S_HERE_PATROL;
const S_POST_HERE: usize = crate::S_POST_HERE;
const S_NONE: usize = crate::S_NONE;
const S_BACK: usize = crate::S_BACK;

/// Alice `alice`'s inventory, and how many of its first slots carry what she is given (not her
/// armour or shield).
fn alice_inventory(host: &mut dyn ServerHost, alice: u32) -> Option<(Vec<Option<ItemStack>>, usize)> {
    host.entity(alice)?;
    let items = goals::inventory(alice).or_else(|| DOLL.get(host, Holder::Entity(alice)).ok().map(|d| d.items))?;
    let n = items.len();
    let general = if n > goals::ARMOUR_SLOTS + 1 { goals::shield_slot(n) } else { n };
    Some((items, general))
}

/// The slots of Alice `alice`'s inventory with a doll in them.
pub(crate) fn stored_slots(host: &mut dyn ServerHost, alice: u32) -> Vec<usize> {
    let Some((items, general)) = alice_inventory(host, alice) else { return Vec::new() };
    items[..general]
        .iter()
        .enumerate()
        .filter(|(_, s)| s.as_ref().is_some_and(|s| doll_for_item(&s.item).is_some()))
        .map(|(i, _)| i)
        .take(STORED_MAX)
        .collect()
}

/// The stored view's items: each doll Alice carries, with its love level and post (shining if
/// ticked), then the two rows of buttons.
pub(crate) fn stored_items(host: &mut dyn ServerHost, alice: u32, stored: &[usize], picked: &HashSet<usize>) -> Vec<Option<ItemStack>> {
    let rows = stored.len().div_ceil(9).max(1);
    let mut items: Vec<Option<ItemStack>> = vec![None; rows * 9];
    let carried = alice_inventory(host, alice).map(|(items, _)| items).unwrap_or_default();
    for (k, &slot) in stored.iter().enumerate() {
        let Some(stack) = carried.get(slot).and_then(Option::as_ref) else { continue };
        let Some(doll) = doll_for_item(&stack.item) else { continue };
        let ticked = picked.contains(&slot);
        let level = crate::favour_level(crate::favour_in(stack).0).0;
        let post = post_in(stack).map_or("no post yet".to_owned(), |p| p.describe());
        let text = format!("{} {} · Lv {level} · {post}", if ticked { "[x]" } else { "[ ]" }, doll.name);
        items[k] = panel_item(doll.item, &text, ticked);
    }
    let pane = || panel_item("minecraft:gray_stained_glass_pane", " ", false);
    let mut buttons = vec![pane(); 18];
    buttons[S_ALL] = panel_item("minecraft:lime_dye", "Select all", false);
    buttons[S_NONE] = panel_item("minecraft:gray_dye", "Select none", false);
    buttons[S_TO_POST] = panel_item("minecraft:compass", "Deploy the ticked dolls to their posts, wherever they are", false);
    buttons[S_HERE] = panel_item("minecraft:white_bed", "Deploy the ticked dolls here, on standby where you stand", false);
    buttons[S_HERE_PATROL] = panel_item(crate::ANCHOR, "Deploy the ticked dolls here, on patrol by your nearest anchor", false);
    buttons[S_POST_HERE] = panel_item("minecraft:armor_stand", "Make where you stand the ticked dolls' standby post (they stay with Alice)", false);
    buttons[S_BACK] = panel_item("minecraft:arrow", "Back to your dolls out", false);
    items.extend(buttons);
    items
}

/// Where a deploy sends a doll.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    /// Its own post.
    Post,
    /// Where its owner stands: on patrol, or on standby.
    Here { patrol: bool },
}

/// A doll on its way out of Alice to its post: summoned once the post's chunk is loaded.
struct Deploy {
    owner: u128,
    alice: u32,
    stack: ItemStack,
    dimension: String,
    block: [i32; 3],
    at: [f64; 3],
    patrol: bool,
    anchor: Option<[i32; 3]>,
    until: Instant,
    /// Whether its chunk is held for it.
    held: bool,
}

static DEPLOYS: Mutex<Vec<Deploy>> = Mutex::new(Vec::new());

fn view(host: &dyn ServerHost, player: u128) -> Option<PlayerView> {
    host.server_players().into_iter().find(|p| p.uuid == player)
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "doll" } else { "dolls" }
}

impl Mod {
    /// Dolls `ids` of `player`'s go into Alice `alice`'s inventory as their items, each with what it
    /// carries and its post; one left where no chunk is loaded is loaded for her. What she tells them.
    pub(crate) fn store_in_alice(&self, host: &mut dyn ServerHost, player: u128, alice: u32, ids: &[u32]) -> String {
        if host.entity(alice).is_none() {
            return "Alice must be near you to carry them".to_owned();
        }
        let (mut asked, mut waiting) = (0, 0);
        for &id in ids {
            if id == alice || crate::known(id).is_none_or(|k| k.owner != player) || goals::chest_open() == Some(id) {
                continue;
            }
            asked += 1;
            if host.entity(id).is_none() {
                waiting += 1;
                hold_for(host, id);
            }
            self.at_doll(host, id, ORDER_WAIT, Box::new(move |m: &Mod, host: &mut dyn ServerHost| m.store_now(host, player, alice, id)));
        }
        let mut text = format!("{asked} {} into Alice", plural(asked));
        if waiting > 0 {
            text.push_str(&format!(", {waiting} once loaded"));
        }
        text
    }

    /// Doll `id`, in its own tick, goes into Alice `alice` if she has room.
    fn store_now(&self, host: &mut dyn ServerHost, owner: u128, alice: u32, id: u32) {
        let_go(host, id);
        let holder = Holder::Entity(id);
        let Some(doll) = crate::doll_of(host, id) else { return };
        if !DOLL.has(host, holder).unwrap_or(false) || goals::chest_open() == Some(id) || goals::chest_open() == Some(alice) {
            return;
        }
        let data = DOLL.get(host, holder).unwrap_or_default();
        if data.owner != owner {
            return;
        }
        let Some((mut mine, general)) = alice_inventory(host, alice) else {
            host.action_bar(owner, Text::literal(format!("{} stays out: Alice is too far off", doll.name)));
            return;
        };
        let Some(free) = mine[..general].iter().position(Option::is_none) else {
            host.action_bar(owner, Text::literal(format!("{} stays out: Alice has no room", doll.name)));
            return;
        };
        let Some(dimension) = host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned()) else { return };
        let post = post_of(host, id, &data);
        let k = Known {
            doll,
            owner,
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
        let Some(stack) = belongings_at(&k, post.as_ref()).into_iter().next() else { return };
        mine[free] = Some(stack);
        goals::put_inventory(alice, mine.clone());
        self.store_items(host, alice, mine, false);
        if data.xp > 0 {
            host.give_experience(owner, data.xp);
        }
        crate::forget(id);
        crate::remove_entity(host, &dimension, id);
        if let Some(at) = host.entity(alice).and_then(|e| e.position(host)) {
            crate::doll_sound(host, alice, "minecraft:entity.item.pickup", at, 0.6, 1.0);
        }
    }

    /// A click in Alice's stored view: a doll ticked, or a button.
    pub(crate) fn stored_clicked(&self, host: &mut dyn ServerHost, player: u128, mut panel: AlicePanel, slot: usize) {
        let first_button = panel.stored.len().div_ceil(9).max(1) * 9;
        let picked: Vec<usize> = panel.stored.iter().copied().filter(|s| panel.picked.contains(s)).collect();
        let Some(p) = view(host, player) else { return };
        let tell = |host: &mut dyn ServerHost, text: &str| host.action_bar(player, Text::literal(text));
        if slot < panel.stored.len() {
            let s = panel.stored[slot];
            if !panel.picked.remove(&s) {
                panel.picked.insert(s);
            }
        } else if slot >= first_button {
            let button = slot - first_button;
            if matches!(button, S_TO_POST | S_HERE | S_HERE_PATROL | S_POST_HERE) && picked.is_empty() {
                tell(host, "Tick some dolls first");
                return;
            }
            match button {
                S_ALL => panel.picked = panel.stored.iter().copied().collect(),
                S_NONE => panel.picked.clear(),
                S_TO_POST | S_HERE | S_HERE_PATROL => {
                    let target = match button {
                        S_TO_POST => Target::Post,
                        b => Target::Here { patrol: b == S_HERE_PATROL },
                    };
                    let text = self.deploy(host, &p, panel.alice, &picked, target);
                    tell(host, &text);
                    let stored = stored_slots(host, panel.alice);
                    crate::show_alice(host, player, AlicePanel { stored, picked: HashSet::new(), ..panel });
                    return;
                }
                S_POST_HERE => {
                    let text = self.post_here(host, &p, panel.alice, &picked);
                    tell(host, &text);
                }
                S_BACK => {
                    let ids = crate::alice_list(player);
                    crate::show_alice(host, player, AlicePanel { stored_view: false, ids, ticked: HashSet::new(), ..panel });
                    return;
                }
                _ => return,
            }
        } else {
            return;
        }
        let items = stored_items(host, panel.alice, &panel.stored, &panel.picked);
        host.update_doll_view(player, items);
        crate::ALICE_OPEN.lock().ok().map(|mut a| a.insert(player, panel));
        crate::player_sound(host, &p.dimension, "minecraft:ui.button.click", p.position, 0.4, 1.2);
    }

    /// The dolls in Alice `alice`'s `slots` leave her for `target`: each is summoned there once its
    /// chunk is loaded. What she tells their owner.
    fn deploy(&self, host: &mut dyn ServerHost, p: &PlayerView, alice: u32, slots: &[usize], target: Target) -> String {
        if goals::chest_open() == Some(alice) {
            return "Close Alice's inventory first".to_owned();
        }
        let Some((mut mine, general)) = alice_inventory(host, alice) else { return "Alice is too far off".to_owned() };
        let (mut sent, mut no_post, mut over) = (0, 0, 0);
        let mut going: Vec<Deploy> = Vec::new();
        for &slot in slots {
            if slot >= general {
                continue;
            }
            let Some(stack) = mine[slot].clone() else { continue };
            let Some(doll) = doll_for_item(&stack.item) else { continue };
            if let Some((_, max)) = crate::doll_limit(doll.name) {
                // Those out, and those on their way out.
                let like = |d: &Deploy| doll_for_item(&d.stack.item).is_some_and(|o| crate::same_limited(o.name, doll.name));
                let queued = DEPLOYS.lock().map(|q| q.iter().filter(|d| like(d)).count()).unwrap_or(0);
                let out = crate::active_like(p.uuid, doll.name) + going.iter().filter(|d| like(d)).count() + queued;
                if out >= max {
                    over += 1;
                    continue;
                }
            }
            let (dimension, at, patrol, anchor) = match target {
                Target::Post => {
                    let Some(post) = post_in(&stack) else {
                        no_post += 1;
                        continue;
                    };
                    let [x, y, z] = post.at;
                    (post.dimension, [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5], post.patrol, post.anchor)
                }
                Target::Here { patrol } => {
                    // Round where they stand, as the bell brings dolls back.
                    let a = going.len() as f64 * 2.4;
                    let at = [p.position[0] + a.cos() * 0.8, p.position[1], p.position[2] + a.sin() * 0.8];
                    let anchor = patrol.then(|| crate::nearest_anchor(&p.dimension, p.uuid, at)).flatten();
                    (p.dimension.clone(), at, patrol, anchor)
                }
            };
            mine[slot] = None;
            sent += 1;
            going.push(Deploy {
                owner: p.uuid,
                alice,
                stack,
                block: block_under(at),
                dimension,
                at,
                patrol,
                anchor,
                until: Instant::now() + ORDER_WAIT,
                held: false,
            });
        }
        if sent > 0 {
            goals::put_inventory(alice, mine.clone());
            self.store_items(host, alice, mine, false);
            DEPLOYS.lock().ok().map(|mut d| d.extend(going));
        }
        let mut text = format!("{sent} {} on the way", plural(sent));
        if no_post > 0 {
            text.push_str(&format!(", {no_post} with no post yet (deploy them here)"));
        }
        if over > 0 {
            text.push_str(&format!(", {over} over your limit for that doll"));
        }
        text
    }

    /// The dolls in Alice `alice`'s `slots` take where `p` stands as their standby post, and stay
    /// with her. What she tells them.
    fn post_here(&self, host: &mut dyn ServerHost, p: &PlayerView, alice: u32, slots: &[usize]) -> String {
        if goals::chest_open() == Some(alice) {
            return "Close Alice's inventory first".to_owned();
        }
        let Some((mut mine, general)) = alice_inventory(host, alice) else { return "Alice is too far off".to_owned() };
        let post = Post { dimension: p.dimension.clone(), at: block_under(p.position), patrol: false, anchor: None };
        let mut set = 0;
        for &slot in slots.iter().filter(|&&s| s < general) {
            if let Some(stack) = mine[slot].as_mut().filter(|s| doll_for_item(&s.item).is_some()) {
                with_post(stack, &post);
                set += 1;
            }
        }
        if set > 0 {
            goals::put_inventory(alice, mine.clone());
            self.store_items(host, alice, mine, false);
        }
        format!("{set} {}: {}", plural(set), post.describe())
    }

    /// Each server tick: fetches given up are let go, and dolls on their way out are summoned at
    /// their posts once those are loaded (held for them till then).
    pub(crate) fn posts_tick(&self, host: &mut dyn ServerHost) {
        let now = Instant::now();
        let late: Vec<u32> =
            HOLDS.lock().map(|h| h.iter().filter(|(_, (_, _, until))| *until < now).map(|(&id, _)| id).collect()).unwrap_or_default();
        for id in late {
            let_go(host, id);
        }
        let waiting: Vec<Deploy> = DEPLOYS.lock().map(|mut d| std::mem::take(&mut *d)).unwrap_or_default();
        let mut keep = Vec::new();
        for mut d in waiting {
            let loaded = host.level(&d.dimension).is_some_and(|l| l.is_loaded(host, d.block));
            if !loaded {
                if d.until < now {
                    self.deploy_failed(host, d, "its post couldn't be loaded");
                    continue;
                }
                if !d.held {
                    d.held = hold_chunk(host, &d.dimension, d.block, true);
                }
                keep.push(d);
                continue;
            }
            let (patrol, anchor, block, dimension) = (d.patrol, d.anchor, d.block, d.dimension.clone());
            let spawned = crate::spawn_doll(host, d.owner, &d.dimension, d.at, &d.stack, |data| {
                if patrol {
                    data.mode = goals::PATROL;
                    data.anchor = anchor.or(data.anchor);
                } else {
                    data.mode = goals::STANDBY;
                    data.standby_at = Some(block);
                    data.standby_in = Some(dimension.clone());
                }
            });
            if d.held {
                d.held = false;
                // Those still waiting count as wanting their chunks.
                DEPLOYS.lock().ok().map(|mut q| q.append(&mut keep));
                release(host, &dimension, block);
            }
            match spawned {
                Some(_) => {
                    let name = doll_for_item(&d.stack.item).map_or("Doll", |doll| doll.name);
                    let post = Post { dimension, at: block, patrol, anchor };
                    host.action_bar(d.owner, Text::literal(format!("{name} : {}", post.describe())));
                }
                None => self.deploy_failed(host, d, "there was no room at its post"),
            }
        }
        DEPLOYS.lock().ok().map(|mut q| q.extend(keep));
    }

    /// A doll that couldn't be deployed goes back into Alice, or else to its owner; with neither
    /// there, it waits and is tried again.
    fn deploy_failed(&self, host: &mut dyn ServerHost, mut d: Deploy, why: &str) {
        if d.held {
            d.held = false;
            release(host, &d.dimension, d.block);
        }
        let name = doll_for_item(&d.stack.item).map_or("Doll", |doll| doll.name);
        if goals::chest_open() != Some(d.alice)
            && let Some((mut mine, general)) = alice_inventory(host, d.alice)
            && let Some(free) = mine[..general].iter().position(Option::is_none)
        {
            mine[free] = Some(d.stack);
            goals::put_inventory(d.alice, mine.clone());
            self.store_items(host, d.alice, mine, false);
            host.action_bar(d.owner, Text::literal(format!("{name} is back with Alice: {why}")));
            return;
        }
        if let Some(p) = view(host, d.owner) {
            crate::give_or_drop(host, &p, vec![d.stack]);
            host.action_bar(d.owner, Text::literal(format!("{name} came to you: {why}")));
            return;
        }
        // Neither is here: kept, as a deploy that has run out, to be handed back later.
        d.until = Instant::now();
        DEPLOYS.lock().ok().map(|mut q| q.push(d));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posts_round_trip_through_their_marker() {
        let post = Post { dimension: "minecraft:the_nether".into(), at: [-12, 64, 300], patrol: true, anchor: Some([-10, 63, 298]) };
        assert_eq!(Post::decode(&post.encode()), Some(post.clone()));
        let standby = Post { dimension: "touhou:gensokyo".into(), at: [1, -5, 2], patrol: false, anchor: None };
        assert_eq!(Post::decode(&standby.encode()), Some(standby));
        assert_eq!(Post::decode("favour:3:1"), None);
    }

    #[test]
    fn a_doll_item_carries_one_post() {
        let mut stack = ItemStack::new("alice_dolls:shanghai_doll", 1);
        let first = Post { dimension: "minecraft:overworld".into(), at: [0, 70, 0], patrol: false, anchor: None };
        let second = Post { dimension: "minecraft:overworld".into(), at: [5, 71, 5], patrol: true, anchor: Some([6, 70, 6]) };
        with_post(&mut stack, &first);
        assert_eq!(post_in(&stack), Some(first));
        with_post(&mut stack, &second);
        assert_eq!(post_in(&stack), Some(second.clone()));
        assert_eq!(stack.container().iter().filter(|(i, _)| *i == POST_IN_ITEM).count(), 1);
        // The post is no slot of its inventory, and none of its baubles.
        assert!(crate::items_in(&stack, 64).iter().all(Option::is_none));
        assert!(crate::baubles_in(&stack).iter().all(Option::is_none));
        assert_eq!(second.describe(), "Patrol at 5 71 5");
    }
}
