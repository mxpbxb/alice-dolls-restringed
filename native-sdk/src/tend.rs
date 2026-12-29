
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use mod_api::{AttachmentCodec, AttachmentError, AttachmentType, Compound, Holder, HostTransaction, ItemPlace, ItemResource, ServerHost, Tag, Text};

use crate::players::{DollPlayerAccess, PlayerView};
use crate::stacks::StackData;
use crate::{DOLL, DOLLS, ItemStack, Known, Mod, goals, posts};

const SPOT: u64 = 0xb3428a04d9cdabd5;
const CHOSEN: u64 = 0x2181ce8918b027fc;

fn h(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn chosen(name: &str) -> bool {
    h(name) == CHOSEN
}
const ALICE_ITEM: &str = "alice_dolls:alice_doll";
pub(crate) const MARK_IN_ITEM: u8 = 246;
const MARK: &str = "w:";
const EARLIER: u64 = 0x30e0b056f043d6a6;
pub(crate) const TITLE: &str = "Dolls";
const MISSING_SECONDS: u32 = 1;
const PHANTOM_RANGE: f64 = 32.0;
const FALLEN_SECONDS: u32 = 30;
const FIGHTER_HARM: f32 = 0.2 * (goals::DOLL_HEALTH / 50.0);

pub(crate) fn serial_of(stack: &ItemStack) -> Option<u64> {
    if stack.item != ALICE_ITEM {
        return None;
    }
    let (_, paper) = stack.container().iter().find(|(i, _)| *i == MARK_IN_ITEM)?;
    match paper.extra.as_deref()?.custom_name.as_ref()? {
        Tag::String(name) => {
            let name = name.to_string_lossy();
            let (pre, n) = name.split_once(':')?;
            (MARK.strip_suffix(':') == Some(pre) || h(pre) == EARLIER).then(|| n.parse().ok()).flatten()
        }
        _ => None,
    }
}

pub(crate) fn is_hers(stack: &ItemStack) -> bool {
    serial_of(stack).is_some()
}

pub(crate) fn marked(mut stack: ItemStack, serial: u64) -> ItemStack {
    let data = stack.extra.get_or_insert_with(|| Box::new(StackData::default()));
    data.container.retain(|(i, _)| *i != MARK_IN_ITEM);
    let mut paper = ItemStack::new("minecraft:paper", 1);
    paper.extra = Some(Box::new(StackData {
        custom_name: Some(Tag::String(format!("{MARK}{serial}").as_str().into())),
        ..StackData::default()
    }));
    data.container.push((MARK_IN_ITEM, paper));
    stack
}

pub(crate) fn on_spot(at: [f64; 3]) -> bool {
    h(&format!("{},{},{}", at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32)) == SPOT
}

struct Phantom {
    id: u32,
    dimension: String,
    fighter: bool,
}

struct Bullet {
    dimension: String,
    at: [f64; 3],
    dir: [f64; 3],
    target: Option<u32>,
    age: i32,
    from: u32,
    owner: u128,
    power: f32,
}

#[derive(Clone, Copy)]
struct Heart {
    pe: f32,
    dry: bool,
    wait: u8,
}

impl Default for Heart {
    fn default() -> Self {
        Self { pe: HEART_MAX, dry: false, wait: 0 }
    }
}

#[derive(Default)]
struct State {
    serial: HashMap<u128, u64>,
    snapshot: HashMap<u128, ItemStack>,
    missing: HashMap<u128, u32>,
    phantoms: HashMap<u128, Phantom>,
    fallen: HashMap<u128, u32>,
    viewing: HashSet<u128>,
    acts: Vec<(u128, crate::tend_ui::Act)>,
    asked: Vec<(u128, bool)>,
    fires: Vec<u128>,
    hearts: HashMap<u128, Heart>,
    bullets: Vec<Bullet>,
    world: Option<std::path::PathBuf>,
    woken: HashSet<u128>,
    record: Option<HashMap<u128, Compound>>,
    recorded: HashMap<u128, Compound>,
    packs: HashMap<u128, (u32, String, u32)>,
}

#[derive(Clone)]
enum ItemAt {
    Slot(u128, i32),
    Curio(u128, usize),
    Ground(u32),
    Frame(u32),
    Chest(String, [i32; 3], usize),
}

const CHESTS_MAX: usize = 4096;

fn chest_stacks(host: &dyn ServerHost, dim: &str, pos: [i32; 3]) -> Vec<(usize, ItemStack)> {
    let Some(level) = host.level(dim) else { return Vec::new() };
    let Some(data) = host.block_entity(level, pos).and_then(|b| b.data(host)) else { return Vec::new() };
    let Some(Tag::List(items)) = data.get(&"Items".into()) else { return Vec::new() };
    items
        .iter()
        .filter_map(|t| {
            let Tag::Compound(c) = t else { return None };
            let slot = match c.get(&"Slot".into())? {
                Tag::Byte(b) => *b as u8 as usize,
                Tag::Int(i) => usize::try_from(*i).ok()?,
                _ => return None,
            };
            Some((slot, ItemStack::decode(t)?))
        })
        .collect()
}

static ITEM_ROWS: LazyLock<Mutex<HashMap<u32, ItemAt>>> = LazyLock::new(Default::default);
const ITEM_ROW_BASE: u32 = 0xF000_0000;
const ITEM_ROWS_MAX: usize = 200;
const LOOSE_REACH: f64 = 96.0;

fn frame_stack(host: &mut dyn ServerHost, entity: mod_api::EntityRef) -> Option<ItemStack> {
    let nbt = entity.nbt(host)?;
    match nbt.get(&"Item".into())? {
        Tag::Compound(c) => ItemStack::decode(&Tag::Compound(c.clone())),
        _ => None,
    }
}

fn item_rows(host: &mut dyn ServerHost) -> Vec<crate::tend_ui::Row> {
    let out_tags: HashSet<u64> = crate::TAGS
        .lock()
        .map(|t| t.iter().filter(|(id, _)| !crate::memory::is_memo(**id)).map(|(_, g)| *g).collect())
        .unwrap_or_default();
    let reach = if WIDE.lock().is_ok_and(|w| w.is_some_and(|at| at.elapsed() < WIDE_FOR)) { SCAN_REACH } else { LOOSE_REACH };
    let mut rows = Vec::new();
    let mut map = HashMap::new();
    let mut add = |rows: &mut Vec<crate::tend_ui::Row>, s: &ItemStack, at: ItemAt, owner: String, place: String| {
        if rows.len() >= ITEM_ROWS_MAX || is_hers(s) || crate::tag_in(s).is_some_and(|t| out_tags.contains(&t)) {
            return;
        }
        let Some(doll) = crate::doll_for_item(&s.item) else { return };
        let Some(kind) = DOLLS.iter().position(|d| d.name == doll.name) else { return };
        let id = ITEM_ROW_BASE + rows.len() as u32;
        map.insert(id, at);
        rows.push(crate::tend_ui::Row {
            id,
            kind: kind as u8,
            nickname: crate::name_in(doll, s),
            owner,
            doing: "Item".to_owned(),
            place,
            ai_off: false,
            hostile: false,
        });
    };
    let players = host.server_players();
    for p in &players {
        for (i, s) in host.player_stacks(p.uuid).into_iter().enumerate() {
            let Some(s) = s else { continue };
            let slot = if i == 36 { -106 } else { i as i32 };
            add(&mut rows, &s, ItemAt::Slot(p.uuid, slot), p.name.clone(), format!("in {}'s inventory", p.name));
        }
        for (slot, s) in crate::worn::curio_dolls(host, p.uuid) {
            add(&mut rows, &s, ItemAt::Curio(p.uuid, slot), p.name.clone(), format!("worn by {}", p.name));
        }
    }
    let mut seen = HashSet::new();
    for p in &players {
        let Some(level) = host.level(&p.dimension) else { continue };
        let found = level
            .entities_in(host, p.position.map(|v| v - reach), p.position.map(|v| v + reach))
            .unwrap_or_default();
        let dim = p.dimension.trim_start_matches("minecraft:").to_owned();
        for e in found {
            if !seen.insert(e.id()) {
                continue;
            }
            let Some(kind) = e.kind(host).map(|k| k.id(host)) else { continue };
            let at = e.position(host).unwrap_or([0.0; 3]);
            let place = |what: &str| format!("{what} {dim} {:.0} {:.0} {:.0}", at[0], at[1], at[2]);
            if kind == "minecraft:item" {
                let stack = host.item_entity(e).and_then(|i| i.stack(host)).and_then(|g| ItemStack::from_game(host, &g));
                if let Some(s) = stack {
                    add(&mut rows, &s, ItemAt::Ground(e.id()), "dropped".to_owned(), place("on the ground"));
                }
            } else if kind == "minecraft:item_frame" || kind == "minecraft:glow_item_frame" {
                if let Some(s) = frame_stack(host, e) {
                    add(&mut rows, &s, ItemAt::Frame(e.id()), "item frame".to_owned(), place("in a frame"));
                }
            }
        }
    }
    let mut boxes: HashSet<(String, [i32; 3])> = SCANNED.lock().map(|s| s.clone()).unwrap_or_default();
    boxes.extend(crate::satori::opened_containers().into_iter().take(CHESTS_MAX));
    for (dim, pos) in boxes {
        if rows.len() >= ITEM_ROWS_MAX {
            break;
        }
        let short = dim.trim_start_matches("minecraft:").to_owned();
        for (slot, s) in chest_stacks(host, &dim, pos) {
            let place = format!("in a container {short} {} {} {}", pos[0], pos[1], pos[2]);
            add(&mut rows, &s, ItemAt::Chest(dim.clone(), pos, slot), "container".to_owned(), place);
        }
    }
    if let Ok(mut m) = ITEM_ROWS.lock() {
        *m = map;
    }
    rows
}

const SCAN_REACH: f64 = 256.0;
const SCAN_BLOCKS: i32 = 64;
const SCAN_BUDGET: std::time::Duration = std::time::Duration::from_micros(1500);
const WIDE_FOR: std::time::Duration = std::time::Duration::from_secs(120);

struct Scan {
    player: u128,
    dimension: String,
    from: [i32; 2],
    next: i32,
    boxes: u32,
    dolls: u32,
    holds: HashMap<mod_api::BlockKey, bool>,
}

static SCAN: Mutex<Option<Scan>> = Mutex::new(None);
static SCANNED: LazyLock<Mutex<HashSet<(String, [i32; 3])>>> = LazyLock::new(Default::default);
static WIDE: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn may_hold(id: &str) -> bool {
    ["chest", "barrel", "shulker", "crate", "drawer", "dropper", "dispenser", "hopper", "shelf"].iter().any(|w| id.contains(w)) && !id.contains("ender_chest")
}

fn start_scan(p: &PlayerView) {
    if let Ok(mut s) = SCAN.lock() {
        *s = Some(Scan {
            player: p.uuid,
            dimension: p.dimension.clone(),
            from: [p.position[0].floor() as i32 - SCAN_BLOCKS, p.position[2].floor() as i32 - SCAN_BLOCKS],
            next: 0,
            boxes: 0,
            dolls: 0,
            holds: HashMap::new(),
        });
    }
}

fn scan_tick(host: &mut dyn ServerHost) {
    let Some(mut s) = SCAN.lock().ok().and_then(|mut s| s.take()) else { return };
    let side = 2 * SCAN_BLOCKS + 1;
    let started = std::time::Instant::now();
    let Some(level) = host.level(&s.dimension) else { return };
    let Some((low, height)) = level.height(host) else { return };
    while s.next < side * side && started.elapsed() < SCAN_BUDGET {
        let (x, z) = (s.from[0] + s.next % side, s.from[1] + s.next / side);
        s.next += 1;
        if host.chunk(level, [x >> 4, z >> 4]).is_none() {
            continue;
        }
        for y in low..low + height {
            let Some(block) = level.block(host, [x, y, z]) else { continue };
            let holds = match s.holds.get(&block) {
                Some(h) => *h,
                None => {
                    let h = may_hold(&block.id(host));
                    s.holds.insert(block, h);
                    h
                }
            };
            if !holds {
                continue;
            }
            s.boxes += 1;
            let dolls = chest_stacks(host, &s.dimension, [x, y, z]).iter().filter(|(_, st)| crate::doll_for_item(&st.item).is_some()).count();
            if dolls > 0 {
                s.dolls += dolls as u32;
                SCANNED.lock().ok().filter(|f| f.len() < CHESTS_MAX).map(|mut f| f.insert((s.dimension.clone(), [x, y, z])));
            }
        }
    }
    if s.next < side * side {
        let share = s.next * 100 / (side * side);
        if s.next / side % 8 == 0 {
            host.action_bar(s.player, Text::literal(format!("Alice Doll : scanning, {share}%")));
        }
        if let Ok(mut g) = SCAN.lock() {
            g.get_or_insert(s);
        }
        return;
    }
    host.tell(s.player, Text::literal(format!("Alice Doll : I looked in {} containers and found {} dolls in them", s.boxes, s.dolls)));
    if STATE.lock().is_ok_and(|st| st.viewing.contains(&s.player)) {
        send_view(host, s.player);
    }
}

pub(crate) fn has_her(host: &mut dyn ServerHost, owner: u128) -> bool {
    STATE.lock().is_ok_and(|s| s.phantoms.contains_key(&owner)) || carried(host, owner).iter().any(|(_, s, _)| is_hers(s))
}

pub(crate) fn stash(host: &mut dyn ServerHost, owner: u128, doll: ItemStack) -> Result<(), ItemStack> {
    let free = |items: &[Option<ItemStack>]| (1..items.len()).find(|&i| items[i].is_none() && crate::doll_menu::plain_slot(items.len(), i));
    let phantom = STATE.lock().ok().and_then(|s| s.phantoms.get(&owner).map(|ph| ph.id));
    if let Some(id) = phantom
        && DOLL.has(host, Holder::Entity(id)).unwrap_or(false)
    {
        let holder = Holder::Entity(id);
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        let mut items = goals::inventory(id).unwrap_or_else(|| data.items.clone());
        let Some(i) = free(&items) else { return Err(doll) };
        items[i] = Some(doll);
        goals::put_inventory(id, items.clone());
        data.items = items;
        if let Some(d) = crate::doll_of(host, id) {
            crate::remember(id, d, &data);
        }
        let _ = DOLL.set(host, holder, data);
        return Ok(());
    }
    let serial = STATE.lock().ok().and_then(|s| s.serial.get(&owner).copied());
    let Some((w, stack)) = carried(host, owner).into_iter().find(|(_, s, n)| is_hers(s) && Some(*n) == serial).map(|(w, s, _)| (w, s)) else {
        return Err(doll);
    };
    let items = crate::items_in(&stack, PACK_SLOTS);
    let Some(i) = free(&items) else { return Err(doll) };
    let mut next = stack.clone();
    let extra = next.extra.get_or_insert_with(Default::default);
    extra.container.retain(|(at, _)| usize::from(*at) != i);
    extra.container.push((i as u8, doll.clone()));
    if replace(host, owner, w, &next) {
        STATE.lock().ok().map(|mut s| s.snapshot.insert(owner, next));
        Ok(())
    } else {
        Err(doll)
    }
}

fn bring_item(host: &mut dyn ServerHost, to: u128, row: u32) -> bool {
    let Some(at) = ITEM_ROWS.lock().ok().and_then(|m| m.get(&row).cloned()) else { return false };
    let (stack, back_to) = match at {
        ItemAt::Slot(holder, slot) => {
            let place = ItemPlace::PlayerSlot { player: holder, slot };
            let Some(game) = place.stack(host) else { return false };
            let Some(stack) = ItemStack::from_game(host, &game) else { return false };
            if crate::doll_for_item(&stack.item).is_none() {
                return false;
            }
            let resource = ItemResource::of(&game);
            if host.transaction(|host, tx| if place.extract(host, tx, &resource, 1) == 1 { Ok(()) } else { Err(()) }).is_err() {
                return false;
            }
            (stack, Some(holder))
        }
        ItemAt::Curio(holder, slot) => {
            let Some(stack) = crate::worn::take_curio(host, holder, slot) else { return false };
            (stack, Some(holder))
        }
        ItemAt::Ground(id) => {
            let place = ItemPlace::ItemEntity { id };
            let Some(game) = place.stack(host) else { return false };
            let Some(stack) = ItemStack::from_game(host, &game) else { return false };
            if crate::doll_for_item(&stack.item).is_none() {
                return false;
            }
            let resource = ItemResource::of(&game);
            if host.transaction(|host, tx| if place.extract(host, tx, &resource, 1) == 1 { Ok(()) } else { Err(()) }).is_err() {
                return false;
            }
            (stack, None)
        }
        ItemAt::Chest(dim, pos, slot) => {
            let Some(level) = host.level(&dim) else { return false };
            let place = ItemPlace::BlockEntity { level, pos, side: None, slot };
            let Some(game) = place.stack(host) else { return false };
            let Some(stack) = ItemStack::from_game(host, &game) else { return false };
            if crate::doll_for_item(&stack.item).is_none() {
                return false;
            }
            let resource = ItemResource::of(&game);
            if host.transaction(|host, tx| if place.extract(host, tx, &resource, 1) == 1 { Ok(()) } else { Err(()) }).is_err() {
                return false;
            }
            (stack, None)
        }
        ItemAt::Frame(_) => {
            host.action_bar(to, Text::literal("I can see that doll, but not take her out of a frame"));
            return false;
        }
    };
    if let Some(left) = host.give_doll_stack(to, stack) {
        let left = match back_to {
            Some(holder) => host.give_doll_stack(holder, left),
            None => Some(left),
        };
        if let Some(left) = left {
            let _ = crate::worn::put_back(host, to, &left) || host.give_doll_stack(to, left).is_none();
        }
    }
    true
}

static GUIGNOLS: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);
struct CloneOf {
    dimension: String,
    of: u64,
    n: u32,
}

static CLONES: LazyLock<Mutex<HashMap<u32, CloneOf>>> = LazyLock::new(Default::default);
pub(crate) const CLONE_HARM: f32 = 0.5;
const GUIGNOL_RANGE: f64 = 16.0;

pub(crate) fn note_guignol(id: u32, on: bool) {
    if let Ok(mut g) = GUIGNOLS.lock() {
        if on {
            g.insert(id);
        } else {
            g.remove(&id);
        }
    }
}

pub(crate) fn is_guignol(id: u32) -> bool {
    GUIGNOLS.lock().is_ok_and(|g| g.contains(&id))
}

pub(crate) fn is_clone(id: u32) -> bool {
    CLONES.lock().is_ok_and(|c| c.contains_key(&id)) || crate::summons::is(id)
}

pub(crate) fn clone_gone(id: u32) {
    CLONES.lock().ok().map(|mut c| c.remove(&id));
}

fn clone_name(k: &Known, n: u32) -> String {
    let base = if k.nickname.is_empty() { k.doll.name.to_owned() } else { k.nickname.clone() };
    format!("{base}-{n}")
}

fn next_clone_number(of: u64) -> u32 {
    let taken: HashSet<u32> = CLONES.lock().map(|c| c.values().filter(|c| c.of == of).map(|c| c.n).collect()).unwrap_or_default();
    (1..).find(|n| !taken.contains(n)).unwrap_or(1)
}

fn copy_into(from: &crate::DollData, to: &mut crate::DollData, name: String) {
    to.mode = from.mode;
    to.hostile = from.hostile;
    to.enabled = from.enabled;
    to.favour = from.favour;
    to.form_level = from.form_level;
    to.form = from.form.clone();
    to.baubles = from.baubles.clone();
    to.nickname = name;
    to.phantom = true;
    to.copy_of = from.tag;
}

fn with_tag(tag: u64) -> Option<u32> {
    crate::TAGS.lock().ok().and_then(|t| t.iter().find(|(_, g)| **g == tag).map(|(id, _)| *id))
}

pub(crate) fn copy_of(id: u32) -> u64 {
    CLONES.lock().ok().and_then(|c| c.get(&id).map(|c| c.of)).unwrap_or(0)
}

pub(crate) fn original_mode(id: u32) -> Option<u8> {
    crate::seen(original_of(id)?).map(|s| s.mode)
}

pub(crate) fn original_of(id: u32) -> Option<u32> {
    let tag = CLONES.lock().ok()?.get(&id)?.of;
    with_tag(tag)
}

pub(crate) fn clone_back(id: u32, data: &crate::DollData, dimension: &str) -> bool {
    if data.copy_of == 0 {
        return false;
    }
    let n = data.nickname.rsplit_once('-').and_then(|(_, n)| n.parse().ok()).unwrap_or_else(|| next_clone_number(data.copy_of));
    CLONES.lock().ok().map(|mut c| c.insert(id, CloneOf { dimension: dimension.to_owned(), of: data.copy_of, n }));
    true
}

fn clone_tick(host: &mut dyn ServerHost) {
    let all: Vec<(u32, u64, u32)> = CLONES.lock().map(|c| c.iter().map(|(id, c)| (*id, c.of, c.n)).collect()).unwrap_or_default();
    for (id, tag, n) in all {
        let Some(of) = with_tag(tag) else { continue };
        let original = crate::known(of).filter(|_| host.entity(of).is_some() && DOLL.has(host, Holder::Entity(of)).unwrap_or(false));
        let Some(k) = original else { continue };
        let holder = Holder::Entity(id);
        if !DOLL.has(host, holder).unwrap_or(false) {
            continue;
        }
        let from = DOLL.get(host, Holder::Entity(of)).unwrap_or_default();
        let mut data = DOLL.get(host, holder).unwrap_or_default();
        let before = data.clone();
        copy_into(&from, &mut data, clone_name(&k, n));
        if data != before {
            crate::remember(id, k.doll, &data);
            crate::tell_state(id, &data);
            let _ = crate::worn::save(host, holder, data);
        }
    }
}

fn sync_world(host: &mut dyn ServerHost) {
    let world = host.world_dir();
    let Ok(mut s) = STATE.lock() else { return };
    if s.world == world {
        return;
    }
    s.serial.clear();
    s.snapshot.clear();
    s.missing.clear();
    s.fallen.clear();
    s.woken = world.as_deref().map(crate::tend_keep::read_woken).unwrap_or_default();
    s.world = world;
}

fn woken_here(player: u128) -> bool {
    STATE.lock().is_ok_and(|s| s.woken.contains(&player))
}

fn wake_here(player: u128) {
    let Ok(mut s) = STATE.lock() else { return };
    if s.woken.insert(player)
        && let Some(world) = s.world.clone()
    {
        crate::tend_keep::write_woken(&world, &s.woken);
    }
}

fn recorded(host: &dyn ServerHost, player: u128) -> Option<ItemStack> {
    let mut s = STATE.lock().ok()?;
    if s.record.is_none() {
        s.record = Some(crate::tend_keep::read_record(&host.instance_dir()));
    }
    let c = s.record.as_ref()?.get(&player)?.clone();
    ItemStack::decode(&Tag::Compound(c)).filter(|st| st.item == ALICE_ITEM)
}

fn record_tick(host: &dyn ServerHost) {
    let Ok(mut s) = STATE.lock() else { return };
    let now: Vec<(u128, Compound)> = s
        .snapshot
        .iter()
        .filter(|(p, _)| s.woken.contains(p))
        .map(|(p, st)| (*p, st.encode()))
        .filter(|(p, c)| s.recorded.get(p) != Some(c))
        .collect();
    if now.is_empty() {
        return;
    }
    let instance = host.instance_dir();
    let mut all = match s.record.take() {
        Some(r) => r,
        None => crate::tend_keep::read_record(&instance),
    };
    for (p, c) in &now {
        all.insert(*p, c.clone());
    }
    if crate::tend_keep::write_record(&instance, &all) {
        for (p, c) in now {
            s.recorded.insert(p, c);
        }
    }
    s.record = Some(all);
}

pub(crate) const HEART_MAX: f32 = 350.0;
const HEART_DRY_FILL: f32 = 120.0;
const HEART_FILL: f32 = 2.0;
const HEART_WAIT: u8 = 3;
const HEART_DRY_WAIT: u8 = 3;
const HEART_DRY_UNTIL: f32 = HEART_MAX * 0.7;
const SHOT_PE: f32 = 1.0;
const SHOT_DAMAGE: f32 = 3.0;
const SHOT_WAIT: u64 = 30;
const CHARGE_TICKS: u32 = 100;
const CHARGE_PE: f32 = HEART_MAX / 7.0 / CHARGE_TICKS as f32;
const CHARGE_POWER: f32 = 5.0;
const CHARGE_FULL: f32 = 1.3;

static CHARGING: LazyLock<Mutex<HashMap<u128, u32>>> = LazyLock::new(Default::default);
static RELEASED: LazyLock<Mutex<Vec<u128>>> = LazyLock::new(Default::default);

fn charge_power(paid: u32) -> f32 {
    let full = if paid >= CHARGE_TICKS { CHARGE_FULL } else { 1.0 };
    (1.0 + (CHARGE_POWER - 1.0) * paid.min(CHARGE_TICKS) as f32 / CHARGE_TICKS as f32) * full
}

pub(crate) fn charge(player: u128, data: &[u8]) {
    if data.first() == Some(&1) {
        if let Ok(mut c) = CHARGING.lock() { c.entry(player).or_insert(0); }
    } else {
        RELEASED.lock().ok().map(|mut r| if r.len() < 64 { r.push(player) });
    }
}

fn charge_tick(host: &mut dyn ServerHost, tick: u64) {
    let players: Vec<u128> = CHARGING.lock().map(|c| c.keys().copied().collect()).unwrap_or_default();
    for player in players {
        if !worn_by(player) {
            CHARGING.lock().ok().map(|mut c| c.remove(&player));
            continue;
        }
        let paid = CHARGING.lock().ok().and_then(|c| c.get(&player).copied()).unwrap_or(0);
        let paid = if paid < CHARGE_TICKS && spend(player, CHARGE_PE) { paid + 1 } else { paid };
        CHARGING.lock().ok().map(|mut c| c.insert(player, paid));
        if tick % 5 == 0 {
            let share = paid * 100 / CHARGE_TICKS;
            let text = if paid >= CHARGE_TICKS { "Danmaku charged: 100%".to_owned() } else { format!("Danmaku charging: {share}%") };
            host.action_bar(player, Text::literal(text));
        }
    }
}
const SHOT_EFFECT: i32 = 100;
const SHOT_STREAK_GAP: u64 = 120;
const SHOT_STEAL: f32 = 2.0;
static SHOT_LAST: LazyLock<Mutex<HashMap<u128, u64>>> = LazyLock::new(Default::default);
static SHOT_STREAK: LazyLock<Mutex<HashMap<u128, (u32, u64)>>> = LazyLock::new(Default::default);
const SHOT_SPEED: f64 = 0.9;
const SHOT_LIFE: i32 = 60;
const FIGHT_SIGHT: f64 = 32.0;
const FIGHT_REACH: f64 = 4.5;
const FIGHT_LUNGE: f64 = 16.0;
pub(crate) const PACK_SLOTS: usize = 54 + 8;
pub(crate) const PACK_STACK: u32 = 128 + 2 * 8;

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
static PHANTOM_IDS: LazyLock<Mutex<HashMap<u32, (u128, bool)>>> = LazyLock::new(Default::default);

pub(crate) fn blink(host: &mut dyn ServerHost, player: u128, stack: &mod_api::ItemStack) -> bool {
    if !ItemStack::from_game(host, stack).is_some_and(|s| is_hers(&s)) {
        return false;
    }
    let Some(id) = STATE.lock().ok().and_then(|s| s.phantoms.get(&player).map(|ph| ph.id)) else { return false };
    let Some(p) = host.server_players().into_iter().find(|p| p.uuid == player) else { return false };
    let Some(level) = host.level(&p.dimension) else { return false };
    let (yaw, pitch) = (f64::from(p.yaw).to_radians(), f64::from(p.pitch).to_radians());
    let dir = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
    let eye = [p.position[0], p.position[1] + f64::from(p.eye_height), p.position[2]];
    let far = [0, 1, 2].map(|i| eye[i] + dir[i] * PHANTOM_RANGE);
    let hit = level.clip(host, eye, far, mod_api::ClipBlock::Collider, mod_api::ClipFluid::None).filter(|h| !h.miss && !h.world_border);
    let at = match hit {
        Some(h) if h.face == mod_api::BlockFace::Up => [h.location[0], f64::from(h.block[1]) + 1.0, h.location[2]],
        Some(h) => [h.location[0] - dir[0] * 0.5, h.location[1] - dir[1] * 0.5 - 0.5, h.location[2] - dir[2] * 0.5],
        None => far,
    };
    if !crate::teleport_mob(host, &p.dimension, id, at) {
        return false;
    }
    crate::player_sound(host, &p.dimension, "minecraft:entity.enderman.teleport", at, 0.5, 1.6);
    true
}

pub(crate) fn is_phantom(id: u32) -> bool {
    PHANTOM_IDS.lock().is_ok_and(|p| p.contains_key(&id))
}

pub(crate) fn phantom_harm(id: u32, amount: f32) -> Option<f32> {
    let (owner, fighter) = PHANTOM_IDS.lock().ok()?.get(&id).copied()?;
    if !fighter {
        return Some(0.0);
    }
    let level = level_of(owner);
    let real = crate::damage_after_armour(amount, VIRTUAL_ARMOUR, VIRTUAL_TOUGHNESS) * (1.0 - VIRTUAL_PROTECTION);
    let body = goals::levelled_health(goals::DOLL_HEALTH, level);
    Some(real * body / pool(level))
}

const VIRTUAL_ARMOUR: f32 = 20.0 + 4.0 * 1.0;
const VIRTUAL_TOUGHNESS: f32 = 4.0 * (3.0 + 1.0);
const VIRTUAL_PROTECTION: f32 = 0.8;
pub(crate) fn pool(_level: u32) -> f32 {
    40.0
}


pub(crate) fn level_of(_owner: u128) -> u32 {
    0
}


pub(crate) fn ask(player: u128, doll_only: bool) {
    if let Ok(mut s) = STATE.lock()
        && s.asked.len() < 64
    {
        s.asked.push((player, doll_only));
    }
}

pub(crate) fn acted(player: u128, data: &[u8]) {
    if let Some(act) = crate::tend_ui::decode_act(data)
        && let Ok(mut s) = STATE.lock()
        && s.acts.len() < 64
    {
        s.acts.push((player, act));
    }
}

pub(crate) fn fire(player: u128) {
    if let Ok(mut s) = STATE.lock()
        && s.fires.len() < 64
    {
        s.fires.push(player);
    }
}

static TICKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn named(host: &mut dyn ServerHost, player: u128, alice: u32) {
    let Some(p) = host.server_players().into_iter().find(|p| p.uuid == player) else { return };
    if !chosen(&p.name) {
        return;
    }
    let holder = Holder::Entity(alice);
    if !DOLL.has(host, holder).unwrap_or(false) {
        return;
    }
    let data = DOLL.get(host, holder).unwrap_or_default();
    let Some(doll) = crate::doll_of(host, alice) else { return };
    if doll.name != goals::ALICE || data.owner != player {
        return;
    }
    let Some(dimension) = host.entity(alice).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned()) else { return };
    let k = Known {
        doll,
        owner: player,
        items: goals::inventory(alice).unwrap_or_else(|| data.items.clone()),
        baubles: data.baubles.clone(),
        extensions: data.extensions.clone(),
        favour: data.favour,
        form_level: data.form_level,
        trades: data.trades.clone(),
        filter: data.filter.clone(),
        whitelist: data.whitelist,
        nickname: String::new(),
        tag: data.tag,
    };
    let post = posts::post_of(host, alice, &data);
    let mut stacks = posts::belongings_at(&k, post.as_ref());
    if stacks.is_empty() {
        return;
    }
    let serial = {
        let Ok(mut s) = STATE.lock() else { return };
        let serial = s.serial.get(&player).copied().unwrap_or(0) + 1;
        s.serial.insert(player, serial);
        serial
    };
    let woke = stacks.remove(0);
    let first = marked(recorded(host, player).unwrap_or(woke), serial);
    wake_here(player);
    STATE.lock().ok().map(|mut s| s.snapshot.insert(player, first.clone()));
    stacks.insert(0, first);
    posts::let_go(host, alice);
    crate::forget(alice);
    crate::remove_entity(host, &dimension, alice);
    host.close_menu(player);
    crate::give_or_drop(host, &p, stacks);
    host.tell(player, Text::literal("Alice Doll : Wherever you go, I go."));
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Where {
    Slot(i32),
    Back,
}

fn slot_place(player: u128, w: Where) -> Option<ItemPlace> {
    match w {
        Where::Slot(slot) => Some(ItemPlace::PlayerSlot { player, slot }),
        Where::Back => None,
    }
}

fn carried(host: &mut dyn ServerHost, player: u128) -> Vec<(Where, ItemStack, u64)> {
    let mut found: Vec<(Where, ItemStack, u64)> = host
        .player_stacks(player)
        .into_iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let s = s?;
            let serial = serial_of(&s)?;
            let slot = if i == 36 { -106 } else { i as i32 };
            Some((Where::Slot(slot), s, serial))
        })
        .collect();
    if let Some(s) = crate::worn::tend_on_back(host, player)
        && let Some(serial) = serial_of(&s)
    {
        found.push((Where::Back, s, serial));
    }
    found
}

fn take(host: &mut dyn ServerHost, player: u128, w: Where) -> bool {
    let Some(place) = slot_place(player, w) else { return false };
    let Some(stack) = place.stack(host) else { return false };
    let resource = ItemResource::of(&stack);
    host.transaction(|host, tx| if place.extract(host, tx, &resource, 1) == 1 { Ok(()) } else { Err(()) }).is_ok()
}

fn replace(host: &mut dyn ServerHost, player: u128, w: Where, stack: &ItemStack) -> bool {
    if w == Where::Back {
        return crate::worn::put_back(host, player, stack);
    }
    let Some(place) = slot_place(player, w) else { return false };
    let Some(game) = stack.to_game(host) else { return false };
    let resource = ItemResource::of(&game);
    host.transaction(|host, tx| if place.exchange(host, tx, &resource, 1) == 1 { Ok(()) } else { Err(()) }).is_ok()
}

impl Mod {
    pub(crate) fn tend_tick(&self, host: &mut dyn ServerHost) {
        let tick = TICKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        crate::tend_lance::tick(host);
        for (player, stance) in crate::tend_lance::take_told() {
            crate::send_doll_packet(host, player, crate::net::TEND_STANCE, &[stance]);
        }
        let asked: Vec<(u128, bool)> = STATE.lock().map(|mut s| std::mem::take(&mut s.asked)).unwrap_or_default();
        for (player, doll_only) in asked {
            if !carried(host, player).iter().any(|(w, ..)| *w == Where::Back) {
                crate::worn::ask(player, doll_only);
                continue;
            }
            let sneaking = host.player(player).is_some_and(|p| p.is_secondary_use_active(host) == Some(true));
            if doll_only || !sneaking || !crate::worn::beside_backpack(host, player) {
                if host.menu_contents(player).is_some() {
                    host.close_menu(player);
                }
                self.open_tend_panel(host, player);
            }
        }
        scan_tick(host);
        let acts = STATE.lock().map(|mut s| std::mem::take(&mut s.acts)).unwrap_or_default();
        for (player, act) in acts {
            self.tend_act(host, player, act);
        }
        let fires = STATE.lock().map(|mut s| std::mem::take(&mut s.fires)).unwrap_or_default();
        for player in fires {
            self.fire_worn(host, player, 1.0);
        }
        charge_tick(host, tick);
        let released = RELEASED.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default();
        for player in released {
            match CHARGING.lock().ok().and_then(|mut c| c.remove(&player)) {
                Some(paid) if paid > 0 => self.fire_worn(host, player, charge_power(paid)),
                _ => self.fire_worn(host, player, 1.0),
            }
        }
        fly(host);
        hold_hunger(host);
        flight_tick(host, tick);
        if tick % 20 != 0 {
            return;
        }
        sync_world(host);
        let players = host.server_players();
        if let Ok(mut c) = CREATIVE.lock() {
            *c = players.iter().filter(|p| p.game_mode == 1).map(|p| p.uuid).collect();
        }
        for p in &players {
            let mine = chosen(&p.name);
            if mine || tick % 100 == 0 {
                self.keep_bound(host, p);
            }
            if mine || STATE.lock().is_ok_and(|s| s.phantoms.contains_key(&p.uuid)) {
                self.keep_phantom(host, p);
            }
            if STATE.lock().is_ok_and(|s| s.packs.contains_key(&p.uuid)) {
                self.keep_pack(host, p);
            }
            if mine {
                fill_heart(p.uuid);
                self.keep_body(host, p, tick);
            }
        }
        clone_tick(host);
        record_tick(host);
        hostile_dolls(host);
        let viewing: Vec<u128> = STATE.lock().map(|s| s.viewing.iter().copied().collect()).unwrap_or_default();
        if tick % 100 == 0 {
            for player in viewing {
                send_view(host, player);
            }
        }
        let online: HashSet<u128> = players.iter().map(|p| p.uuid).collect();
        let gone: Vec<(u32, String)> = STATE
            .lock()
            .map(|mut s| {
                let left: Vec<u128> = s.phantoms.keys().copied().filter(|o| !online.contains(o)).collect();
                left.into_iter().filter_map(|o| s.phantoms.remove(&o)).map(|ph| (ph.id, ph.dimension)).collect()
            })
            .unwrap_or_default();
        for (id, dimension) in gone {
            drop_phantom(host, id, &dimension);
        }
        let ids: Vec<u32> = PHANTOM_IDS.lock().map(|p| p.keys().copied().collect()).unwrap_or_default();
        let mut wearers = Vec::new();
        for p in &players {
            if chosen(&p.name)
                && carried(host, p.uuid).iter().any(|(w, ..)| *w == Where::Back)
                && let Ok(id) = u32::try_from(p.entity_id)
            {
                let flying = host.player(p.uuid).and_then(|q| q.entity().tags(host)).unwrap_or_default().iter().any(|t| t == ASSAULT_TAG);
                wearers.push(if flying { id | FLYING_BIT } else { id });
            }
        }
        let mut bytes = (ids.len() as u16).to_le_bytes().to_vec();
        bytes.extend(ids.iter().flat_map(|id| id.to_le_bytes()));
        bytes.extend(wearers.iter().flat_map(|id| id.to_le_bytes()));
        for p in &players {
            crate::send_doll_packet(host, p.uuid, crate::net::TEND, &bytes);
            if chosen(&p.name) {
                let pe = heart(p.uuid).pe.floor() as u16;
                let (fe, cap) = body(p.uuid);
                let mut out = pe.to_le_bytes().to_vec();
                out.extend((HEART_MAX as u16).to_le_bytes());
                out.extend(fe.to_le_bytes());
                out.extend(cap.to_le_bytes());
                out.extend((level_of(p.uuid) as u16).to_le_bytes());
                out.push(u8::from(heart(p.uuid).dry));
                crate::send_doll_packet(host, p.uuid, crate::net::TEND_PE, &out);
            }
        }
    }

    fn fire_worn(&self, host: &mut dyn ServerHost, player: u128, power: f32) {
        let Some(p) = host.server_players().into_iter().find(|p| p.uuid == player) else { return };
        if !chosen(&p.name) || !carried(host, player).iter().any(|(w, ..)| *w == Where::Back) {
            return;
        }
        let now = TICKS.load(std::sync::atomic::Ordering::Relaxed);
        let charged = power > 1.0;
        if !charged && SHOT_LAST.lock().ok().and_then(|l| l.get(&player).copied()).is_some_and(|t| now < t + SHOT_WAIT) {
            return;
        }
        if !charged && !spend(player, SHOT_PE) {
            host.action_bar(player, Text::literal("Alice Doll : my heart is empty, give it a moment"));
            return;
        }
        let (yaw, pitch) = (f64::from(p.yaw).to_radians(), f64::from(p.pitch).to_radians());
        let dir = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
        let eye = [p.position[0], p.position[1] + f64::from(p.eye_height), p.position[2]];
        let target = aimed_at(host, &p, eye, dir);
        let from = u32::try_from(p.entity_id).unwrap_or(0);
        let at = [eye[0] + dir[0] * 0.8, eye[1] + dir[1] * 0.8 - 0.2, eye[2] + dir[2] * 0.8];
        STATE.lock().ok().map(|mut s| s.bullets.push(Bullet { dimension: p.dimension.clone(), at, dir, target, age: 0, from, owner: player, power }));
        SHOT_LAST.lock().ok().map(|mut l| l.insert(player, now));
        crate::player_sound(host, &p.dimension, "minecraft:entity.arrow.shoot", p.position, 0.6, 1.6);
    }

    fn fight(&self, host: &mut dyn ServerHost, owner: u128, id: u32) {
        let Some(e) = host.entity(id) else { return };
        let (Some(at), Some(level)) = (e.position(host), e.level(host)) else { return };
        let dimension = level.dimension_id().to_owned();
        let ward = host.player(owner).map(|p| p.entity());
        let hit_by = ward.and_then(|w| host.living(w)).and_then(|w| w.last_attacker(host)).map(|a| a.id());
        let eye = [at[0], at[1] + 0.8, at[2]];
        let foe = level
            .entities_in(host, at.map(|v| v - FIGHT_SIGHT), at.map(|v| v + FIGHT_SIGHT))
            .unwrap_or_default()
            .into_iter()
            .filter(|f| {
                f.id() != id
                    && (f.classification(host) == Some(mod_api::MobCategory::Monster)
                        || f.kind(host).is_some_and(|k| k.id(host).starts_with("thmobs:"))
                        || struck_golem(owner, f.id()))
            })
            .filter(|f| host.living(*f).and_then(|l| l.health(host)).is_some_and(|h| h > 0.0))
            .filter(|f| crate::known(f.id()).is_none())
            .filter_map(|f| {
                let p = f.position(host)?;
                Some((f, (0..3).map(|i| (p[i] - at[i]).powi(2)).sum::<f64>().sqrt(), p))
            })
            .filter(|(_, _, p)| in_sight(host, level, eye, *p))
            .map(|(f, far, p)| {
                let after_ward = hit_by == Some(f.id())
                    || ward.is_some_and(|w| host.mob(f).and_then(|m| m.target(host)).is_some_and(|t| t.entity().id() == w.id()));
                (f, far, p, after_ward)
            })
            .min_by(|a, b| foe_order((a.3, a.1), (b.3, b.1)));
        let Some((foe, distance, there, _)) = foe else { return };
        let rise = there[1] - at[1];
        goals::set_tend_foe(id, foe.id());
        let dir = {
            let d = [there[0] - at[0], 0.0, there[2] - at[2]];
            let len = (d[0] * d[0] + d[2] * d[2]).sqrt().max(1e-6);
            [d[0] / len, 0.0, d[2] / len]
        };
        if distance <= FIGHT_REACH {
            foe.hurt(host, "minecraft:mob_attack", crate::tend_lance::DAMAGE, None, Some(e));
            crate::tend_lance::pound(&dimension, foe.id(), dir);
            if let Some(living) = host.living(foe)
                && let Some(key) = host.effect_key("minecraft:slowness")
            {
                living.add_effect(host, &mod_api::ActiveEffect::new(key, 60, 1, false, true, true));
            }
            goals::mark_swing(id);
            crate::player_sound(host, &dimension, "minecraft:block.anvil.land", at, 0.4, 1.6);
        } else if distance <= FIGHT_LUNGE {
            let gap = ((distance - FIGHT_REACH + 1.0) * 0.28).clamp(0.6, 1.8);
            let up = (rise * 0.16).clamp(0.3, 1.2);
            let _ = e.set_velocity(host, [dir[0] * gap, up, dir[2] * gap]);
            goals::mark_swing(id);
        } else if spend(owner, SHOT_PE) {
            let from = [at[0], at[1] + 0.8, at[2]];
            let aim = {
                let d = [there[0] - from[0], there[1] + 0.5 - from[1], there[2] - from[2]];
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
                [d[0] / len, d[1] / len, d[2] / len]
            };
            STATE.lock().ok().map(|mut s| s.bullets.push(Bullet { dimension, at: from, dir: aim, target: Some(foe.id()), age: 0, from: id, owner, power: 1.0 }));
            goals::mark_swing(id);
        }
    }

    fn keep_bound(&self, host: &mut dyn ServerHost, p: &PlayerView) {
        let found = carried(host, p.uuid);
        let named = chosen(&p.name);
        if named && !woken_here(p.uuid) && !found.is_empty() {
            wake_here(p.uuid);
        }
        let chosen = named && woken_here(p.uuid);
        let current = STATE.lock().ok().and_then(|s| s.serial.get(&p.uuid).copied());
        let current = match current {
            Some(c) => Some(c),
            None if chosen => {
                let best = found.iter().map(|(_, _, s)| *s).max();
                if let Some(b) = best {
                    STATE.lock().ok().map(|mut s| s.serial.insert(p.uuid, b));
                }
                best
            }
            None => None,
        };
        let mut kept: Option<(Where, ItemStack)> = None;
        for (w, stack, serial) in found {
            let theirs = chosen && Some(serial) == current && kept.is_none();
            if theirs {
                kept = Some((w, stack));
            } else {
                take(host, p.uuid, w);
            }
        }
        if !chosen {
            return;
        }
        let Ok(mut s) = STATE.lock() else { return };
        if let Some((_, stack)) = kept {
            s.snapshot.insert(p.uuid, stack);
            s.missing.remove(&p.uuid);
            return;
        }
        let Some(snapshot) = s.snapshot.get(&p.uuid).cloned() else { return };
        let on_cursor = host
            .player(p.uuid)
            .and_then(|pl| pl.container_menu(host))
            .and_then(|menu| ItemPlace::PlayerCursor { menu }.stack(host))
            .and_then(|g| ItemStack::from_game(host, &g))
            .is_some_and(|st| is_hers(&st));
        if p.health <= 0.0 || on_cursor {
            return;
        }
        let missing = s.missing.entry(p.uuid).or_insert(0);
        *missing += 1;
        if *missing < MISSING_SECONDS {
            return;
        }
        s.missing.remove(&p.uuid);
        let serial = current.unwrap_or(0) + 1;
        s.serial.insert(p.uuid, serial);
        let back = marked(snapshot, serial);
        s.snapshot.insert(p.uuid, back.clone());
        drop(s);
        if give_first(host, p.uuid, back).is_none() {
            host.action_bar(p.uuid, Text::literal("Alice Doll : I came back to you"));
        }
    }

    fn keep_phantom(&self, host: &mut dyn ServerHost, p: &PlayerView) {
        let hotbar = carried(host, p.uuid).into_iter().find_map(|(w, stack, _)| match w {
            Where::Slot(slot) if (0..9).contains(&slot) => Some((slot, stack)),
            _ => None,
        });
        let fallen = {
            let Ok(mut s) = STATE.lock() else { return };
            match s.fallen.get_mut(&p.uuid) {
                Some(left) if *left > 0 => {
                    *left -= 1;
                    true
                }
                Some(_) => {
                    s.fallen.remove(&p.uuid);
                    false
                }
                None => false,
            }
        };
        let old = STATE.lock().ok().and_then(|mut s| {
            let keep = s.phantoms.get(&p.uuid).is_some_and(|ph| {
                hotbar.is_some() && !fallen && p.health > 0.0 && ph.dimension == p.dimension && p.game_mode != 3
            });
            if keep { None } else { s.phantoms.remove(&p.uuid) }
        });
        if let Some(ph) = old {
            self.write_back(host, p.uuid, ph.id);
            drop_phantom(host, ph.id, &ph.dimension);
        }
        let Some((slot, stack)) = hotbar else { return };
        if fallen || p.health <= 0.0 || p.game_mode == 3 {
            return;
        }
        let fighter = slot == 0;
        let present = STATE.lock().ok().and_then(|s| s.phantoms.get(&p.uuid).map(|ph| ph.id));
        if let Some(id) = present {
            let near = host
                .entity(id)
                .and_then(|e| e.position(host))
                .is_some_and(|at| (0..3).map(|i| (at[i] - p.position[i]).powi(2)).sum::<f64>() < PHANTOM_RANGE * PHANTOM_RANGE);
            if near {
                PHANTOM_IDS.lock().ok().map(|mut ids| ids.insert(id, (p.uuid, fighter)));
                STATE.lock().ok().map(|mut s| s.phantoms.get_mut(&p.uuid).map(|ph| ph.fighter = fighter));
                self.write_back(host, p.uuid, id);
                if fighter {
                    self.fight(host, p.uuid, id);
                }
                return;
            }
            self.write_back(host, p.uuid, id);
            drop_phantom(host, id, &p.dimension);
            STATE.lock().ok().map(|mut s| s.phantoms.remove(&p.uuid));
        }
        let yaw = f64::from(p.yaw).to_radians();
        let at = [p.position[0] + yaw.sin() * 1.2, p.position[1], p.position[2] - yaw.cos() * 1.2];
        let mut pack = crate::items_in(&stack, PACK_SLOTS);
        if let Some(out) = seat_lance(&mut pack) {
            host.give_doll_stack(p.uuid, out);
        }
        let Some(id) = crate::spawn_doll(host, p.uuid, &p.dimension, at, &stack, move |d| {
            d.phantom = true;
            d.mode = goals::FOLLOW;
            d.items = pack;
        }) else {
            return;
        };
        PHANTOM_IDS.lock().ok().map(|mut ids| ids.insert(id, (p.uuid, fighter)));
        STATE.lock().ok().map(|mut s| s.phantoms.insert(p.uuid, Phantom { id, dimension: p.dimension.clone(), fighter }));
    }

    fn open_off_back(&self, host: &mut dyn ServerHost, p: &PlayerView, what: OffBack) {
        let Some((_, stack, _)) = carried(host, p.uuid).into_iter().find(|(w, ..)| *w == Where::Back) else { return };
        if let Some((id, dimension, _)) = STATE.lock().ok().and_then(|mut s| s.packs.remove(&p.uuid)) {
            self.write_back(host, p.uuid, id);
            drop_phantom(host, id, &dimension);
        }
        let yaw = f64::from(p.yaw).to_radians();
        let at = [p.position[0] + yaw.sin() * 0.8, p.position[1], p.position[2] - yaw.cos() * 0.8];
        let mut pack = crate::items_in(&stack, PACK_SLOTS);
        if let Some(out) = seat_lance(&mut pack) {
            host.give_doll_stack(p.uuid, out);
        }
        let Some(id) = crate::spawn_doll(host, p.uuid, &p.dimension, at, &stack, move |d| {
            d.phantom = true;
            d.mode = goals::STANDBY;
            d.items = pack;
        }) else {
            return;
        };
        PHANTOM_IDS.lock().ok().map(|mut ids| ids.insert(id, (p.uuid, false)));
        STATE.lock().ok().map(|mut s| s.packs.insert(p.uuid, (id, p.dimension.clone(), 0)));
        match what {
            OffBack::Alice => self.open_alice(host, p.uuid, id),
            OffBack::Pack => want(p.uuid, Want::Pack(id)),
            OffBack::Slots => want(p.uuid, Want::Slots(id)),
        }
    }

    pub(crate) fn open_wanted(&self, host: &mut dyn ServerHost, player: mod_api::PlayerRef) {
        let uuid = player.uuid();
        let Some(mut w) = WANTED.lock().ok().and_then(|mut q| q.remove(&uuid)) else { return };
        let tell = |host: &mut dyn ServerHost, text: &str| host.action_bar(uuid, Text::literal(format!("Alice Doll : {text}")));
        let id = match w.what {
            Want::Ender => {
                self.open_ender(host, uuid, player.entity().id());
                return;
            }
            Want::Pack(id) | Want::Menu(id) | Want::Slots(id) => id,
        };
        let id = match with_tag(w.tag).filter(|_| w.tag != 0 && host.entity(id).is_none()).filter(|n| host.entity(*n).is_some()) {
            Some(back) => {
                w.what = match w.what {
                    Want::Slots(_) => Want::Slots(back),
                    Want::Menu(_) => Want::Menu(back),
                    _ => Want::Pack(back),
                };
                back
            }
            None => id,
        };
        let here = player.level(host).map(|l| l.dimension_id().to_owned());
        let there = host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned());
        if there.is_none() {
            if w.until > std::time::Instant::now() {
                if let Ok(mut q) = WANTED.lock() { q.entry(uuid).or_insert(w); }
            } else {
                tell(host, "that doll wouldn't load");
            }
            return;
        }
        if here != there {
            tell(host, "that doll is in another dimension: use Bring here first");
            return;
        }
        match w.what {
            Want::Slots(_) => self.open_tend_slots(host, uuid, id),
            Want::Menu(_) => self.open_panel(host, uuid, id),
            _ => self.open_inventory(host, uuid, id),
        }
        let open = [&crate::OPEN, &crate::BAUBLE_OPEN].iter().any(|o| o.lock().is_ok_and(|o| o.get(&uuid).is_some_and(|(d, _)| *d == id)))
            || crate::panel::open_of(uuid).is_some_and(|(_, d)| d == id);
        if open {
            return;
        }
        w.tries += 1;
        if w.tries < OPEN_TRIES {
            if let Ok(mut q) = WANTED.lock() { q.entry(uuid).or_insert(w); }
        } else {
            tell(host, "those things wouldn't open: is another doll's screen open?");
        }
    }

    fn open_tend_slots(&self, host: &mut dyn ServerHost, player: u128, id: u32) {
        if crate::BAUBLE_OPEN.lock().is_ok_and(|o| o.contains_key(&player)) && host.menu_contents(player).is_none() {
            crate::BAUBLE_OPEN.lock().ok().map(|mut o| o.remove(&player));
        }
        if !crate::DOLL.has(host, Holder::Entity(id)).unwrap_or(false) {
            return;
        }
        let Some(window) = crate::doll_menu::open_slots(host, player, id, Text::literal("Baubles, then chips")) else { return };
        crate::BAUBLE_OPEN.lock().ok().map(|mut open| open.insert(player, (id, window)));
    }

    fn keep_pack(&self, host: &mut dyn ServerHost, p: &PlayerView) {
        let Some((id, dimension, age)) = STATE.lock().ok().and_then(|s| s.packs.get(&p.uuid).cloned()) else { return };
        let open = crate::OPEN.lock().is_ok_and(|o| o.get(&p.uuid).is_some_and(|(d, _)| *d == id))
            || crate::ALICE_OPEN.lock().is_ok_and(|a| a.get(&p.uuid).is_some_and(|panel| panel.alice == id))
            || crate::doll_menu::backs(id);
        self.write_back(host, p.uuid, id);
        if (open || age < 2) && p.health > 0.0 && dimension == p.dimension {
            STATE.lock().ok().map(|mut s| s.packs.get_mut(&p.uuid).map(|e| e.2 = age + 1));
            return;
        }
        STATE.lock().ok().map(|mut s| s.packs.remove(&p.uuid));
        drop_phantom(host, id, &dimension);
    }

    fn write_back(&self, host: &mut dyn ServerHost, owner: u128, id: u32) {
        let Some(k) = crate::known(id) else { return };
        let Some(stack) = posts::belongings_at(&k, None).into_iter().next() else { return };
        let Some(serial) = STATE.lock().ok().and_then(|s| s.serial.get(&owner).copied()) else { return };
        let stack = marked(stack, serial);
        let Some((w, now)) = carried(host, owner).into_iter().find(|(_, _, s)| *s == serial).map(|(w, s, _)| (w, s)) else { return };
        if now == stack {
            return;
        }
        if replace(host, owner, w, &stack) {
            STATE.lock().ok().map(|mut s| s.snapshot.insert(owner, stack));
        }
    }

    pub(crate) fn phantom_fell(&self, host: &mut dyn ServerHost, id: u32) -> bool {
        let Some((owner, _)) = PHANTOM_IDS.lock().ok().and_then(|p| p.get(&id).copied()) else { return false };
        let dimension = STATE.lock().ok().and_then(|mut s| {
            s.fallen.insert(owner, FALLEN_SECONDS);
            s.phantoms.remove(&owner).map(|ph| ph.dimension)
        });
        if let Some(dimension) = dimension {
            drop_phantom(host, id, &dimension);
        }
        host.action_bar(owner, Text::literal("Alice Doll : I'll be back in a little while"));
        true
    }

    pub(crate) fn phantom_clicked(&self, host: &mut dyn ServerHost, id: u32, player: u128) {
        if PHANTOM_IDS.lock().ok().and_then(|p| p.get(&id).copied()).is_some_and(|(owner, _)| owner == player) {
            self.open_tend_panel(host, player);
        }
    }

    pub(crate) fn open_tend_panel(&self, host: &mut dyn ServerHost, player: u128) {
        STATE.lock().ok().map(|mut s| s.viewing.insert(player));
        send_view(host, player);
    }

    fn tend_act(&self, host: &mut dyn ServerHost, player: u128, act: crate::tend_ui::Act) {
        use crate::tend_ui::Action;
        if act.action == Action::Close {
            STATE.lock().ok().map(|mut s| s.viewing.remove(&player));
            return;
        }
        let Some(p) = host.server_players().into_iter().find(|p| p.uuid == player) else { return };
        if !chosen(&p.name) || carried(host, player).is_empty() {
            return;
        }
        let tell = |host: &mut dyn ServerHost, text: &str| host.action_bar(player, Text::literal(format!("Alice Doll : {text}")));
        let known: HashSet<u32> = crate::KNOWN.lock().map(|k| k.keys().copied().collect()).unwrap_or_default();
        let ids: Vec<u32> = act.ids.iter().copied().filter(|id| known.contains(id) && !is_phantom(*id)).collect();
        let item_ids: Vec<u32> = act.ids.iter().copied().filter(|id| *id >= ITEM_ROW_BASE).collect();
        if act.action == Action::Here && !item_ids.is_empty() {
            let brought = item_ids.iter().filter(|&&r| bring_item(host, player, r)).count();
            tell(host, &format!("{brought} doll items brought to you"));
            if ids.is_empty() {
                send_view(host, player);
                return;
            }
        }
        let needs = !matches!(act.action, Action::Refresh | Action::Backpack | Action::Ender | Action::Slots | Action::Lance | Action::ToBack | Action::GuignolNear | Action::AliceMenu | Action::Scan);
        if needs && ids.is_empty() {
            tell(host, "tick some dolls first");
            send_view(host, player);
            return;
        }
        let away = |host: &mut dyn ServerHost| {
            STATE.lock().ok().map(|mut s| s.viewing.remove(&player));
            crate::send_doll_packet(host, player, crate::net::TEND_VIEW, &[]);
        };
        match act.action {
            Action::Close | Action::Refresh => {}
            Action::Scan => {
                WIDE.lock().ok().map(|mut w| *w = Some(std::time::Instant::now()));
                start_scan(&p);
                tell(host, "looking for dolls all round you");
            }
            Action::Standby | Action::Follow | Action::Patrol => {
                let mode = match act.action {
                    Action::Standby => goals::STANDBY,
                    Action::Follow => goals::FOLLOW,
                    _ => goals::PATROL,
                };
                for &id in &ids {
                    self.force(host, id, move |host, id, data| {
                        data.mode = mode;
                        if mode == goals::PATROL
                            && let Some(e) = host.entity(id)
                            && let (Some(at), Some(level)) = (e.position(host), e.level(host))
                        {
                            let dimension = level.dimension_id().to_owned();
                            data.anchor = crate::nearest_anchor(&dimension, data.owner, at);
                        }
                    });
                }
                tell(host, &format!("{} dolls: {}", ids.len(), crate::doing(mode)));
            }
            Action::AiOn | Action::AiOff => {
                let on = act.action == Action::AiOn;
                for &id in &ids {
                    self.force(host, id, move |_, _, data| data.enabled = on);
                }
                tell(host, &format!("{} dolls: work AI {}", ids.len(), if on { "on" } else { "off" }));
            }
            Action::HostileOn | Action::HostileOff => {
                let on = act.action == Action::HostileOn;
                for &id in &ids {
                    self.force(host, id, move |_, _, data| data.hostile = on);
                    if let Ok(mut seen) = crate::SEEN.lock()
                        && let Some(s) = seen.get_mut(&id)
                    {
                        s.hostile = on;
                    }
                }
                tell(host, &format!("{} dolls: {}", ids.len(), if on { "fully hostile" } else { "no longer hostile" }));
            }
            Action::Here => {
                for &id in &ids {
                    if let Some(s) = crate::seen(id)
                        && let Ok(mut f) = FROM.lock()
                    {
                        f.entry(id).or_insert((s.dimension.clone(), s.at));
                    }
                }
                self.recall(host, &p, ids.clone());
            }
            Action::Anchor => {
                for &id in &ids {
                    self.force(host, id, move |host, id, data| {
                        let Some(a) = data.anchor else { return };
                        let Some(dimension) = host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned()) else { return };
                        let spot = [f64::from(a[0]) + 0.5, f64::from(a[1]) + 1.0, f64::from(a[2]) + 0.5];
                        crate::teleport_mob(host, &dimension, id, spot);
                    });
                }
                tell(host, "they go to their anchors");
            }
            Action::Locate => {
                let names = owner_names(host);
                for &id in ids.iter().take(12) {
                    let Some(k) = crate::known(id) else { continue };
                    let owner = names.get(&k.owner).cloned().unwrap_or_else(|| "someone offline".to_owned());
                    let place = match crate::seen(id) {
                        Some(s) => format!("{} {:.0} {:.0} {:.0}", s.dimension, s.at[0], s.at[1], s.at[2]),
                        None => "not loaded".to_owned(),
                    };
                    host.tell(player, Text::literal(format!("{} ({owner}): {place}", crate::titled(k.doll.name, &k.nickname))));
                }
            }
            Action::Mine | Action::GiveNext => {
                let players: Vec<u128> = host.server_players().iter().map(|p| p.uuid).collect();
                for &id in &ids {
                    let Some(k) = crate::known(id) else { continue };
                    let to = if act.action == Action::Mine {
                        player
                    } else {
                        let at = players.iter().position(|&p| p == k.owner).map_or(0, |i| i + 1);
                        players[at % players.len().max(1)]
                    };
                    self.force(host, id, move |_, _, data| data.owner = to);
                }
                tell(host, if act.action == Action::Mine { "they are yours now" } else { "each goes to the next player" });
            }
            Action::Change => {
                let Some(next) = DOLLS.get(usize::from(act.kind)).filter(|d| !grown(d.name)) else { return };
                for &id in &ids {
                    self.force(host, id, move |host, id, data| {
                        data.form_level = crate::favour_level(data.favour).0.saturating_sub(crate::LEVELS_PER_FORM.saturating_sub(1));
                        if let Some(e) = host.entity(id) {
                            let _ = e.set_custom_name(host, Some(Text::literal(next.name)));
                        }
                        crate::remember(id, next, data);
                    });
                    if let Ok(mut known) = crate::KNOWN.lock()
                        && let Some(k) = known.get_mut(&id)
                    {
                        k.doll = next;
                    }
                }
                tell(host, &format!("{} dolls become {}", ids.len(), next.name));
            }
            Action::Rename => {
                let [id] = ids[..] else {
                    tell(host, "tick one doll for me to name");
                    send_view(host, player);
                    return;
                };
                let name = crate::clean_nickname(&act.text);
                if let Ok(mut known) = crate::KNOWN.lock()
                    && let Some(k) = known.get_mut(&id)
                {
                    k.nickname = name.clone();
                }
                self.force(host, id, move |_, _, data| data.nickname = name);
            }
            Action::Open => {
                away(host);
                let k = crate::known(ids[0]);
                let special = k.as_ref().is_some_and(|k| [crate::goals::YUKARI, crate::goals::SATORI, crate::goals::JOON].contains(&k.doll.name));
                let afar = crate::seen(ids[0]).is_some_and(|s| s.dimension != p.dimension);
                if afar && k.as_ref().is_some_and(|k| k.doll.name == crate::goals::YUKARI) {
                    crate::ask_gaps(host, player, p.entity_id as u32);
                } else if afar && k.as_ref().is_some_and(|k| k.doll.name == crate::goals::SATORI) {
                    crate::satori::used(player);
                } else if !k.is_some_and(|k| k.owner == player) {
                    if special {
                        crate::panel::ask(player, ids[0]);
                    } else {
                        crate::PENDING.lock().ok().map(|mut q| q.push((player, ids[0])));
                    }
                } else if afar {
                    tell(host, "that doll is in another dimension: use Bring here first");
                } else {
                    if host.entity(ids[0]).is_none() {
                        crate::posts::hold_for(host, ids[0]);
                        tell(host, "fetching that doll's things");
                    }
                    want(player, if special { Want::Menu(ids[0]) } else { Want::Pack(ids[0]) });
                }
                return;
            }
            Action::Drive => {
                away(host);
                crate::remote::start_free(host, player, ids[0]);
                return;
            }
            Action::SendBack => {
                let mut sent = 0;
                for &id in &ids {
                    let Some((to, spot)) = FROM.lock().ok().and_then(|mut f| f.remove(&id)) else { continue };
                    sent += 1;
                    self.force(host, id, move |host, id, _| {
                        if crate::teleport_mob(host, &to, id, spot) {
                            crate::stand_by(host, id, &to, spot);
                        }
                    });
                }
                tell(host, &if sent == 0 { "they haven't been brought anywhere".to_owned() } else { format!("{sent} dolls go back where they came from") });
            }
            Action::ToBack => {
                let found = carried(host, player);
                if found.iter().any(|(w, ..)| *w == Where::Back) {
                    if let Some(her) = crate::worn::take_tend_off(host, player) {
                        if let Some(left) = host.give_doll_stack(player, her) {
                            let _ = crate::worn::put_tend_back(host, player, &left);
                            tell(host, "your inventory has no room for me");
                        } else {
                            away(host);
                            tell(host, "off your back");
                            return;
                        }
                    }
                } else if let Some((w, stack, _)) = found.into_iter().find(|(_, s, _)| is_hers(s)) {
                    if !crate::worn::back_free(host, player)
                        && let Some(other) = crate::worn::clear_doll_back(host, player)
                        && let Some(left) = host.give_doll_stack(player, other)
                    {
                        let _ = crate::worn::put_on_back(host, player, &left);
                        tell(host, "your inventory has no room for the doll on your back");
                    } else if !crate::worn::back_free(host, player) {
                        tell(host, "your back slots are full");
                    } else if take(host, player, w) {
                        if crate::worn::put_on_back(host, player, &stack) {
                            away(host);
                            tell(host, "on your back");
                            return;
                        }
                        let _ = host.give_doll_stack(player, stack);
                        tell(host, "I couldn't get on your back");
                    }
                }
            }
            Action::Backpack if carried(host, player).iter().any(|(w, ..)| *w == Where::Back) => {
                away(host);
                self.open_off_back(host, &p, OffBack::Pack);
                return;
            }
            Action::Ender => {
                away(host);
                want(player, Want::Ender);
                return;
            }
            Action::Slots => {
                away(host);
                let phantom = STATE.lock().ok().and_then(|s| s.phantoms.get(&player).map(|ph| ph.id));
                match phantom {
                    Some(id) => want(player, Want::Slots(id)),
                    None if carried(host, player).iter().any(|(w, ..)| *w == Where::Back) => self.open_off_back(host, &p, OffBack::Slots),
                    None => tell(host, "hold me in your hotbar or wear me first"),
                }
                return;
            }
            Action::AliceMenu => {
                away(host);
                let phantom = STATE.lock().ok().and_then(|s| s.phantoms.get(&player).map(|ph| ph.id));
                match phantom {
                    Some(id) => self.open_alice(host, player, id),
                    None => self.open_off_back(host, &p, OffBack::Alice),
                }
                return;
            }
            Action::Guignol | Action::GuignolNear => {
                let chosen: Vec<u32> = if act.action == Action::Guignol {
                    ids.iter().copied().filter(|id| !is_clone(*id)).collect()
                } else {
                    known
                        .iter()
                        .copied()
                        .filter(|id| !is_phantom(*id) && !is_clone(*id))
                        .filter(|id| {
                            crate::seen(*id).is_some_and(|s| {
                                s.dimension == p.dimension && (0..3).map(|i| (s.at[i] - p.position[i]).powi(2)).sum::<f64>() <= GUIGNOL_RANGE * GUIGNOL_RANGE
                            })
                        })
                        .collect()
                };
                if chosen.is_empty() {
                    tell(host, "there are no dolls near enough");
                } else {
                    let on = !chosen.iter().all(|id| is_guignol(*id));
                    for &id in &chosen {
                        note_guignol(id, on);
                        self.force(host, id, move |_, _, data| data.guignol = on);
                    }
                    tell(host, &format!("{} dolls: {}", chosen.len(), if on { "Guignol, they can't die" } else { "no longer Guignol" }));
                }
            }
            Action::Secret => {
                let mut done = 0;
                for &id in ids.iter().filter(|id| !is_clone(**id)) {
                    let Some(k) = crate::known(id).filter(|k| k.owner == player) else { continue };
                    let Some(e) = crate::seen(id) else { continue };
                    let Some(next) = crate::next_secret(k.doll.name, e.mode) else { continue };
                    done += 1;
                    self.force(host, id, move |host, id, data| crate::enter_secret(host, id, data, next));
                }
                tell(host, &if done == 0 { "none of those is yours with such a mode".to_owned() } else { format!("{done} dolls change mode") });
            }
            Action::Clone => {
                let mut made = 0;
                for &id in ids.iter().filter(|id| !is_clone(**id)).take(8) {
                    let (Some(k), Some(s)) = (crate::known(id), crate::seen(id)) else { continue };
                    if !DOLL.has(host, Holder::Entity(id)).unwrap_or(false) {
                        continue;
                    }
                    let from = DOLL.get(host, Holder::Entity(id)).unwrap_or_default();
                    if from.tag == 0 {
                        continue;
                    }
                    let tag = from.tag;
                    let n = next_clone_number(tag);
                    let name = clone_name(&k, n);
                    let at = [s.at[0] + 0.8, s.at[1], s.at[2] + 0.8];
                    let stack = ItemStack::new(k.doll.item, 1);
                    let owner = if k.owner == 0 { player } else { k.owner };
                    let Some(clone) = crate::spawn_doll(host, owner, &s.dimension, at, &stack, move |d| copy_into(&from, d, name)) else {
                        continue;
                    };
                    CLONES.lock().ok().map(|mut c| c.insert(clone, CloneOf { dimension: s.dimension.clone(), of: tag, n }));
                    made += 1;
                }
                tell(host, &if made == 0 { "bring those dolls here first".to_owned() } else { format!("{made} phantom clones, until you clear them") });
            }
            Action::ClearPhantoms => {
                let mut gone = 0;
                for &id in &ids {
                    if is_phantom(id) {
                        continue;
                    }
                    if host.entity(id).is_none() {
                        if is_clone(id) {
                            crate::memory::clear_later(crate::tag_of(id));
                            crate::forget(id);
                            gone += 1;
                        }
                        continue;
                    }
                    let clone = is_clone(id) || DOLL.get(host, Holder::Entity(id)).is_ok_and(|d| d.phantom);
                    if !clone {
                        continue;
                    }
                    let Some(dimension) = host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned()) else { continue };
                    clone_gone(id);
                    crate::forget(id);
                    crate::remove_entity(host, &dimension, id);
                    gone += 1;
                }
                tell(host, &if gone == 0 { "tick the phantom clones first".to_owned() } else { format!("{gone} phantom clones gone") });
                send_view(host, player);
            }
            Action::ToOwner => {
                let online: HashSet<u128> = host.server_players().iter().map(|p| p.uuid).collect();
                let mut sent = 0;
                for &id in ids.iter().filter(|id| !is_clone(**id)) {
                    let Some(k) = crate::known(id) else { continue };
                    if k.owner == 0 || !online.contains(&k.owner) {
                        continue;
                    }
                    sent += 1;
                    self.at_doll(
                        host,
                        id,
                        crate::ORDER_WAIT,
                        Box::new(move |_: &crate::Mod, host: &mut dyn ServerHost| {
                            let Some(dimension) = host.entity(id).and_then(|e| e.level(host)).map(|l| l.dimension_id().to_owned()) else { return };
                            let _ = crate::doll_dies(host, id);
                            crate::remove_entity(host, &dimension, id);
                        }),
                    );
                }
                tell(host, &if sent == 0 { "their owners aren't here".to_owned() } else { format!("{sent} dolls go back to their owners' pockets") });
            }
            Action::Backpack => {
                let phantom = STATE.lock().ok().and_then(|s| s.phantoms.get(&player).map(|ph| ph.id));
                let Some(id) = phantom else {
                    tell(host, "hold me in your hotbar to open my backpack");
                    send_view(host, player);
                    return;
                };
                away(host);
                want(player, Want::Pack(id));
                return;
            }
            Action::Lance => {
                let has = host.player_stacks(player).into_iter().flatten().any(|s| crate::tend_lance::kind_of(&s) == Some(false));
                if has {
                    tell(host, "you have my lance already");
                } else if host.give_doll_stack(player, crate::tend_lance::lance(false)).is_none() {
                    tell(host, "here is my lance");
                } else {
                    tell(host, "make room for my lance");
                }
            }
        }
        send_view(host, player);
    }

    fn force(&self, host: &mut dyn ServerHost, id: u32, change: impl FnOnce(&mut dyn ServerHost, u32, &mut crate::DollData) + Send + 'static) {
        self.at_doll(
            host,
            id,
            crate::ORDER_WAIT,
            Box::new(move |_: &Mod, host: &mut dyn ServerHost| {
                let holder = Holder::Entity(id);
                if !DOLL.has(host, holder).unwrap_or(false) {
                    return;
                }
                let mut data = DOLL.get(host, holder).unwrap_or_default();
                change(host, id, &mut data);
                if let Some(doll) = crate::doll_of(host, id) {
                    crate::remember(id, doll, &data);
                }
                crate::click(host, id);
                crate::tell_state(id, &data);
                let _ = crate::worn::save(host, holder, data);
            }),
        );
    }
}

const VIEW_MAX: usize = 600;

static FROM: LazyLock<Mutex<HashMap<u32, (String, [f64; 3])>>> = LazyLock::new(Default::default);

pub(crate) fn grown(name: &str) -> bool {
    DOLLS.iter().any(|d| crate::next_form(d.name) == Some(name))
}

pub(crate) fn seat_lance(pack: &mut [Option<ItemStack>]) -> Option<ItemStack> {
    if pack.is_empty() || pack[0].as_ref().is_some_and(|s| crate::tend_lance::kind_of(s) == Some(false)) {
        return None;
    }
    for s in pack.iter_mut().skip(1) {
        if s.as_ref().is_some_and(|s| crate::tend_lance::kind_of(s) == Some(false)) {
            *s = None;
        }
    }
    let was = pack[0].replace(crate::tend_lance::lance(false));
    let was = was?;
    let total = pack.len();
    match (1..total).find(|&i| pack[i].is_none() && crate::doll_menu::plain_slot(total, i)) {
        Some(i) => {
            pack[i] = Some(was);
            None
        }
        None => Some(was),
    }
}

fn send_view(host: &mut dyn ServerHost, player: u128) {
    use crate::tend_ui::{Row, View, encode_view};
    let names = owner_names(host);
    let rows: Vec<Row> = every_doll()
        .into_iter()
        .take(VIEW_MAX)
        .filter_map(|id| {
            let k = crate::known(id)?;
            let last = crate::seen(id);
            let place = match &last {
                Some(s) if s.when.elapsed() >= crate::SEEN_FRESH => {
                    format!("last seen {} {:.0} {:.0} {:.0}", s.dimension.trim_start_matches("minecraft:"), s.at[0], s.at[1], s.at[2])
                }
                Some(s) => format!("{} {:.0} {:.0} {:.0}", s.dimension.trim_start_matches("minecraft:"), s.at[0], s.at[1], s.at[2]),
                None => "not loaded".to_owned(),
            };
            Some(Row {
                id,
                kind: DOLLS.iter().position(|d| d.name == k.doll.name)? as u8,
                nickname: k.nickname.clone(),
                owner: names.get(&k.owner).cloned().unwrap_or_else(|| "offline".to_owned()),
                doing: format!("{}{}", last.as_ref().map_or("Not loaded", |s| crate::doing(s.mode)), if is_guignol(id) { " · Guignol" } else { "" }),
                place,
                ai_off: last.as_ref().is_some_and(|s| !s.enabled),
                hostile: last.as_ref().is_some_and(|s| s.hostile),
            })
        })
        .collect();
    let mut rows = rows;
    rows.extend(item_rows(host));
    let phantom = STATE.lock().is_ok_and(|s| s.phantoms.contains_key(&player));
    let (fe, fe_max) = body(player);
    let level = level_of(player).min(u32::from(u16::MAX)) as u16;
    let gear = carried(host, player).into_iter().min_by_key(|(w, ..)| u8::from(*w != Where::Back)).map(|(_, s, _)| s);
    let ids = |list: Vec<Option<ItemStack>>| -> Vec<String> { list.into_iter().map(|s| s.map(|s| s.item).unwrap_or_default()).collect() };
    let (baubles, chips) = gear.map_or((Vec::new(), Vec::new()), |s| (ids(crate::baubles_in(&s)), ids(crate::extensions_in(&s))));
    let view = View { rows, pe: heart(player).pe.floor() as u16, pe_max: HEART_MAX as u16, phantom, level, fe, fe_max, baubles, chips };
    crate::send_doll_packet(host, player, crate::net::TEND_VIEW, &encode_view(&view));
}

fn give_first(host: &mut dyn ServerHost, player: u128, stack: ItemStack) -> Option<ItemStack> {
    let slot = |i: i32| ItemPlace::PlayerSlot { player, slot: i };
    let Some(free) = (0..9).find(|&i| slot(i).stack(host).is_none()) else { return host.give_doll_stack(player, stack) };
    let Some(game) = stack.to_game(host) else { return host.give_doll_stack(player, stack) };
    let mut moving = Vec::new();
    for i in 0..free {
        let Some(g) = slot(i).stack(host) else { continue };
        let Some(n) = ItemStack::from_game(host, &g).map(|m| m.count) else { return host.give_doll_stack(player, stack) };
        moving.push((i, ItemResource::of(&g), n));
    }
    let doll = ItemResource::of(&game);
    let done = host.transaction(|host, tx| {
        for (i, r, n) in moving.iter().rev() {
            if slot(*i).extract(host, tx, r, *n) != *n || slot(i + 1).insert(host, tx, r, *n) != *n {
                return Err(());
            }
        }
        if slot(0).insert(host, tx, &doll, 1) == 1 { Ok(()) } else { Err(()) }
    });
    if done.is_ok() { None } else { host.give_doll_stack(player, stack) }
}

enum OffBack {
    Alice,
    Pack,
    Slots,
}

#[derive(Clone, Copy)]
enum Want {
    Pack(u32),
    Menu(u32),
    Slots(u32),
    Ender,
}

struct Wanted {
    what: Want,
    tag: u64,
    tries: u8,
    until: std::time::Instant,
}

const OPEN_TRIES: u8 = 3;
const LOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(15);
static WANTED: LazyLock<Mutex<HashMap<u128, Wanted>>> = LazyLock::new(Default::default);

pub(crate) fn waiting() -> Vec<u128> {
    WANTED.lock().map(|q| q.keys().copied().collect()).unwrap_or_default()
}

pub(crate) fn forget(player: u128) {
    WANTED.lock().ok().map(|mut q| q.remove(&player));
}

fn want(player: u128, what: Want) {
    let tag = match what {
        Want::Pack(id) | Want::Menu(id) | Want::Slots(id) => crate::tag_of(id),
        Want::Ender => 0,
    };
    if let Ok(mut q) = WANTED.lock() {
        q.insert(player, Wanted { what, tag, tries: 0, until: std::time::Instant::now() + LOAD_WAIT });
    }
}

fn drop_phantom(host: &mut dyn ServerHost, id: u32, dimension: &str) {
    PHANTOM_IDS.lock().ok().map(|mut p| p.remove(&id));
    crate::forget(id);
    crate::remove_entity(host, dimension, id);
}

fn every_doll() -> Vec<u32> {
    let phantoms: HashSet<u32> = PHANTOM_IDS.lock().map(|p| p.keys().copied().collect()).unwrap_or_default();
    let Ok(known) = crate::KNOWN.lock() else { return Vec::new() };
    let mut ids: Vec<(u128, &str, u32)> =
        known.iter().filter(|(id, _)| !phantoms.contains(id) && !crate::summons::is(**id)).map(|(&id, k)| (k.owner, k.doll.name, id)).collect();
    ids.sort_unstable();
    ids.into_iter().map(|(_, _, id)| id).collect()
}

fn owner_names(host: &mut dyn ServerHost) -> HashMap<u128, String> {
    host.server_players().into_iter().map(|p| (p.uuid, p.name)).collect()
}

fn heart(owner: u128) -> Heart {
    STATE.lock().ok().and_then(|s| s.hearts.get(&owner).copied()).unwrap_or_default()
}

static CREATIVE: LazyLock<Mutex<HashSet<u128>>> = LazyLock::new(Default::default);

fn spend(owner: u128, pe: f32) -> bool {
    let Ok(mut s) = STATE.lock() else { return false };
    let h = s.hearts.entry(owner).or_default();
    if CREATIVE.lock().is_ok_and(|c| c.contains(&owner)) {
        h.pe = HEART_MAX;
        h.dry = false;
        return true;
    }
    if h.dry || h.pe < pe {
        return false;
    }
    h.pe -= pe;
    h.wait = HEART_WAIT;
    if h.pe < 1.0 {
        h.pe = 0.0;
        h.dry = true;
        h.wait = HEART_DRY_WAIT;
    }
    true
}

fn fill_heart(owner: u128) {
    let creative = CREATIVE.lock().is_ok_and(|c| c.contains(&owner));
    let Ok(mut s) = STATE.lock() else { return };
    let h = s.hearts.entry(owner).or_default();
    if creative {
        h.pe = HEART_MAX;
        h.dry = false;
        return;
    }
    if h.dry && h.wait > 0 {
        h.wait -= 1;
    } else if h.dry {
        h.pe = (h.pe + HEART_DRY_FILL).min(HEART_MAX);
        if h.pe >= HEART_DRY_UNTIL {
            h.dry = false;
            h.wait = 0;
        }
    } else if h.wait > 0 {
        h.wait -= 1;
    } else {
        h.pe = (h.pe + HEART_FILL).min(HEART_MAX);
    }
}

pub(crate) fn in_sight(host: &dyn mod_api::Host, level: mod_api::LevelRef, eye: [f64; 3], feet: [f64; 3]) -> bool {
    [0.9, 0.3, 1.6].iter().any(|up| level.line_of_sight(host, eye, [feet[0], feet[1] + up, feet[2]]) == Some(true))
}

fn foe_order(a: (bool, f64), b: (bool, f64)) -> std::cmp::Ordering {
    b.0.cmp(&a.0).then(a.1.total_cmp(&b.1))
}

fn aimed_at(host: &mut dyn ServerHost, p: &PlayerView, eye: [f64; 3], dir: [f64; 3]) -> Option<u32> {
    let me = u32::try_from(p.entity_id).ok()?;
    let level = host.player(p.uuid)?.entity().level(host)?;
    level
        .entities_in(host, eye.map(|v| v - 24.0), eye.map(|v| v + 24.0))
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.id() != me && host.living(*e).is_some() && !is_phantom(e.id()))
        .filter(|e| crate::known(e.id()).is_none_or(|k| k.owner != p.uuid))
        .filter_map(|e| {
            let at = e.position(host)?;
            let to = [at[0] - eye[0], at[1] + 0.9 - eye[1], at[2] - eye[2]];
            let len = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
            let facing = (to[0] * dir[0] + to[1] * dir[1] + to[2] * dir[2]) / len.max(1e-6);
            (len <= 24.0 && facing > 0.97 && in_sight(host, level, eye, at)).then_some((e.id(), len))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

const SHOT_KEY: u32 = 0x8000_0000;

static PLAYER_SHOTS: LazyLock<Mutex<HashMap<u32, String>>> = LazyLock::new(Default::default);

pub(crate) fn player_shot(key: u32, dimension: &str) -> bool {
    PLAYER_SHOTS.lock().is_ok_and(|s| s.get(&key).is_some_and(|d| d == dimension))
}

pub(crate) fn any_player_shots(dimension: &str) -> bool {
    PLAYER_SHOTS.lock().is_ok_and(|s| s.values().any(|d| d == dimension))
}

fn fly(host: &mut dyn ServerHost) {
    let bullets = STATE.lock().map(|mut s| std::mem::take(&mut s.bullets)).unwrap_or_default();
    let before: HashSet<u32> = PLAYER_SHOTS.lock().map(|s| s.keys().copied().collect()).unwrap_or_default();
    let mut kept = Vec::new();
    let mut drawn: HashMap<u32, (String, Vec<([f64; 3], [f64; 3])>)> = HashMap::new();
    for mut b in bullets {
        b.age += 1;
        if b.age > SHOT_LIFE {
            continue;
        }
        if let Some(t) = b.target {
            match crate::entity_in_level(host, &b.dimension, t).and_then(|e| Some((e, e.position(host)?))) {
                Some((e, at)) if host.living(e).and_then(|l| l.health(host)).is_some_and(|h| h > 0.0) => {
                    let aim = [at[0], at[1] + 0.9, at[2]];
                    let d = [aim[0] - b.at[0], aim[1] - b.at[1], aim[2] - b.at[2]];
                    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    if len <= SHOT_SPEED + 0.5 {
                        if host.level(&b.dimension).is_some_and(|l| in_sight(host, l, b.at, at)) {
                            strike(host, &b, e);
                        }
                        continue;
                    }
                    b.dir = [d[0] / len, d[1] / len, d[2] / len];
                }
                _ => b.target = None,
            }
        }
        let was = b.at;
        for i in 0..3 {
            b.at[i] += b.dir[i] * SHOT_SPEED;
        }
        if host.level(&b.dimension).and_then(|l| l.line_of_sight(host, was, b.at)) == Some(false) {
            continue;
        }
        if b.target.is_none()
            && let Some(e) = met(host, &b)
        {
            strike(host, &b, e);
            continue;
        }
        drawn.entry(b.from ^ SHOT_KEY).or_insert_with(|| (b.dimension.clone(), Vec::new())).1.push((b.at, was));
        kept.push(b);
    }
    STATE.lock().ok().map(|mut s| s.bullets.extend(kept));
    if let Ok(mut f) = goals::FLYING.lock() {
        for key in &before {
            if !drawn.contains_key(key) {
                f.remove(key);
            }
        }
        for (&key, (_, shots)) in &drawn {
            f.insert(key, (1, shots.clone()));
        }
    }
    let now: HashMap<u32, String> = drawn.into_iter().map(|(k, (d, _))| (k, d)).collect();
    PLAYER_SHOTS.lock().ok().map(|mut s| *s = now);
}

fn met(host: &mut dyn ServerHost, b: &Bullet) -> Option<mod_api::EntityRef> {
    let from = host.entity(b.from)?;
    let level = from.level(host)?;
    level
        .entities_in(host, b.at.map(|v| v - 1.0), b.at.map(|v| v + 1.0))
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.id() != b.from && host.living(*e).is_some() && !is_phantom(e.id()))
        .filter(|e| crate::known(e.id()).is_none_or(|k| k.owner != b.owner))
        .find(|e| host.player(b.owner).is_none_or(|p| p.entity().id() != e.id()))
}

fn strike(host: &mut dyn ServerHost, b: &Bullet, e: mod_api::EntityRef) {
    let attacker = host.entity(b.from);
    e.hurt(host, "minecraft:magic", SHOT_DAMAGE * b.power, None, attacker);
    if let Some(living) = host.living(e) {
        let hit_player = host.server_players().iter().any(|p| u32::try_from(p.entity_id).ok() == Some(e.id()));
        let first = if hit_player { "minecraft:nausea" } else { "minecraft:slowness" };
        for effect in [first, "minecraft:weakness"] {
            if let Some(key) = host.effect_key(effect) {
                living.add_effect(host, &mod_api::ActiveEffect::new(key, SHOT_EFFECT, 0, false, true, true));
            }
        }
    }
    let now = TICKS.load(std::sync::atomic::Ordering::Relaxed);
    let third = SHOT_STREAK.lock().ok().is_some_and(|mut st| {
        let (n, at) = st.entry(b.owner).or_insert((0, now));
        *n = if now.saturating_sub(*at) > SHOT_STREAK_GAP { 1 } else { *n + 1 };
        *at = now;
        if *n >= 3 { *n = 0; true } else { false }
    });
    if third && let Some(me) = host.player(b.owner).and_then(|pl| host.living(pl.entity())) {
        me.heal(host, SHOT_STEAL);
    }
    crate::player_sound(host, &b.dimension, "minecraft:entity.firework_rocket.blast", b.at, 0.3, 1.8);
}

const BODY_FE: u32 = 1;
const BODY_EVERY: u64 = 5;
pub(crate) const SOLAR_ITEM: &str = "kappa_tech:solar_generator";

static BODY: LazyLock<Mutex<HashMap<u128, (u32, u32)>>> = LazyLock::new(Default::default);
static SMALL: LazyLock<Mutex<HashSet<u128>>> = LazyLock::new(Default::default);
const WORN_SCALE: f64 = 0.5;
const WORN_HEALTH: f64 = 40.0;
const WORN_HEALTH_ID: &str = "alice_dolls_native:worn_health";

fn keep_lance(host: &mut dyn ServerHost, p: &PlayerView, worn: bool) {
    let stacks = host.player_stacks(p.uuid);
    let lance_at = |i: usize| stacks.get(i).cloned().flatten().is_some_and(|s| crate::tend_lance::kind_of(&s) == Some(false));
    for i in (0..stacks.len()).filter(|&i| lance_at(i) && !(worn && i == 0)) {
        let slot = if i == 36 { -106 } else { i as i32 };
        take(host, p.uuid, Where::Slot(slot));
    }
    if !worn || lance_at(0) || crate::tend_lance::in_stance(p.uuid) {
        return;
    }
    let first = ItemPlace::PlayerSlot { player: p.uuid, slot: 0 };
    let moved = first.stack(host).and_then(|g| {
        let mine = ItemStack::from_game(host, &g)?;
        let resource = ItemResource::of(&g);
        let n = mine.count;
        host.transaction(|host, tx| if first.extract(host, tx, &resource, n) == n { Ok(()) } else { Err(()) }).ok()?;
        Some(mine)
    });
    if let Some(game) = crate::tend_lance::lance(false).to_game(host) {
        let resource = ItemResource::of(&game);
        let _ = host.transaction(|host, tx| if first.insert(host, tx, &resource, 1) == 1 { Ok(()) } else { Err(()) });
    }
    if let Some(m) = moved {
        crate::give_or_drop(host, p, vec![m]);
    }
}

const WORN_ARMOUR_ID: &str = "alice_dolls_native:worn_armour";
const WORN_TOUGHNESS_ID: &str = "alice_dolls_native:worn_toughness";
fn keep_armour(host: &mut dyn ServerHost, p: &PlayerView, worn: bool) {
    let Some(living) = host.player(p.uuid).and_then(|pl| host.living(pl.entity())) else { return };
    if worn {
        for effect in ["minecraft:strength", "minecraft:resistance"] {
            if let Some(key) = host.effect_key(effect)
                && living.effect(host, key).is_some_and(|e| e.ambient && e.duration <= 60)
            {
                let _ = living.remove_effect(host, key);
            }
        }
    }
    for (name, attribute, amount) in [(WORN_ARMOUR_ID, "minecraft:armor", f64::from(VIRTUAL_ARMOUR)), (WORN_TOUGHNESS_ID, "minecraft:armor_toughness", f64::from(VIRTUAL_TOUGHNESS))] {
        let Some(id) = mod_api::Identifier::parse_namespaced(name) else { continue };
        let has = living.attribute_modifiers(host, attribute).unwrap_or_default().iter().find(|m| m.id == id).map(|m| m.amount);
        let total = living.attribute_value(host, attribute).unwrap_or(0.0);
        let amount = amount - (total - has.unwrap_or(0.0));
        if worn {
            if has.is_none_or(|h| (h - amount).abs() > 0.01) {
                let m = mod_api::AttributeModifier::new(id, amount, mod_api::AttributeOperation::AddValue);
                let _ = living.replace_attribute_modifier(host, attribute, m, mod_api::ModifierLifetime::Transient);
            }
        } else if has.is_some() {
            let _ = living.remove_attribute_modifier(host, attribute, &id);
        }
    }
}

/// Golems a player struck, and when: she fights them for [`GOLEM_GRUDGE`] after the last blow.
static STRUCK_GOLEMS: LazyLock<Mutex<HashMap<u32, (u128, std::time::Instant)>>> = LazyLock::new(Default::default);
const GOLEM_GRUDGE: std::time::Duration = std::time::Duration::from_secs(60);

/// A player struck golem `id`.
pub(crate) fn golem_struck(id: u32, player: u128) {
    if let Ok(mut s) = STRUCK_GOLEMS.lock() {
        s.retain(|_, (_, at)| at.elapsed() < GOLEM_GRUDGE);
        if s.len() < 256 {
            s.insert(id, (player, std::time::Instant::now()));
        }
    }
}

/// Whether `owner` struck golem `id` lately.
fn struck_golem(owner: u128, id: u32) -> bool {
    STRUCK_GOLEMS.lock().is_ok_and(|s| s.get(&id).is_some_and(|(by, at)| *by == owner && at.elapsed() < GOLEM_GRUDGE))
}

pub(crate) fn worn_protection(player: u128) -> Option<f32> {
    worn_by(player).then_some(1.0 - VIRTUAL_PROTECTION)
}

fn keep_size(host: &mut dyn ServerHost, p: &PlayerView, worn: bool) {
    let was = SMALL.lock().is_ok_and(|s| s.contains(&p.uuid));
    if !worn && !was {
        return;
    }
    let Some(living) = host.player(p.uuid).and_then(|pl| host.living(pl.entity())) else { return };
    let _ = living.set_attribute_base(host, "minecraft:scale", if worn { WORN_SCALE } else { 1.0 });
    if let Some(id) = mod_api::Identifier::parse_namespaced(WORN_HEALTH_ID) {
        let mine = living
            .attribute_modifiers(host, "minecraft:max_health")
            .unwrap_or_default()
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.amount);
        if worn {
            let without = living.attribute_value(host, "minecraft:max_health").unwrap_or(20.0) - mine.unwrap_or(0.0);
            let extra = WORN_HEALTH - without;
            if mine.is_none_or(|m| (m - extra).abs() > 0.01) {
                let m = mod_api::AttributeModifier::new(id, extra, mod_api::AttributeOperation::AddValue);
                let _ = living.replace_attribute_modifier(host, "minecraft:max_health", m, mod_api::ModifierLifetime::Transient);
            }
        } else if mine.is_some() {
            let _ = living.remove_attribute_modifier(host, "minecraft:max_health", &id);
        }
    }
    if !worn {
        let _ = living.set_attribute_base(host, "minecraft:movement_speed", WALK_SPEED);
    }
    SMALL.lock().ok().map(|mut s| if worn { s.insert(p.uuid) } else { s.remove(&p.uuid) });
}
static WEARING: LazyLock<Mutex<HashSet<u128>>> = LazyLock::new(Default::default);

fn body(owner: u128) -> (u32, u32) {
    BODY.lock().ok().and_then(|b| b.get(&owner).copied()).unwrap_or((0, 0))
}


fn hold_hunger(host: &mut dyn ServerHost) {
    let wearing: Vec<u128> = WEARING.lock().map(|w| w.iter().copied().collect()).unwrap_or_default();
    for p in wearing {
        let Some(pl) = host.player(p) else { continue };
        let _ = pl.set_exhaustion(host, 0.0);
        let _ = pl.set_saturation(host, 0.0);
        let _ = pl.set_food_level(host, 20);
        let sprinting = pl.entity().is_sprinting(host) == Some(true);
        if let Some(living) = host.living(pl.entity()) {
            let want = if sprinting { WALK_SPEED / SPRINT_BONUS } else { WALK_SPEED };
            if living.attribute_base(host, "minecraft:movement_speed").is_some_and(|b| (b - want).abs() > 1e-6) {
                let _ = living.set_attribute_base(host, "minecraft:movement_speed", want);
            }
        }
    }
}

const WALK_SPEED: f64 = 0.1;
const SPRINT_BONUS: f64 = 1.3;

fn sun_where(host: &mut dyn ServerHost, p: &PlayerView) -> u32 {
    let Some(level) = host.player(p.uuid).and_then(|pl| pl.entity().level(host)) else { return 0 };
    let open = !matches!(p.dimension.as_str(), "minecraft:the_nether" | "minecraft:the_end");
    let day = open && level.get_sky_darken(host).is_some_and(|d| d < 4);
    let above = [p.position[0].floor() as i32, (p.position[1] + 2.0).floor() as i32, p.position[2].floor() as i32];
    let sky = level.can_see_sky(host, above) == Some(true);
    let rain = level.is_raining(host) == Some(true);
    match (day && sky, rain) {
        (false, _) => 0,
        (true, false) => 100,
        (true, true) => 20,
    }
}

fn settle(host: &mut dyn ServerHost, battery: &ItemStack, delta: i64) -> Option<(u32, u32, Option<ItemStack>)> {
    let stack = battery.to_game(host)?;
    let (fe, cap, back) = host
        .transaction(|host, tx| {
            let place = host.scratch_stack(tx, stack).ok().flatten().ok_or(())?;
            let energy = place.capability(host, &mod_api::ITEM_ENERGY).ok_or(())?;
            let n = delta.unsigned_abs().min(u64::from(u32::MAX)) as u32;
            if delta > 0 {
                energy.insert(host, tx, n);
            } else if delta < 0 {
                energy.extract(host, tx, n);
            }
            let (fe, cap) = (energy.amount(host), energy.capacity(host));
            drop(energy);
            let back = host.scratch_take(tx, &place);
            Ok::<_, ()>((fe, cap, back))
        })
        .ok()?;
    Some((fe, cap, back.and_then(|s| ItemStack::from_game(host, &s))))
}

fn with_bauble(mut stack: ItemStack, slot: usize, bauble: Option<ItemStack>) -> ItemStack {
    let at = (crate::BAUBLES_IN_ITEM + slot) as u8;
    let data = stack.extra.get_or_insert_with(Default::default);
    data.container.retain(|(i, _)| *i != at);
    if let Some(b) = bauble {
        data.container.push((at, b));
    }
    stack
}

fn suns(chips: &[Option<ItemStack>]) -> u32 {
    chips.iter().flatten().filter(|s| s.item == SOLAR_ITEM).map(|s| s.count).sum()
}

impl Mod {
    fn keep_body(&self, host: &mut dyn ServerHost, p: &PlayerView, tick: u64) {
        let found = carried(host, p.uuid);
        let worn = found.iter().any(|(w, ..)| *w == Where::Back);
        if let Some(e) = host.player(p.uuid).map(|q| q.entity()) {
            let has = !found.is_empty();
            goals::leave_alone(p.uuid, has);
            let tagged = e.tags(host).unwrap_or_default().iter().any(|t| t == WELCOME_TAG);
            if has != tagged {
                let _ = if has { e.add_tag(host, WELCOME_TAG) } else { e.remove_tag(host, WELCOME_TAG) };
            }
        }
        WEARING.lock().ok().map(|mut w| if worn { w.insert(p.uuid) } else { w.remove(&p.uuid) });
        keep_lance(host, p, worn);
        keep_size(host, p, worn);
        keep_armour(host, p, worn);
        let (fe, cap) = body(p.uuid);
        if worn && cap > 0 && fe > 0 {
            let share = fe as f32 / cap as f32;
            let mut boons = vec![("minecraft:haste", 0)];
            if share >= 0.9 {
                boons.push(("minecraft:speed", 0));
            }
            if share >= 0.5
                && let Some(living) = host.player(p.uuid).and_then(|pl| host.living(pl.entity()))
            {
                for (effect, amp) in boons {
                    if let Some(key) = host.effect_key(effect) {
                        living.add_effect(host, &mod_api::ActiveEffect::new(key, 60, amp, true, true, true));
                    }
                }
            }
        }
        if tick % (20 * BODY_EVERY) != 0 {
            return;
        }
        let Some((w, stack, _)) = found.into_iter().next() else { return };
        let sun = sun_where(host, p);
        let owner = p.uuid;
        let delta = move |chips: &[Option<ItemStack>]| -> i64 {
            let gain = i64::from(suns(chips)) * i64::from(sun);
            let cost = i64::from(BODY_FE);
            (gain - cost) * BODY_EVERY as i64
        };
        let phantom = STATE.lock().ok().and_then(|s| s.phantoms.get(&owner).map(|ph| ph.id));
        if let Some(id) = phantom {
            self.force(host, id, move |host, _, data| {
                let Some(battery) = data.baubles.get(crate::NITORI_BATTERY).cloned().flatten() else {
                    BODY.lock().ok().map(|mut b| b.insert(owner, (0, 0)));
                    return;
                };
                let d = delta(&data.extensions);
                if let Some((fe, cap, back)) = settle(host, &battery, d) {
                    data.baubles[crate::NITORI_BATTERY] = back;
                    BODY.lock().ok().map(|mut b| b.insert(owner, (fe, cap)));
                }
            });
            return;
        }
        let baubles = crate::baubles_in(&stack);
        let Some(battery) = baubles.get(crate::NITORI_BATTERY).cloned().flatten() else {
            BODY.lock().ok().map(|mut b| b.insert(owner, (0, 0)));
            return;
        };
        let d = delta(&crate::extensions_in(&stack));
        let Some((fe, cap, back)) = settle(host, &battery, d) else {
            BODY.lock().ok().map(|mut b| b.insert(owner, (0, 0)));
            return;
        };
        BODY.lock().ok().map(|mut b| b.insert(owner, (fe, cap)));
        if d != 0 {
            let new = with_bauble(stack, crate::NITORI_BATTERY, back);
            if replace(host, owner, w, &new) {
                STATE.lock().ok().map(|mut s| s.snapshot.insert(owner, new));
            }
        }
    }
}

const HOSTILE_RANGE: f64 = 16.0;

fn hostile_dolls(host: &mut dyn ServerHost) {
    let hostile: Vec<(u32, String, [f64; 3])> = crate::SEEN
        .lock()
        .map(|s| s.iter().filter(|(_, s)| s.hostile && s.when.elapsed() < crate::SEEN_FRESH).map(|(id, s)| (*id, s.dimension.clone(), s.at)).collect())
        .unwrap_or_default();
    if hostile.is_empty() {
        return;
    }
    let players = host.server_players();
    let player_ids: HashSet<u32> = players.iter().filter_map(|p| u32::try_from(p.entity_id).ok()).collect();
    for (id, dimension, at) in hostile {
        let Some(k) = crate::known(id) else { continue };
        let near = |p: [f64; 3]| (0..3).map(|i| (p[i] - at[i]).powi(2)).sum::<f64>().sqrt();
        let mut best: Option<(goals::Foe, f64)> = players
            .iter()
            .filter(|p| p.uuid != k.owner && p.dimension == dimension && p.health > 0.0 && p.game_mode != 1 && p.game_mode != 3)
            .map(|p| (goals::Foe::Player(p.uuid), near(p.position)))
            .filter(|(_, d)| *d <= HOSTILE_RANGE)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some(level) = host.entity(id).and_then(|e| e.level(host)) {
            let mobs = level.entities_in(host, at.map(|v| v - HOSTILE_RANGE), at.map(|v| v + HOSTILE_RANGE)).unwrap_or_default();
            for e in mobs {
                if e.id() == id || is_phantom(e.id()) || host.living(e).is_none() || player_ids.contains(&e.id()) {
                    continue;
                }
                if crate::known(e.id()).is_some_and(|o| o.owner == k.owner) {
                    continue;
                }
                let Some(p) = e.position(host) else { continue };
                let d = near(p);
                if d <= HOSTILE_RANGE && best.is_none_or(|(_, b)| d < b) {
                    best = Some((goals::Foe::Mob(e.id()), d));
                }
            }
        }
        if let Some((foe, _)) = best {
            goals::doll_hurt_by(id, foe);
        }
    }
}

#[derive(Default)]
struct Client {
    phantoms: HashSet<u32>,
    wearers: HashSet<u32>,
    flying: HashSet<u32>,
    pe: (u16, u16),
    fe: (u32, u32),
    level: u16,
    stance: Option<(u8, std::time::Instant)>,
    fire: bool,
    dry: bool,
    ticks: u64,
    hold: Option<(u64, u64)>,
    charging: bool,
    asked: Option<bool>,
    waiting: Option<bool>,
}

static CLIENT: LazyLock<Mutex<Client>> = LazyLock::new(Default::default);

pub(crate) fn receive(data: &[u8]) {
    let Some(n) = data.get(..2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize) else { return };
    let ids: Vec<u32> = data[2..].chunks_exact(4).filter_map(|c| <[u8; 4]>::try_from(c).ok()).map(u32::from_le_bytes).collect();
    let (phantoms, wearers) = ids.split_at(n.min(ids.len()));
    if let Ok(mut c) = CLIENT.lock() {
        c.phantoms = phantoms.iter().copied().collect();
        c.wearers = wearers.iter().map(|id| id & !FLYING_BIT).collect();
    }
}

const FLYING_BIT: u32 = 0x8000_0000;

pub(crate) fn receive_glide(data: &[u8]) {
    if let Ok(mut c) = CLIENT.lock() {
        c.flying = data.chunks_exact(4).filter_map(|b| <[u8; 4]>::try_from(b).ok()).map(u32::from_le_bytes).collect();
    }
}

static GLIDE_SENT: LazyLock<Mutex<Vec<u32>>> = LazyLock::new(Default::default);

fn send_glide(host: &mut dyn ServerHost) {
    let flyers: Vec<u128> = crate::tend_flight::ASSAULTING.lock().map(|a| a.keys().copied().collect()).unwrap_or_default();
    let mut ids: Vec<u32> = flyers.into_iter().filter_map(|u| host.player(u).map(|p| p.entity().id())).collect();
    ids.sort_unstable();
    let changed = GLIDE_SENT.lock().is_ok_and(|mut s| if *s == ids { false } else { *s = ids.clone(); true });
    if !changed {
        return;
    }
    let bytes: Vec<u8> = ids.iter().flat_map(|id| id.to_le_bytes()).collect();
    let everyone: Vec<u128> = host.server_players().into_iter().map(|p| p.uuid).collect();
    for p in everyone {
        crate::send_doll_packet(host, p, crate::net::TEND_GLIDE, &bytes);
    }
}

fn flying(id: u32) -> bool {
    CLIENT.lock().is_ok_and(|c| c.flying.contains(&id))
}

pub(crate) fn receive_pe(data: &[u8]) {
    let [p0, p1, m0, m1, rest @ ..] = data else { return };
    let Ok(mut c) = CLIENT.lock() else { return };
    c.pe = (u16::from_le_bytes([*p0, *p1]), u16::from_le_bytes([*m0, *m1]));
    if let [a, b, c0, d, e, f, g, h, l0, l1, more @ ..] = rest {
        c.fe = (u32::from_le_bytes([*a, *b, *c0, *d]), u32::from_le_bytes([*e, *f, *g, *h]));
        c.level = u16::from_le_bytes([*l0, *l1]);
        c.dry = more.first() == Some(&1);
    }
}

pub(crate) fn receive_stance(data: &[u8]) {
    if let Ok(mut c) = CLIENT.lock() {
        c.stance = data.first().filter(|&&k| k != crate::tend_lance::STOOD).map(|&k| (k, std::time::Instant::now()));
    }
}

pub(crate) fn shown(id: u32) -> bool {
    CLIENT.lock().is_ok_and(|c| c.phantoms.contains(&id))
}

pub(crate) fn wearer(id: u32) -> bool {
    CLIENT.lock().is_ok_and(|c| c.wearers.contains(&id))
}

fn my_stance(host: &dyn mod_api::ClientHost, id: u32) -> Option<(u8, f32)> {
    if host.local_player().map(|p| p.entity().id()) != Some(id) {
        return None;
    }
    CLIENT.lock().ok()?.stance.map(|(k, at)| (k, at.elapsed().as_secs_f32())).filter(|(k, t)| *k != crate::tend_lance::THRUST_ONE || *t < 0.4)
}

pub(crate) fn me_wearing(host: &dyn mod_api::ClientHost) -> bool {
    host.local_player().is_some_and(|p| wearer(p.entity().id()))
}

const HOLD_GAP: u64 = 6;
const HOLD_CHARGE: u64 = 6;

const USED_AT_ONCE: [&str; 21] = [
    "snowball", "egg", "blue_egg", "brown_egg", "ender_pearl", "ender_eye", "wind_charge", "splash_potion", "lingering_potion",
    "experience_bottle", "bucket", "glass_bottle", "map", "writable_book", "written_book", "bundle", "knowledge_book", "fishing_rod",
    "lily_pad", "frogspawn", "firework_rocket",
];
const USED_ENDINGS: [&str; 6] = ["_bucket", "_boat", "_raft", "_bundle", "_spawn_egg", "_on_a_stick"];
const BUSY_MODS: [&str; 3] = ["alice_dolls", "thkaguyamod", "lunatic"];

#[derive(Debug, PartialEq)]
enum OffHand {
    Idle,
    Used,
    Wait,
}

fn off_hand(id: &str, block: bool, worn: bool, ticks: i32) -> OffHand {
    if ticks > 0 {
        return OffHand::Wait;
    }
    let Some(name) = id.strip_prefix("minecraft:") else {
        return if block { OffHand::Idle } else { OffHand::Used };
    };
    if USED_AT_ONCE.contains(&name) || USED_ENDINGS.iter().any(|e| name.ends_with(e)) || (worn && !block) {
        OffHand::Used
    } else {
        OffHand::Idle
    }
}

fn main_hand_busy(id: &str) -> bool {
    id.split_once(':').is_some_and(|(m, _)| BUSY_MODS.contains(&m))
}

fn clicked(press: bool) {
    CLIENT.lock().ok().map(|mut c| {
        let now = c.ticks;
        c.hold = match c.hold {
            Some((start, _)) => Some((start, now)),
            None if press => Some((now, now)),
            None => None,
        };
    });
}

pub(crate) fn off_hand_turn(host: &dyn mod_api::ClientHost, press: bool) {
    if !me_wearing(host) || CLIENT.lock().is_ok_and(|c| c.stance.is_some()) {
        return;
    }
    if let Some(mod_api::CrosshairTarget::Entity { entity, .. }) = host.crosshair_target()
        && crate::doll_of(host, entity.id()).is_some()
    {
        return;
    }
    let Some(me) = host.local_player() else { return };
    let Some(living) = host.living(me.entity()) else { return };
    if living.hand_item(host, mod_api::Hand::Main).is_some_and(|s| main_hand_busy(&s.item().id(host))) {
        return;
    }
    let Some(held) = living.hand_item(host, mod_api::Hand::Off) else { return clicked(press) };
    if me.has_item_cooldown(host, &held.item().id(host)) == Some(true) {
        return clicked(press);
    }
    CLIENT.lock().ok().map(|mut c| c.asked = Some(press));
}

pub(crate) fn off_hand_item(host: &dyn mod_api::ClientHost, stack: &mod_api::ItemStack) {
    let Some(press) = CLIENT.lock().ok().and_then(|mut c| c.asked.take()) else { return };
    let id = stack.item().id(host);
    let block = host.block_key(&id).is_some();
    let resource = ItemResource::of(stack);
    let worn = resource.equippable_slot(host).is_some();
    match off_hand(&id, block, worn, resource.use_duration(host).unwrap_or(0)) {
        OffHand::Idle => clicked(press),
        OffHand::Used => {}
        OffHand::Wait => {
            CLIENT.lock().ok().map(|mut c| c.waiting = Some(press));
        }
    }
}

#[derive(Debug, PartialEq)]
enum HoldStep {
    Wait,
    Charge,
    Release,
}

fn hold_step(now: u64, hold: (u64, u64), charging: bool) -> HoldStep {
    let (start, last) = hold;
    if now.saturating_sub(last) > HOLD_GAP {
        HoldStep::Release
    } else if !charging && now.saturating_sub(start) >= HOLD_CHARGE {
        HoldStep::Charge
    } else {
        HoldStep::Wait
    }
}

pub(crate) fn client_tick(host: &mut dyn mod_api::ClientHost) {
    let waiting = CLIENT.lock().ok().and_then(|mut c| {
        c.asked = None;
        c.waiting.take()
    });
    if let Some(press) = waiting
        && let Some(living) = host.local_player().and_then(|p| host.living(p.entity()))
        && living.used_item_hand(host).is_none()
    {
        clicked(press);
    }
    if !host.playing() {
        let cancel = CLIENT.lock().is_ok_and(|mut c| {
            c.hold = None;
            std::mem::take(&mut c.charging)
        });
        if cancel {
            let _ = host.send_payload_to_server(&mod_api::PayloadId(crate::net::TEND_FIRE.into()), mod_api::PayloadBytes(vec![0u8]));
        }
    }
    let send = {
        let Ok(mut c) = CLIENT.lock() else { return };
        c.ticks += 1;
        let now = c.ticks;
        match c.hold.map(|h| hold_step(now, h, c.charging)) {
            Some(HoldStep::Release) => {
                c.hold = None;
                c.charging = false;
                Some(vec![0u8])
            }
            Some(HoldStep::Charge) => {
                c.charging = true;
                Some(vec![1u8])
            }
            _ => None,
        }
    };
    if let Some(bytes) = send {
        let _ = host.send_payload_to_server(&mod_api::PayloadId(crate::net::TEND_FIRE.into()), mod_api::PayloadBytes(bytes));
    }
}

pub(crate) fn worn_by(player: u128) -> bool {
    WEARING.lock().is_ok_and(|w| w.contains(&player))
}

pub(crate) fn kicks(player: u128, victim: u32) -> bool {
    let now = TICKS.load(std::sync::atomic::Ordering::Relaxed);
    let boosting = crate::tend_flight::ASSAULTING
        .lock()
        .ok()
        .and_then(|mut a| a.get(&player).copied().filter(|t| now.saturating_sub(*t) <= 10).map(|_| a.remove(&player)))
        .is_some();
    if boosting {
        crate::tend_flight::KICKS.lock().ok().map(|mut k| k.push((victim, player)));
        crate::tend_flight::ENDED.lock().ok().map(|mut e| e.insert(player));
    }
    boosting
}

const ASSAULT_TAG: &str = "gensokyo_flight.assault";
const KICK_TAG: &str = "gensokyo_flight.kick";
const WELCOME_TAG: &str = "gensokyo_flight.welcome";
const KICKED_TAG: &str = "gensokyo_flight.kicked";

static GRANT: AttachmentType<(i32, bool)> = AttachmentType {
    namespace: "gensokyo_flight",
    name: "boost",
    default: || (0, false),
    codec: Some(AttachmentCodec { encode: encode_grant, decode: decode_grant }),
    copy_on_death: false,
    sync: false,
};

fn encode_grant(g: &(i32, bool)) -> Result<Compound, AttachmentError> {
    Ok([("pe".into(), Tag::Int(g.0)), ("on".into(), Tag::Byte(i8::from(g.1)))].into())
}

fn decode_grant(data: &Compound) -> Result<(i32, bool), AttachmentError> {
    match (data.get(&"pe".into()), data.get(&"on".into())) {
        (Some(Tag::Int(pe)), Some(Tag::Byte(on))) => Ok((*pe, *on != 0)),
        _ => Err(AttachmentError::Decode),
    }
}

static OWED: AttachmentType<f32> = AttachmentType {
    namespace: "gensokyo_flight",
    name: "boost_spent",
    default: || 0.0,
    codec: Some(AttachmentCodec { encode: encode_owed, decode: decode_owed }),
    copy_on_death: false,
    sync: false,
};

fn encode_owed(pe: &f32) -> Result<Compound, AttachmentError> {
    Ok([("pe".into(), Tag::Float(pe.to_bits()))].into())
}

fn decode_owed(data: &Compound) -> Result<f32, AttachmentError> {
    match data.get(&"pe".into()) {
        Some(Tag::Float(pe)) => Ok(f32::from_bits(*pe)),
        _ => Err(AttachmentError::Decode),
    }
}

const FLIGHT_COST: f32 = 2.5;

static GRANTED: LazyLock<Mutex<HashMap<u128, (i32, bool)>>> = LazyLock::new(Default::default);

fn boost_tick(host: &mut dyn ServerHost, tick: u64) {
    let players: Vec<u128> = host.server_players().into_iter().map(|p| p.uuid).collect();
    for player in players {
        let worn = worn_by(player);
        let holder = Holder::Player(player);
        if worn {
            let owed = OWED.get_existing(host, holder).ok().flatten().unwrap_or(0.0) * FLIGHT_COST;
            if owed > 0.0 && OWED.set(host, holder, 0.0).is_ok() && !spend(player, owed) {
                let left = heart(player).pe;
                spend(player, left);
            }
            let tags = host.player(player).and_then(|p| p.entity().tags(host)).unwrap_or_default();
            let tagged = tags.iter().any(|t| t == ASSAULT_TAG);
            if let Ok(mut a) = crate::tend_flight::ASSAULTING.lock() {
                if tagged {
                    a.insert(player, tick);
                } else {
                    a.remove(&player);
                }
            }
            if tags.iter().any(|t| t == KICK_TAG) {
                if let Some(p) = host.player(player) {
                    let _ = p.entity().remove_tag(host, KICK_TAG);
                }
                crate::tend_lance::quick_thrust(player);
            }
        }
        let h = heart(player);
        let grant = if worn { (if h.dry { 0 } else { (h.pe / FLIGHT_COST).floor() as i32 }, true) } else { (0, false) };
        let was = GRANTED.lock().ok().and_then(|g| g.get(&player).copied());
        if was != Some(grant) && (worn || was.is_some()) && GRANT.set(host, holder, grant).is_ok() {
            if let Ok(mut g) = GRANTED.lock() {
                if worn {
                    g.insert(player, grant);
                } else {
                    g.remove(&player);
                }
            }
        }
    }
}

fn flight_tick(host: &mut dyn ServerHost, tick: u64) {
    let kicks: Vec<(u32, u128)> = crate::tend_flight::KICKS.lock().map(|mut k| std::mem::take(&mut *k)).unwrap_or_default();
    for (victim, kicker) in kicks {
        let Some([yaw, pitch]) = host.player(kicker).and_then(|p| p.entity().rotation(host)) else { continue };
        let (y, p) = ((yaw as f64).to_radians(), (pitch as f64).to_radians());
        let k = crate::tend_flight::KICK_THROW;
        let v = [-y.sin() * p.cos() * k, (-p.sin() * k).max(0.4), y.cos() * p.cos() * k];
        if let Some(e) = host.entity(victim) {
            let _ = e.set_velocity(host, v);
        }
    }
    let ended: Vec<u128> = crate::tend_flight::ENDED.lock().map(|mut e| e.drain().collect()).unwrap_or_default();
    for player in ended {
        if let Some(p) = host.player(player) {
            let _ = p.entity().add_tag(host, KICKED_TAG);
        }
    }
    boost_tick(host, tick);
    if tick % 20 == 0 {
        crate::tend_flight::ASSAULTING.lock().ok().map(|mut a| a.retain(|_, t| tick.saturating_sub(*t) <= 40));
    }
}

pub(crate) fn draw_hud(host: &dyn mod_api::ClientHost, draw: &mut dyn mod_api::DrawContext) {
    if !me_wearing(host) {
        return;
    }
    let ((pe, max), (fe, fe_max), level, dry) = CLIENT.lock().map(|c| (c.pe, c.fe, c.level, c.dry)).unwrap_or_default();
    let [w, h] = draw.size();
    let right = (w / 2.0 + 91.0).round();
    let y = h - 49.0;
    let tint = if dry { Some(0xFFFF_6060) } else { None };
    for k in 0..STARS {
        let px = right - STAR_STEP * ((k % STAR_ROW) as f32 + 1.0);
        let y = y + 2.0 - (STAR_SIZE + 1.0) * (k / STAR_ROW) as f32;
        let star = f32::from(max) / STARS as f32;
        let held = f32::from(pe) - star * k as f32;
        draw.sprite(STAR_EMPTY, [0.0, 0.0, STAR_SIZE, STAR_SIZE], [px, y, STAR_SIZE, STAR_SIZE], None);
        if held >= star * 0.75 {
            draw.sprite(STAR_FULL, [0.0, 0.0, STAR_SIZE, STAR_SIZE], [px, y, STAR_SIZE, STAR_SIZE], tint);
        } else if held >= star * 0.25 {
            draw.sprite(STAR_HALF, [0.0, 0.0, STAR_SIZE, STAR_SIZE], [px, y, STAR_SIZE, STAR_SIZE], tint);
        }
    }
    let label = if dry {
        format!("Alice's heart: {pe} / {max} PE  ·  recharging to 70%")
    } else {
        format!("Alice's heart: {pe} / {max} PE  ·  right-click: danmaku, hold to charge")
    };
    draw.text(&label, [right - draw.text_width(&label), y - 32.0], 0xFF7F_D8FF, true);
    let left = right - 182.0;
    let full = if fe_max > 0 { (fe as f32 / fe_max as f32).clamp(0.0, 1.0) } else { 0.0 };
    draw.fill([left, y, 81.0, 5.0], 0xFF20_1010);
    draw.fill([left + 1.0, y + 1.0, 79.0 * full, 3.0], 0xFFE0_3030);
    let battery = if fe_max > 0 { format!("Lv {level}  ·  {fe} FE") } else { format!("Lv {level}  ·  no battery") };
    draw.text(&battery, [left, y - 10.0], if fe == 0 { 0xFFFF_5050 } else { 0xFFFF_7070 }, true);
}

const SPRITE: &str = "alice_dolls_native:entity/tlm_shanghai";
const STARS: usize = 35;
const STAR_ROW: usize = 18;
const STAR_SIZE: f32 = 7.0;
const STAR_STEP: f32 = 7.0;
const STAR_EMPTY: &str = "alice_dolls_native:gui/pe_star_container";
const STAR_FULL: &str = "alice_dolls_native:gui/pe_star_full";
const STAR_HALF: &str = "alice_dolls_native:gui/pe_star_half";
const PLAYER_TALL: f32 = 1.8;
const HELD_SCALE: f32 = 0.45;

pub(crate) fn draw(mob: &mod_api::MobRender<'_>, draw: &mut dyn mod_api::BlockEntityDrawContext) -> bool {
    use crate::tlm_shanghai as m;
    draw_at(mob, draw, m::SCALE, &m::PIVOTS, &m::QUADS, SPRITE, [None, None], [[0.0; 3]; 2], None, None)
}

pub(crate) fn draw_player(host: &dyn mod_api::ClientHost, mob: &mod_api::MobRender<'_>, draw: &mut dyn mod_api::BlockEntityDrawContext) -> bool {
    use crate::tlm_goliath as m;
    let top = m::QUADS.iter().flat_map(|q| q.1).map(|c| c[1]).fold(0.1f32, f32::max);
    let living = host.entity(mob.id).and_then(|e| host.living(e));
    let hold = |slot| living.and_then(|l| l.equipment(host, slot));
    let mut held = [hold(mod_api::EquipmentSlot::MainHand), hold(mod_api::EquipmentSlot::OffHand)];
    let stance = my_stance(host, mob.id);
    if stance.is_some_and(|(k, _)| k != crate::tend_lance::THRUST_ONE)
        && let Some(key) = mod_api::Identifier::parse(crate::tend_lance::LANCE_ITEM).ok().and_then(|i| host.item_key(&i))
    {
        held[1] = Some(mod_api::ItemStack::of(key));
    }
    if stance.is_some_and(|(k, _)| k == crate::tend_lance::THRUST_ONE)
        && let Some(key) = mod_api::Identifier::parse(crate::tend_lance::LANCE_ITEM).ok().and_then(|i| host.item_key(&i))
        && !held[0].as_ref().is_some_and(|s| s.item() == key)
    {
        held[0] = Some(mod_api::ItemStack::of(key));
    }
    let glide: Option<f32> = None;
    draw_at(mob, draw, PLAYER_TALL * WORN_SCALE as f32 / top, &m::PIVOTS, &m::QUADS, GOLIATH_SPRITE, held, m::HANDS, stance, glide)
}

const GOLIATH_SPRITE: &str = "alice_dolls_native:entity/tlm_goliath";

const FIRST_PERSON_SCALE: f32 = 1.3;
const FIRST_PERSON_LANCE: f32 = 2.6;

pub(crate) fn draw_first_person(host: &dyn mod_api::ClientHost, render: &mod_api::HandRender<'_>, draw: &mut dyn mod_api::BlockEntityDrawContext) -> bool {
    if !me_wearing(host) {
        return false;
    }
    let Ok(id) = u32::try_from(render.player_entity_id) else { return false };
    let lance = mod_api::Identifier::parse(crate::tend_lance::LANCE_ITEM).ok().and_then(|n| host.item_key(&n));
    let stance = my_stance(host, id);
    let paired = stance.is_some_and(|(k, _)| k != crate::tend_lance::THRUST_ONE);
    if render.hand == mod_api::Hand::Off && paired {
        return true;
    }
    let drawn = draw_first_person_arm(host, render, draw, id, render.hand == mod_api::Hand::Main, render.stack.cloned(), lance);
    if render.hand == mod_api::Hand::Main && paired {
        draw_first_person_arm(host, render, draw, id, false, lance.map(mod_api::ItemStack::of), lance);
    }
    drawn
}

#[allow(clippy::too_many_arguments)]
fn draw_first_person_arm(
    host: &dyn mod_api::ClientHost,
    render: &mod_api::HandRender<'_>,
    draw: &mut dyn mod_api::BlockEntityDrawContext,
    id: u32,
    main: bool,
    held: Option<mod_api::ItemStack>,
    lance: Option<mod_api::ItemKey>,
) -> bool {
    use crate::tlm_goliath as m;
    use crate::tlm_shanghai::Role;
    let (role, side, i) = if main { (Role::RightArm, 1.0f32, 0) } else { (Role::LeftArm, -1.0f32, 1) };
    let Some(pivot) = m::PIVOTS.iter().find(|(r, _)| *r == role).map(|(_, p)| *p) else { return false };
    let stance = my_stance(host, id);
    let mut stack = held;
    if main
        && stance.is_some_and(|(k, _)| k == crate::tend_lance::THRUST_ONE)
        && let Some(key) = lance
        && !stack.as_ref().is_some_and(|s| s.item() == key)
    {
        stack = Some(mod_api::ItemStack::of(key));
    }
    let long = lance.is_some_and(|k| stack.as_ref().is_some_and(|s| s.item() == k));
    let posed = stance.and_then(|(k, t)| lance_pose(k, t, role)).map(|r| -r[0]);
    let angle = posed.unwrap_or(75.0);
    let reach = posed.map_or(0.0, |a| ((a - 70.0) / 35.0).clamp(-1.0, 1.0) * 0.35);
    let lift = if main { (render.swing * std::f32::consts::PI).sin() } else { 0.0 };
    draw.push();
    draw.translate([side * 0.42, -0.5 - render.equip * 0.6 + lift * 0.1, -0.55 - reach - lift * 0.25]);
    draw.rotate_about([0.0, 1.0, 0.0], side * 8.0, [0.0; 3]);
    draw.rotate_about([1.0, 0.0, 0.0], angle - lift * 25.0, [0.0; 3]);
    draw.scale([FIRST_PERSON_SCALE; 3]);
    draw.rotate_about([0.0, 1.0, 0.0], 180.0, [0.0; 3]);
    draw.translate([-pivot[0], -pivot[1], -pivot[2]]);
    let mut drawn = false;
    for (_, corners, uv) in m::QUADS.iter().filter(|q| q.0 == role) {
        drawn |= draw.quad(GOLIATH_SPRITE, *corners, *uv, 0xFF_FF_FF);
    }
    if let Some(stack) = &stack {
        let context = if main { mod_api::ItemDisplayContext::ThirdPersonRightHand } else { mod_api::ItemDisplayContext::ThirdPersonLeftHand };
        draw.push();
        draw.translate(m::HANDS[i]);
        draw.rotate_about([1.0, 0.0, 0.0], 90.0, [0.0, 0.0, 0.0]);
        draw.rotate_about([0.0, 1.0, 0.0], 180.0, [0.0, 0.0, 0.0]);
        draw.scale([HELD_SCALE * if long { FIRST_PERSON_LANCE } else { 1.0 } / FIRST_PERSON_SCALE; 3]);
        draw.item(stack, context, None, 0);
        draw.pop();
    }
    draw.pop();
    drawn
}

fn lance_pose(kind: u8, t: f32, role: crate::tlm_shanghai::Role) -> Option<[f32; 3]> {
    use crate::tlm_shanghai::Role;
    let ease = |x: f32| x.clamp(0.0, 1.0);
    match (kind, role) {
        (crate::tend_lance::STANCE, Role::RightArm) => Some([-70.0, -20.0, 0.0]),
        (crate::tend_lance::STANCE, Role::LeftArm) => Some([-70.0, 20.0, 0.0]),
        (crate::tend_lance::STANCE, Role::RightLeg) => Some([-25.0, 0.0, 0.0]),
        (crate::tend_lance::STANCE, Role::LeftLeg) => Some([15.0, 0.0, 0.0]),
        (crate::tend_lance::SWEEPING, Role::RightArm) => {
            let k = ease((t - 0.1) / 0.3);
            Some([-85.0, 70.0 - 140.0 * k, 0.0])
        }
        (crate::tend_lance::THRUSTING, Role::RightArm | Role::LeftArm) => {
            let side = if role == Role::RightArm { -1.0 } else { 1.0 };
            let x = if t < 0.5 { -70.0 + 45.0 * ease(t / 0.5) } else { -25.0 - 80.0 * ease((t - 0.5) / 0.12) };
            Some([x, 15.0 * side, 0.0])
        }
        (crate::tend_lance::THRUST_ONE, Role::RightArm) => {
            let x = if t < 0.12 { -70.0 + 45.0 * ease(t / 0.12) } else { -25.0 - 80.0 * ease((t - 0.12) / 0.08) };
            Some([x, -15.0, 0.0])
        }
        (crate::tend_lance::THRUST_ONE, Role::RightLeg) => Some([-35.0, 0.0, 0.0]),
        (crate::tend_lance::THRUST_ONE, Role::LeftLeg) => Some([25.0, 0.0, 0.0]),
        (crate::tend_lance::THRUSTING, Role::RightLeg) => Some([-35.0, 0.0, 0.0]),
        (crate::tend_lance::THRUSTING, Role::LeftLeg) => Some([25.0, 0.0, 0.0]),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_at(
    mob: &mod_api::MobRender<'_>,
    draw: &mut dyn mod_api::BlockEntityDrawContext,
    scale: f32,
    pivots: &[(crate::tlm_shanghai::Role, [f32; 3])],
    quads: &[crate::tlm_shanghai::Quad],
    sprite: &str,
    held: [Option<mod_api::ItemStack>; 2],
    hands: [[f32; 3]; 2],
    stance: Option<(u8, f32)>,
    glide: Option<f32>,
) -> bool {
    use crate::tlm_shanghai::Role;
    let tint = if mob.hurt_time > 0 || mob.death_time > 0 { 0xFF_80_80 } else { 0xFF_FF_FF };
    let pi = std::f32::consts::PI;
    let phase = mob.walk_position * 0.6662;
    let leg = (phase.cos() * 1.4 * mob.walk_speed).to_degrees();
    let swing = crate::swing_of(mob.id);
    let mut arm = (phase + pi).cos() * mob.walk_speed;
    if swing > 0.0 {
        let eased = 1.0 - (1.0 - swing).powi(4);
        arm -= (eased * pi).sin() * 1.2 + (swing * pi).sin() * 0.525;
    }
    let left = (phase + pi).cos() * mob.walk_speed;
    let sway = (mob.age * 0.067).sin() * 3.0;
    let blinking = (mob.age as u32).wrapping_add(mob.id.wrapping_mul(37)) % 100 < 4;
    let walking = |role: Role| -> [f32; 3] {
        match role {
            Role::Head | Role::Blink => [mob.pitch, mob.head_yaw, 0.0],
            Role::Body => [0.0; 3],
            Role::RightArm => [arm.to_degrees(), 0.0, 5.0 + sway],
            Role::LeftArm => [-left.to_degrees(), 0.0, -5.0 - sway],
            Role::RightLeg => [leg, 0.0, 0.0],
            Role::LeftLeg => [-leg, 0.0, 0.0],
        }
    };
    let gliding = |role: Role| -> [f32; 3] {
        match role {
            Role::Head | Role::Blink => [-45.0, mob.head_yaw, 0.0],
            Role::Body => [0.0; 3],
            Role::RightArm => [0.0, 0.0, 12.0],
            Role::LeftArm => [0.0, 0.0, -12.0],
            Role::RightLeg => [0.0, 0.0, 4.0],
            Role::LeftLeg => [0.0, 0.0, -4.0],
        }
    };
    let pose = |role: Role| -> [f32; 3] {
        if glide.is_some() {
            return gliding(role);
        }
        stance.and_then(|(k, t)| lance_pose(k, t, role)).unwrap_or_else(|| walking(role))
    };
    let lean = match stance {
        Some((k, _)) if k != crate::tend_lance::SWEEPING => 14.0,
        _ => 0.0,
    };
    draw.push();
    draw.scale([scale; 3]);
    if let Some(mid) = glide {
        draw.rotate_about([1.0, 0.0, 0.0], 90.0 + mob.pitch, [0.0, mid, 0.0]);
    } else if lean != 0.0 {
        draw.rotate_about([1.0, 0.0, 0.0], lean, [0.0, 0.0, 0.0]);
    }
    if mob.death_time > 0 {
        let tipped = ((mob.death_time as f32 + mob.partial - 1.0) / 20.0 * 1.6).sqrt().min(1.0);
        draw.rotate_about([0.0, 0.0, 1.0], tipped * 90.0, [0.0, 0.0, 0.0]);
    }
    let mut drawn = false;
    for &(role, pivot) in pivots {
        if role == Role::Blink && !blinking {
            continue;
        }
        let rot = pose(role);
        draw.push();
        if rot[2] != 0.0 {
            draw.rotate_about([0.0, 0.0, 1.0], -rot[2], pivot);
        }
        if rot[1] != 0.0 {
            draw.rotate_about([0.0, 1.0, 0.0], -rot[1], pivot);
        }
        if rot[0] != 0.0 {
            draw.rotate_about([1.0, 0.0, 0.0], rot[0], pivot);
        }
        for (_, corners, uv) in quads.iter().filter(|q| q.0 == role) {
            drawn |= draw.quad(sprite, *corners, *uv, tint);
        }
        let hand = match role {
            Role::RightArm => Some((0, mod_api::ItemDisplayContext::ThirdPersonRightHand)),
            Role::LeftArm => Some((1, mod_api::ItemDisplayContext::ThirdPersonLeftHand)),
            _ => None,
        };
        if let Some((i, context)) = hand
            && let Some(stack) = &held[i]
        {
            draw.push();
            draw.translate(hands[i]);
            draw.rotate_about([1.0, 0.0, 0.0], 90.0, [0.0, 0.0, 0.0]);
            draw.rotate_about([0.0, 1.0, 0.0], 180.0, [0.0, 0.0, 0.0]);
            draw.scale([HELD_SCALE / scale.max(0.01); 3]);
            draw.item(stack, context, None, 0);
            draw.pop();
        }
        draw.pop();
    }
    draw.pop();
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_click_charges_and_a_tap_shoots() {
        assert_eq!(hold_step(2, (0, 0), false), HoldStep::Wait);
        assert_eq!(hold_step(7, (0, 4), false), HoldStep::Charge);
        assert_eq!(hold_step(8, (0, 8), true), HoldStep::Wait);
        assert_eq!(hold_step(15, (0, 8), true), HoldStep::Release);
        assert_eq!(hold_step(7, (0, 0), false), HoldStep::Release);
    }

    #[test]
    fn the_off_hand_shoots_only_when_its_item_has_no_use() {
        assert_eq!(off_hand("minecraft:torch", true, false, 0), OffHand::Idle);
        assert_eq!(off_hand("minecraft:totem_of_undying", false, false, 0), OffHand::Idle);
        assert_eq!(off_hand("minecraft:carved_pumpkin", true, true, 0), OffHand::Idle);
        assert_eq!(off_hand("kappa_tech:pipe", true, false, 0), OffHand::Idle);
        assert_eq!(off_hand("minecraft:ender_pearl", false, false, 0), OffHand::Used);
        assert_eq!(off_hand("minecraft:water_bucket", false, false, 0), OffHand::Used);
        assert_eq!(off_hand("minecraft:elytra", false, true, 0), OffHand::Used);
        assert_eq!(off_hand("other:wand", false, false, 0), OffHand::Used);
        assert_eq!(off_hand("minecraft:shield", false, true, 72000), OffHand::Wait);
        assert_eq!(off_hand("minecraft:bread", false, false, 32), OffHand::Wait);
    }

    #[test]
    fn her_lance_in_the_main_hand_shoots_nothing() {
        assert!(main_hand_busy(crate::tend_lance::LANCE_ITEM));
        assert!(!main_hand_busy("minecraft:diamond_sword"));
    }

    #[test]
    fn charging_tops_out_after_five_seconds() {
        assert_eq!(charge_power(0), 1.0);
        assert!(charge_power(CHARGE_TICKS - 1) < CHARGE_POWER);
        assert!((charge_power(CHARGE_TICKS) - CHARGE_POWER * 1.3).abs() < 1e-4);
        assert_eq!(charge_power(CHARGE_TICKS * 3), charge_power(CHARGE_TICKS));
        assert!((CHARGE_PE * CHARGE_TICKS as f32 - HEART_MAX / 7.0).abs() < 0.01);
    }

    #[test]
    fn her_mark_carries_its_serial_and_only_on_alice() {
        let alice = marked(ItemStack::new(ALICE_ITEM, 1), 7);
        assert_eq!(serial_of(&alice), Some(7));
        assert_eq!(serial_of(&marked(alice.clone(), 8)), Some(8));
        assert_eq!(alice.container().iter().filter(|(i, _)| *i == MARK_IN_ITEM).count(), 1);
        assert!(!is_hers(&ItemStack::new(ALICE_ITEM, 1)));
        assert!(!is_hers(&marked(ItemStack::new("alice_dolls:shanghai_doll", 1), 1)));
    }

    #[test]
    fn she_wakes_only_on_her_spot() {
        assert!(!on_spot([0.5, 64.0, 0.5]));
        assert_eq!(h("a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn the_first_slot_takes_little_and_the_rest_none() {
        PHANTOM_IDS.lock().unwrap().insert(900_001, (1, true));
        PHANTOM_IDS.lock().unwrap().insert(900_002, (1, false));
        let fifty = phantom_harm(900_001, 50.0 / FIGHTER_HARM * FIGHTER_HARM).unwrap();
        assert!(fifty > 0.0 && fifty < 50.0);
        assert_eq!(phantom_harm(900_002, 10.0), Some(0.0));
        assert_eq!(phantom_harm(900_003, 10.0), None);
    }

    #[test]
    fn those_after_the_player_come_first_then_the_nearest() {
        let mut foes = vec![(false, 2.0), (true, 20.0), (false, 9.0), (true, 5.0)];
        foes.sort_by(|a, b| foe_order(*a, *b));
        assert_eq!(foes, vec![(true, 5.0), (true, 20.0), (false, 2.0), (false, 9.0)]);
    }

    #[test]
    fn her_chips_drink_sun_and_she_has_two_rows_of_hearts() {
        let chips = vec![Some(ItemStack::new(SOLAR_ITEM, 3)), None, Some(ItemStack::new("minecraft:stone", 1)), Some(ItemStack::new(SOLAR_ITEM, 1))];
        assert_eq!(suns(&chips), 4);
        assert_eq!(pool(0), 40.0);
        assert_eq!(pool(7), 40.0);
        let mut pack = vec![Some(ItemStack::new("minecraft:dirt", 5)), None, None, None, None, None, None, None];
        assert!(seat_lance(&mut pack).is_none());
        assert_eq!(crate::tend_lance::kind_of(pack[0].as_ref().unwrap()), Some(false));
        assert_eq!(pack[1].as_ref().map(|s| s.item.as_str()), Some("minecraft:dirt"));
        assert!(grown(goals::MOSCOW) && grown(goals::GOLIATH) && !grown(goals::SHANGHAI) && !grown(goals::RUSSIA));
        assert!(crate::damage_after_armour(30.0, VIRTUAL_ARMOUR, VIRTUAL_TOUGHNESS) < crate::damage_after_armour(30.0, 20.0, 12.0));
        let b = with_bauble(ItemStack::new(ALICE_ITEM, 1), crate::NITORI_BATTERY, Some(ItemStack::new("kappa_tech:battery", 1)));
        assert!(crate::baubles_in(&b)[crate::NITORI_BATTERY].is_some());
        assert!(crate::baubles_in(&with_bauble(b, crate::NITORI_BATTERY, None))[crate::NITORI_BATTERY].is_none());
    }
}
