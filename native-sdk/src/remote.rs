//! The Remote Controller: a doll's owner drives her with it, as if playing a second player. A
//! Receiver in her extension row answers it, and with a Camera Extension beside it they see from her
//! eyes. The parts and the Controller are Kappa Tech's; only Nitori takes them for now. She walks,
//! sprints, crouches, jumps and flies on the player's own keys, and builds from her row, its slots
//! picked with the number keys or the wheel, shown as her hotbar with her FE and PE where a player's
//! health and food are. She builds only: she mines nothing. Tab lets her go.
use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};

use mod_api::{BlockFace, ClientHost, ClipBlock, ClipFluid, Holder, Host, HostBlockStates, LevelRef, ServerHost, Text};

use crate::net::{self, Remote, RemoteInput};
use crate::stacks::DollStack;
use crate::{DOLL, doll_of, goals, known, same_kind, send_doll_packet};

/// A doll's extension slots: one row.
pub(crate) const SLOTS: usize = 9;
pub(crate) const CONTROLLER: &str = "kappa_tech:remote_controller";
pub(crate) const RECEIVER: &str = "kappa_tech:remote_receiver";
pub(crate) const CAMERA: &str = "kappa_tech:camera_extension";

/// How far from her driver she hears the Controller.
const RANGE: f64 = 64.0;
/// How far from her eyes she builds, as a player reaches.
const REACH: f64 = 4.5;
/// Ticks between two blocks she puts down with the use key held, as a player's (`rightClickDelay`).
const BUILD_EVERY: u8 = 4;
/// Ticks without a word from her driver, or without her, before she is let go.
const QUIET: u32 = 100;
/// The most inputs kept waiting for her ticks.
const QUEUE: usize = 40;
/// Inputs left waiting after a tick: more, and the oldest are used at once.
const KEEP: usize = 1;
const GONE: u32 = 40;

pub(crate) fn is_extension(item: &str) -> bool {
    matches!(item, RECEIVER | CAMERA)
}

/// Whether the doll called `name` takes the extension part `item`.
pub(crate) fn fits(name: &str, item: &str) -> bool {
    (name == goals::NITORI && (is_extension(item) || item == crate::ANCHOR_CHIP))
        || (name == goals::OOEDO && item == crate::OOEDO_CHIP)
        || (item == crate::FIRE_CHIP && name != goals::JOON)
        || item == crate::SHULK_CHIP
        || (item == crate::STACK_CHIP && matches!(name, goals::RUSSIA | goals::MOSCOW | goals::JOON | goals::GRAND_GUIGNOL))
}

// ---------------------------------------------------------------- server

struct Session {
    doll: u32,
    /// The input she moved by last tick, and those come since, one a tick in order, so she
    /// moves just as her driver's screen guessed she would.
    input: RemoteInput,
    queue: VecDeque<RemoteInput>,
    leave: bool,
    /// Wheel turns not applied yet.
    turn: i32,
    slot: usize,
    cool: u8,
    /// Ticks since her driver's last message, and since her own last tick; the view last sent.
    quiet: u32,
    unseen: u32,
    sent: Vec<u8>,
    /// Ticks to the next look at whether she may still be driven (her data, her driver's hand),
    /// and whether she had a camera then: read every `RECHECK` ticks, not each one.
    recheck: u8,
    camera: bool,
    /// Taken without a Controller: any doll, from anywhere.
    free: bool,
}

/// How often a driven doll's data and her driver's Controller are looked at again, in ticks.
const RECHECK: u8 = 10;

/// Who drives which doll.
static SESSIONS: LazyLock<Mutex<HashMap<u128, Session>>> = LazyLock::new(Default::default);

fn bar(host: &mut dyn ServerHost, player: u128, line: impl Into<String>) {
    if let Some(p) = host.player(player) {
        let _ = p.action_bar(host, Text::literal(line.into()));
    }
}

pub(crate) fn receive_input(player: u128, input: RemoteInput) {
    if let Ok(mut all) = SESSIONS.lock()
        && let Some(s) = all.get_mut(&player)
    {
        s.turn = (s.turn + i32::from(input.turn)).clamp(-64, 64);
        // Letting go isn't lost to a later message of the same tick.
        s.leave |= input.leave;
        // A client far ahead (a lag spike) skips to its newest few.
        while s.queue.len() >= QUEUE {
            s.queue.pop_front();
        }
        s.queue.push_back(input);
        s.quiet = 0;
    }
}

fn holds_controller(host: &mut dyn ServerHost, player: u128) -> bool {
    [mod_api::Hand::Main, mod_api::Hand::Off].into_iter().any(|hand| {
        mod_api::ItemPlace::PlayerHand { player, hand }.stack(host).is_some_and(|s| s.item().id(host) == CONTROLLER)
    })
}

/// Why `player` can't drive `doll` now; Ok with whether she has a Camera Extension.
fn may_drive(host: &mut dyn ServerHost, player: u128, doll: u32) -> Result<bool, &'static str> {
    if !doll_of(host, doll).is_some_and(|d| d.name == goals::NITORI) {
        return Err("Only Nitori takes a Receiver for now");
    }
    let data = DOLL.get(host, Holder::Entity(doll)).map_err(|_| "Out of signal")?;
    if data.owner != player {
        return Err("She answers only her owner's Controller");
    }
    let has = |part: &str| data.extensions.iter().flatten().any(|s| s.item == part);
    if !has(RECEIVER) {
        return Err("She has no Receiver: put one in her extension row");
    }
    if goals::base_mode(data.mode) == goals::RIDE {
        return Err("Take her off your head first");
    }
    if goals::chest_open() == Some(doll) {
        return Err("Her screen is open");
    }
    let (Some(her), Some(them)) = (host.entity(doll), host.player(player)) else { return Err("Out of signal") };
    let same = her.level(host).zip(them.level(host)).is_some_and(|(a, b)| a.dimension_id() == b.dimension_id());
    let near = her.position(host).zip(them.entity().position(host)).is_some_and(|(a, b)| distance2(a, b) <= RANGE * RANGE);
    if !same || !near {
        return Err("Out of signal");
    }
    Ok(has(CAMERA))
}

fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

/// `player` takes hold of `doll`.
pub(crate) fn start(host: &mut dyn ServerHost, player: u128, doll: u32) {
    if SESSIONS.lock().is_ok_and(|s| s.contains_key(&player)) || crate::possess::active(player) {
        return;
    }
    // With the Controller, her owner steps into her (`possess`); driving from afar stays for the
    // free hold only.
    match may_drive(host, player, doll) {
        Ok(_) => return crate::possess::start(host, player, doll),
        Err(why) => return bar(host, player, why),
    }
    #[allow(unreachable_code)]
    let camera = false;
    let look = host.player(player).and_then(|p| p.entity().rotation(host)).unwrap_or_default();
    let input = RemoteInput { yaw: look[0], pitch: look[1], ..RemoteInput::default() };
    goals::set_drive(doll, Some(drive(&input)));
    let Ok(mut all) = SESSIONS.lock() else { return };
    all.insert(player, Session { doll, input, queue: VecDeque::new(), leave: false, turn: 0, slot: 0, cool: 0, quiet: 0, unseen: 0, sent: Vec::new(), recheck: 0, camera, free: false });
    drop(all);
    bar(host, player, if camera { "Driving Nitori: Tab lets her go" } else { "Driving Nitori without a camera: Tab lets her go" });
}

/// `player` takes hold of `doll` without a Controller: any doll of anyone's, wherever she is,
/// seen from her eyes.
pub(crate) fn start_free(host: &mut dyn ServerHost, player: u128, doll: u32) {
    if let Some(old) = SESSIONS.lock().ok().and_then(|s| s.get(&player).map(|s| s.doll)) {
        if old == doll {
            return;
        }
        end(host, player, "Let go");
    }
    let Some(name) = doll_of(host, doll).map(|d| d.name) else { return bar(host, player, "She isn't loaded") };
    let Ok(data) = DOLL.get(host, Holder::Entity(doll)) else { return bar(host, player, "She isn't loaded") };
    if goals::base_mode(data.mode) == goals::RIDE {
        return bar(host, player, "Take her off your head first");
    }
    if goals::chest_open() == Some(doll) {
        return bar(host, player, "Her screen is open");
    }
    let look = host.player(player).and_then(|p| p.entity().rotation(host)).unwrap_or_default();
    let input = RemoteInput { yaw: look[0], pitch: look[1], ..RemoteInput::default() };
    goals::set_drive(doll, Some(drive(&input)));
    let Ok(mut all) = SESSIONS.lock() else { return };
    all.insert(player, Session { doll, input, queue: VecDeque::new(), leave: false, turn: 0, slot: 0, cool: 0, quiet: 0, unseen: 0, sent: Vec::new(), recheck: RECHECK, camera: true, free: true });
    drop(all);
    bar(host, player, format!("Driving {name}: Tab lets her go"));
}

/// The Controller used on nothing: `player`'s nearest Nitori that can be driven.
pub(crate) fn call(host: &mut dyn ServerHost, player: u128) {
    if SESSIONS.lock().is_ok_and(|s| s.contains_key(&player)) || crate::possess::active(player) || !crate::fresh_click(player) {
        return;
    }
    let Some(at) = host.player(player).and_then(|p| p.entity().position(host)) else { return };
    let mut dolls: Vec<(f64, u32)> = crate::owned_dolls(player)
        .into_iter()
        .filter(|id| known(*id).is_some_and(|k| k.doll.name == goals::NITORI))
        .filter_map(|id| Some((distance2(at, host.entity(id)?.position(host)?), id)))
        .collect();
    dolls.sort_by(|a, b| a.0.total_cmp(&b.0));
    let found = dolls.iter().find(|(_, id)| may_drive(host, player, *id).is_ok()).or(dolls.first());
    match found {
        Some(&(_, id)) => start(host, player, id),
        None => bar(host, player, "No Nitori in range"),
    }
}

fn drive(i: &RemoteInput) -> goals::Drive {
    goals::Drive {
        forward: f32::from(i.forward),
        left: f32::from(i.left),
        jump: i.jump,
        yaw: i.yaw,
        pitch: i.pitch,
        fly: i.fly,
        down: i.down,
        sprint: i.sprint,
        sneak: i.sneak && !i.fly,
    }
}

/// `player` lets go, and is told why.
fn end(host: &mut dyn ServerHost, player: u128, why: &str) {
    let Some(s) = SESSIONS.lock().ok().and_then(|mut all| all.remove(&player)) else { return };
    goals::set_drive(s.doll, None);
    if host.entity(s.doll).is_some() {
        // On standby, she keeps to where she was left, not where she was before.
        let holder = Holder::Entity(s.doll);
        if let Ok(mut data) = DOLL.get(host, holder)
            && data.standby_at.take().is_some()
        {
            goals::set_standby_at(s.doll, None);
            let _ = DOLL.set(host, holder, data);
        }
    }
    send_doll_packet(host, player, net::REMOTE, &net::encode_remote(None));
    bar(host, player, why);
}

/// Each server tick: drivers whose doll is gone, or who went quiet, let go.
pub(crate) fn server_tick(host: &mut dyn ServerHost) {
    let lost: Vec<u128> = match SESSIONS.lock() {
        Ok(mut all) if !all.is_empty() => all
            .iter_mut()
            .filter_map(|(player, s)| {
                s.quiet += 1;
                s.unseen += 1;
                (s.quiet > QUIET || s.unseen > GONE).then_some(*player)
            })
            .collect(),
        _ => return,
    };
    for player in lost {
        end(host, player, "Signal lost");
    }
}

/// In the tick of doll `id`, when she is driven: what her driver has her do.
pub(crate) fn doll_tick(host: &mut dyn ServerHost, id: u32) {
    if !goals::driven(id) || crate::possess::hidden_doll(id) {
        return;
    }
    let found = SESSIONS.lock().ok().and_then(|mut all| {
        let (player, s) = all.iter_mut().find(|(_, s)| s.doll == id)?;
        s.unseen = 0;
        let turn = std::mem::take(&mut s.turn);
        s.slot = turned(s.slot, turn);
        if let Some(next) = s.queue.front()
            && next.pick > 0
        {
            s.slot = usize::from(next.pick - 1);
        }
        s.cool = s.cool.saturating_sub(1);
        // Her position now is after the input she moved by last tick.
        let ack = s.input.seq;
        if let Some(next) = s.queue.pop_front() {
            s.input = next;
        }
        // Behind her driver (a slow tick): the inputs waiting longest move her now, together.
        let mut late = [0.0; 3];
        while s.queue.len() > KEEP {
            let Some(next) = s.queue.pop_front() else { break };
            let step = goals::drive_move(&drive(&s.input));
            for i in 0..3 {
                late[i] += step[i];
            }
            let (place, jump) = (s.input.place, s.input.jump);
            s.input = RemoteInput { place: next.place || place, jump: next.jump || jump, ..next };
        }
        if late != [0.0; 3] {
            goals::add_catch_up(s.doll, late);
        }
        s.input.leave |= std::mem::take(&mut s.leave);
        let check = s.recheck == 0;
        s.recheck = if check { RECHECK } else { s.recheck - 1 };
        Some((*player, s.input, s.slot, s.cool, ack, check, s.camera, s.free))
    });
    let Some((player, mut input, slot, cool, ack, check, mut camera, free)) = found else {
        goals::set_drive(id, None);
        return;
    };
    if input.leave {
        return end(host, player, "Let go");
    }
    // Her saved data and her driver's hand, every RECHECK ticks: reading them each tick lagged.
    if check && free {
        let alive = host.player(player).and_then(|p| host.living(p.entity())).and_then(|l| l.alive(host)) == Some(true);
        if !alive {
            return end(host, player, "Let go");
        }
    } else if check {
        camera = match may_drive(host, player, id) {
            Ok(camera) => camera,
            Err(why) => return end(host, player, why),
        };
        let alive = host.player(player).and_then(|p| host.living(p.entity())).and_then(|l| l.alive(host)) == Some(true);
        if !alive || !holds_controller(host, player) {
            return end(host, player, "Let go of Nitori");
        }
        if let Ok(mut all) = SESSIONS.lock()
            && let Some(s) = all.get_mut(&player)
        {
            s.camera = camera;
        }
    }
    // Flight runs on her power, a little each tick; out of it, she comes down.
    input.fly = input.fly && (crate::pe::fly(id) || goals::spend_energy(id, goals::NITORI_FLY_FE));
    goals::set_drive(id, Some(drive(&input)));
    let Some(level) = host.entity(id).and_then(|e| e.level(host)) else { return };
    let placed = input.place && cool == 0 && place(host, player, id, level, &input, slot);
    let row: Vec<net::Shown> =
        goals::inventory(id).unwrap_or_default().iter().take(SLOTS).map(|s| s.as_ref().map(|s| (s.item.clone(), s.count))).collect();
    let eye = host.entity(id).and_then(|e| e.eye_position(host)).unwrap_or_default();
    let view = net::encode_remote(Some(&Remote { id, camera, fe: goals::energy(id).unwrap_or(0), fe_max: goals::energy_cap(id), pe: crate::pe::of(id).map(|p| (p.pe.min(255) as u8, p.max.min(255) as u8)), slot: slot as u8, row, eye, ack, fly: input.fly }));
    let send = SESSIONS.lock().is_ok_and(|mut all| {
        let Some(s) = all.get_mut(&player) else { return false };
        if placed {
            s.cool = BUILD_EVERY;
        }
        // Every tick: her driver's screen keeps up with her from it.
        s.sent.clone_from(&view);
        true
    });
    if send {
        send_doll_packet(host, player, net::REMOTE, &view);
    }
}

/// `slot` moved `turn` places along her row, round its ends.
fn turned(slot: usize, turn: i32) -> usize {
    (slot as i32 + turn).rem_euclid(SLOTS as i32) as usize
}

fn look(yaw: f32, pitch: f32) -> [f64; 3] {
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()]
}

/// The block in reach of `eye` that way.
fn aim(host: &dyn Host, level: LevelRef, eye: [f64; 3], yaw: f32, pitch: f32) -> Option<mod_api::ClipHit> {
    let d = look(yaw, pitch);
    let to = [0, 1, 2].map(|i| eye[i] + d[i] * REACH);
    level.clip(host, eye, to, ClipBlock::Outline, ClipFluid::None).filter(|h| !h.miss && !h.world_border)
}

/// Whether her driver themself may change the block at `at` (adventure mode, spawn protection).
fn allowed(host: &dyn ServerHost, player: u128, at: [i32; 3], face: BlockFace, with: &mod_api::ItemStack) -> bool {
    host.player(player).is_some_and(|p| p.may_build(host) == Some(true) && p.may_use_item_at(host, at, face, with) == Some(true))
}

fn beside(at: [i32; 3], face: BlockFace) -> [i32; 3] {
    let [x, y, z] = at;
    match face {
        BlockFace::Down => [x, y - 1, z],
        BlockFace::Up => [x, y + 1, z],
        BlockFace::North => [x, y, z - 1],
        BlockFace::South => [x, y, z + 1],
        BlockFace::West => [x - 1, y, z],
        BlockFace::East => [x + 1, y, z],
        _ => at,
    }
}

/// `state` (as `/setblock` reads it) turned as a block put down on `face` by someone looking `yaw`:
/// a log along the face, a furnace facing them. Only the properties it has, and the plain ones.
fn faced(state: &str, face: BlockFace, yaw: f32) -> String {
    let Some((name, mut props)) = goals::split_state(state) else { return state.to_owned() };
    let away = ["south", "west", "north", "east"][((yaw / 90.0).round() as i32).rem_euclid(4) as usize];
    let toward = match away {
        "south" => "north",
        "north" => "south",
        "west" => "east",
        _ => "west",
    };
    let axis = match face {
        BlockFace::North | BlockFace::South => "z",
        BlockFace::West | BlockFace::East => "x",
        _ => "y",
    };
    let stairs = props.iter().any(|(k, _)| *k == "half") && props.iter().any(|(k, _)| *k == "shape");
    for (k, v) in &mut props {
        match *k {
            "facing" if matches!(*v, "north" | "south" | "east" | "west") => *v = if stairs { away } else { toward },
            "axis" => *v = axis,
            _ => {}
        }
    }
    if props.is_empty() {
        return name.to_owned();
    }
    format!("{name}[{}]", props.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(","))
}

/// She puts down the block in `slot` of her row where she looks.
fn place(host: &mut dyn ServerHost, player: u128, id: u32, level: LevelRef, input: &RemoteInput, slot: usize) -> bool {
    let Some(stack) = goals::inventory(id).and_then(|row| row.get(slot)?.clone()).filter(|s| s.count > 0) else { return false };
    // Only plain blocks: one that carries something (a full shulker box) would lose it.
    if !same_kind(&stack, &DollStack::new(stack.item.clone(), 1)) {
        bar(host, player, "Nitori puts down only plain blocks");
        return false;
    }
    let Some(default) = host.block_state_id(&stack.item) else { return false };
    let Some(eye) = host.entity(id).and_then(|e| e.eye_position(host)) else { return false };
    let Some(hit) = aim(host, level, eye, input.yaw, input.pitch) else { return false };
    let open = |host: &dyn Host, at: [i32; 3]| {
        level.block_state(host, at).and_then(|s| host.block_states().replaceable(s)) == Some(true)
    };
    let at = if open(host, hit.block) { hit.block } else { beside(hit.block, hit.face) };
    if !open(host, at) {
        return false;
    }
    // Driven, she builds for free: only her own building (auto mode) takes power for it.
    let Some(with) = stack.to_game(host) else { return false };
    if !allowed(host, player, at, hit.face, &with) {
        return false;
    }
    // Not into anyone, herself included, unless the block is one to walk through.
    let min = at.map(f64::from);
    let max = min.map(|v| v + 1.0);
    let solid = host.state_outline(default).is_none_or(|b| b.iter().any(|b| b[3] - b[0] > 0.8 && b[5] - b[2] > 0.8));
    if solid && level.entities_in(host, min, max).unwrap_or_default().into_iter().any(|e| host.living(e).is_some()) {
        return false;
    }
    let state = host
        .block_state_string(default)
        .and_then(|s| host.block_state_id(&faced(&s, hit.face, input.yaw)))
        .unwrap_or(default);
    let Some(who) = host.player(player) else { return false };
    if who.place_block(host, level, at, state, true).is_err() {
        return false;
    }
    goals::edit_inventory(id, |row| {
        if let Some(s) = row.get_mut(slot)
            && let Some(left) = s.as_mut()
        {
            left.count -= 1;
            if left.count == 0 {
                *s = None;
            }
        }
    });
    goals::mark_placed(at);
    goals::mark_swing(id);
    level.play_sound(host, "minecraft:block.stone.place", at.map(|v| f64::from(v) + 0.5), mod_api::SoundSource::Blocks, 1.0, 0.8);
    true
}

// ---------------------------------------------------------------- client

/// What this client's player drives.
#[derive(Default)]
struct Driving {
    view: Remote,
    /// Her eyes last client tick and this one.
    eyes: Option<[[f64; 3]; 2]>,
    /// Her eyes where she is drawn, last client tick and this one: the camera behind her follows these.
    shown: Option<[[f64; 3]; 2]>,
    keys: RemoteInput,
    turn: i32,
    /// A slot picked with a number key (1 to 9), not sent yet.
    pick: u8,
    /// The use key held down since driving began: she builds while it is.
    use_down: bool,
    /// Double-tap-forward sprinting, for her as for a player.
    sprint: Sprint,
    /// Client ticks since the server last spoke of her.
    quiet: u32,
    /// The last input sent, and those the server hasn't moved her by yet, to guess where she is.
    seq: u16,
    unacked: VecDeque<(u16, goals::Drive)>,
    /// Flying (jump twice to start or stop), ticks to a second jump, and the jump key last tick.
    fly: bool,
    jump_window: u8,
    jump_was: bool,
    /// Ticks since flight was asked for, so a refusal (no power) ends it.
    asked: u32,
}

/// Whether input `a` came after `b`, round the wrap.
fn after(a: u16, b: u16) -> bool {
    (a.wrapping_sub(b) as i16) > 0
}

/// Where her eyes will be once the server has used every input sent: where it last put them,
/// and each later input's move. Walking, only flight moves her up or down here.
fn guess(eye: [f64; 3], ack: u16, unacked: &VecDeque<(u16, goals::Drive)>) -> [f64; 3] {
    let mut at = eye;
    for (_, d) in unacked.iter().filter(|(seq, _)| after(*seq, ack)) {
        let step = goals::drive_move(d);
        for i in 0..3 {
            at[i] += step[i];
        }
    }
    // A long way off (blocked by a wall, say), the server's word stands.
    if (0..3).map(|i| (at[i] - eye[i]).powi(2)).sum::<f64>() > 36.0 { eye } else { at }
}

static DRIVING: Mutex<Option<Driving>> = Mutex::new(None);

pub(crate) fn receive_state(data: &[u8]) {
    let (Ok(view), Ok(mut d)) = (net::decode_remote(data), DRIVING.lock()) else { return };
    match view {
        None => *d = None,
        Some(view) => match d.as_mut().filter(|d| d.view.id == view.id) {
            Some(d) => {
                let ack = view.ack;
                d.unacked.retain(|(seq, _)| after(*seq, ack));
                d.view = view;
                d.quiet = 0;
            }
            None => *d = Some(Driving { view, ..Driving::default() }),
        },
    }
}

pub(crate) fn driving() -> bool {
    DRIVING.lock().is_ok_and(|d| d.is_some())
}

pub(crate) fn through_camera() -> bool {
    DRIVING.lock().is_ok_and(|d| d.as_ref().is_some_and(|d| d.view.camera && d.eyes.is_some()))
}

/// How far behind Nitori the camera sits, in blocks.
const CAMERA_BACK: f64 = 2.5;

/// Whether the player sees from her own eyes (first person, the default) or from behind her
/// (the game's camera key turns it).
static FIRST_PERSON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The doll whose eyes the player sees from, in first person through her camera.
pub(crate) fn first_person_doll() -> Option<u32> {
    if !FIRST_PERSON.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let d = DRIVING.lock().ok()?;
    d.as_ref().filter(|d| d.view.camera && d.eyes.is_some()).map(|d| d.view.id)
}

/// Where the camera is, `partial` of the way into this tick: at her eyes in first person, else
/// behind and a little above them, looking where the player looks, so she is seen.
pub(crate) fn camera(partial: f64, yaw: f32, pitch: f32) -> Option<[f64; 3]> {
    let d = DRIVING.lock().ok()?;
    let d = d.as_ref().filter(|d| d.view.camera)?;
    let first = FIRST_PERSON.load(std::sync::atomic::Ordering::Relaxed);
    let [was, at] = if first { d.eyes? } else { d.shown.or(d.eyes)? };
    let eye: [f64; 3] = [0, 1, 2].map(|i| was[i] + (at[i] - was[i]) * partial);
    if first {
        return Some(eye);
    }
    Some(behind(eye, yaw, pitch))
}

fn behind(eye: [f64; 3], yaw: f32, pitch: f32) -> [f64; 3] {
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    let look = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
    [eye[0] - look[0] * CAMERA_BACK, eye[1] - look[1] * CAMERA_BACK + 0.3, eye[2] - look[2] * CAMERA_BACK]
}

/// The camera type the player had before driving through a camera: given back after.
static VIEW_BEFORE: Mutex<Option<mod_api::CameraType>> = Mutex::new(None);

/// First person while seeing through Nitori's camera: from her eyes, her arms in view. The
/// game's camera key turns it to from behind her (where the player's own body is drawn), and
/// after, the view is given back as it was.
fn keep_view(host: &mut dyn ClientHost) {
    let want = through_camera();
    let Ok(mut before) = VIEW_BEFORE.lock() else { return };
    if want && before.is_some() {
        let first = host.camera_type() == mod_api::CameraType::FirstPerson;
        FIRST_PERSON.store(first, std::sync::atomic::Ordering::Relaxed);
    }
    match (want, before.is_some()) {
        (true, false) => {
            *before = Some(host.camera_type());
            host.set_camera_type(mod_api::CameraType::FirstPerson);
            FIRST_PERSON.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        (false, true) => {
            if let Some(old) = before.take() {
                host.set_camera_type(old);
            }
        }
        _ => {}
    }
}

/// Vanilla's double-tap-forward sprint, kept by hand. While any mod listens to movement input,
/// the game leaves sprinting to that mod and only sprints while the sprint key is down, so
/// without this, listening for the Remote Controller would turn double-tapping off for everyone.
#[derive(Default)]
struct Sprint {
    /// Ticks left to press forward again.
    window: u8,
    forward_was: bool,
    sneak_was: bool,
    /// Double-tapped: sprint until forward is let go.
    latched: bool,
}

/// Vanilla's window for the second tap, in ticks.
const DOUBLE_TAP: u8 = 7;

static SPRINT: Mutex<Sprint> = Mutex::new(Sprint { window: 0, forward_was: false, sneak_was: false, latched: false });

impl Sprint {
    /// One tick of keys: whether to sprint (the game still checks hunger and the rest).
    fn step(&mut self, forward: bool, backward: bool, sneak: bool) -> bool {
        self.window = self.window.saturating_sub(1);
        if self.sneak_was || backward {
            self.window = 0;
        }
        if forward && !self.forward_was {
            if self.window > 0 {
                self.latched = true;
            } else {
                self.window = DOUBLE_TAP;
            }
        }
        if !forward || backward {
            self.latched = false;
        }
        self.forward_was = forward;
        self.sneak_was = sneak;
        self.latched
    }
}

/// The player's movement keys are hers: noted, and the player stands still. Not driving, the
/// keys are left alone and sprinting works as it does without this mod.
pub(crate) fn take_keys(event: &mut mod_api::MovementInputEvent) {
    let Ok(mut d) = DRIVING.lock() else { return };
    let Some(d) = d.as_mut() else {
        drop(d);
        if let Ok(mut s) = SPRINT.lock() {
            let forward = event.forward > 1.0e-5;
            event.sprint |= s.step(forward, event.backward_key, event.sneak);
        }
        return;
    };
    let way = |plus: bool, minus: bool| i8::from(plus) - i8::from(minus);
    d.keys.forward = way(event.forward_key, event.backward_key);
    d.keys.left = way(event.left_key, event.right_key);
    d.keys.jump = event.jump;
    d.keys.sneak = event.sneak;
    d.keys.down = event.sneak;
    let tapped = d.sprint.step(event.forward_key, event.backward_key, event.sneak);
    d.keys.sprint = (event.sprint || tapped) && d.keys.forward > 0 && !event.sneak;
    event.forward = 0.0;
    event.strafe = 0.0;
    event.jump = false;
    event.sneak = false;
    event.sprint = false;
    event.forward_key = false;
    event.backward_key = false;
    event.left_key = false;
    event.right_key = false;
}

/// The wheel turned: along her row, not the hotbar. Whether it was hers.
pub(crate) fn scrolled(by: f64) -> bool {
    let Ok(mut d) = DRIVING.lock() else { return false };
    let Some(d) = d.as_mut() else { return false };
    if by != 0.0 {
        d.turn = (d.turn + if by > 0.0 { -1 } else { 1 }).clamp(-9, 9);
    }
    true
}

pub(crate) fn client_tick(host: &mut dyn ClientHost) {
    keep_view(host);
    let playing = host.playing();
    // Tab, the key itself (not a mapping), lets her go; the player list it holds open is hidden.
    let tab = playing && host.is_key_down(TAB);
    let look = host.local_player().and_then(|p| p.entity().rotation(host));
    let input = {
        let Ok(mut slot) = DRIVING.lock() else { return };
        let Some(d) = slot.as_mut() else { return };
        d.quiet += 1;
        if d.quiet > QUIET {
            *slot = None;
            return;
        }
        d.keys.leave |= tab;
        let keys = std::mem::take(&mut d.keys);
        let turn = std::mem::take(&mut d.turn) as i8;
        let pick = std::mem::take(&mut d.pick);
        // With a screen open she stands still.
        let keys = if playing { keys } else { RemoteInput { leave: keys.leave, ..RemoteInput::default() } };
        // Jump twice quickly to fly, and again to land.
        d.jump_window = d.jump_window.saturating_sub(1);
        if keys.jump && !d.jump_was {
            if d.jump_window > 0 {
                d.fly = !d.fly;
                d.asked = 0;
                d.jump_window = 0;
            } else {
                d.jump_window = 7;
            }
        }
        d.jump_was = keys.jump;
        d.asked += 1;
        if d.fly && !d.view.fly && d.asked > 40 {
            d.fly = false;
        }
        let [yaw, pitch] = look.unwrap_or_default();
        d.seq = d.seq.wrapping_add(1);
        let input = RemoteInput { place: playing && d.use_down, turn, pick, yaw, pitch, seq: d.seq, fly: d.fly, down: d.fly && keys.down, ..keys };
        d.unacked.push_back((d.seq, drive(&input)));
        while d.unacked.len() > 100 {
            d.unacked.pop_front();
        }
        // The camera goes where she will be, not where the server last saw her.
        let at = if d.view.eye == [0.0; 3] {
            host.entity(d.view.id).and_then(|e| e.eye_position(host))
        } else {
            Some(guess(d.view.eye, d.view.ack, &d.unacked))
        };
        d.eyes = at.map(|at| [d.eyes.map_or(at, |e| e[1]), at]);
        let drawn = host.entity(d.view.id).and_then(|e| e.eye_position(host));
        d.shown = drawn.map(|at| [d.shown.map_or(at, |e| e[1]), at]);
        input
    };
    let _ = host.send_payload_to_server(
        &mod_api::PayloadId(net::REMOTE_INPUT.into()),
        mod_api::PayloadBytes(net::encode_remote_input(&input)),
    );
}

/// The block she would build on, outlined as the game outlines the player's own.
pub(crate) fn draw_aim(host: &dyn ClientHost, draw: &mut dyn mod_api::WorldDrawContext) {
    let Some((id, guessed)) = DRIVING.lock().ok().and_then(|d| d.as_ref().map(|d| (d.view.id, d.eyes.map(|e| e[1])))) else { return };
    let Some(her) = host.entity(id) else { return };
    let (Some(eye), Some(level)) = (guessed.or_else(|| her.eye_position(host)), her.level(host)) else { return };
    let Some([yaw, pitch]) = host.local_player().and_then(|p| p.entity().rotation(host)) else { return };
    let Some(hit) = aim(host, level, eye, yaw, pitch) else { return };
    let boxes = level.block_state(host, hit.block).and_then(|s| host.state_outline(s)).unwrap_or_default();
    let mut lines = Vec::new();
    for b in boxes.iter().take(16) {
        let corner = |i: usize| [0, 1, 2].map(|a| f64::from(hit.block[a]) + if i >> a & 1 == 1 { b[a + 3] + 0.002 } else { b[a] - 0.002 });
        for from in 0..8usize {
            for axis in (0..3).filter(|a| from >> a & 1 == 0) {
                lines.push(mod_api::WorldLine::new(corner(from), corner(from | 1 << axis), 0xFF36_E38A, 2.0, mod_api::WorldDepth::Tested));
            }
        }
    }
    let _ = draw.lines(&lines);
}

/// A key press while driving, before the game acts on it: whether it is hers (and dropped for the
/// player). The use key builds while held; the number keys pick a slot of her row; Tab (`TAB`) lets
/// her go. Inventory, attack, drop, swap hands and pick block do nothing, so the Controller stays in
/// the player's hand and she mines nothing.
pub(crate) fn key(mapping: &str, pressed: bool) -> bool {
    let Ok(mut d) = DRIVING.lock() else { return false };
    let Some(d) = d.as_mut() else { return false };
    if mapping == "key.use" {
        d.use_down = pressed;
        return true;
    }
    if !pressed {
        return false;
    }
    match mapping {
        "key.inventory" | "key.attack" | "key.drop" | "key.swapOffhand" | "key.pickItem" => {}
        _ => match mapping.strip_prefix("key.hotbar.").and_then(|n| n.parse::<u8>().ok()) {
            Some(n @ 1..=9) => d.pick = n,
            _ => return false,
        },
    }
    true
}

/// The player's own HUD rows hidden while driving: her hotbar, power and points are drawn in their
/// place (`draw_hud`).
pub(crate) fn hides_layer(layer: &str) -> bool {
    driving()
        && matches!(
            layer,
            "minecraft:hotbar" | "minecraft:player_list" | "minecraft:player_health" | "minecraft:contextual_info_bar" | "minecraft:selected_item_name"
        )
}

/// The key that lets her go: Tab.
const TAB: &str = "key.keyboard.tab";

/// The most PE pips drawn in a row, where a player's food is.
const PIPS: usize = 16;

/// Her HUD, as a player's: her row as the game's hotbar at the bottom, the slot she builds from
/// picked out; her power as a bar where a player's health is, and her generator's Point Energy as
/// pips where their food is; a short line of what the keys do at the top.
pub(crate) fn draw_hud(host: &dyn ClientHost, draw: &mut dyn mod_api::DrawContext) {
    let Some(v) = DRIVING.lock().ok().and_then(|d| d.as_ref().map(|d| d.view.clone())) else { return };
    let [w, h] = draw.size();
    let x = (w / 2.0 - 91.0).round();
    let y = h - 22.0;
    draw.sprite("gui/sprites/hud/hotbar", [0.0, 0.0, 182.0, 22.0], [x, y, 182.0, 22.0], None);
    draw.sprite("gui/sprites/hud/hotbar_selection", [0.0, 0.0, 24.0, 23.0], [x - 1.0 + 20.0 * f32::from(v.slot), y - 1.0, 24.0, 23.0], None);
    for i in 0..SLOTS {
        if let Some(Some((item, count))) = v.row.get(i)
            && let Some(stack) = DollStack::new(item.clone(), *count).to_game(host)
        {
            let label = (*count > 1).then(|| count.to_string());
            draw.gui_draw_item_with(&stack, [x + 3.0 + 20.0 * i as f32, y + 3.0], label.as_deref());
        }
    }
    // Her power, where a player's hearts are: a red bar, its FE over it.
    let (bx, by) = (x, y - 9.0);
    let full = (f64::from(v.fe) / f64::from(v.fe_max.max(1))).clamp(0.0, 1.0) as f32;
    draw.fill([bx, by, 81.0, 5.0], 0xFF20_1010);
    draw.fill([bx + 1.0, by + 1.0, 79.0 * full, 3.0], 0xFFE0_3030);
    draw.text(&format!("{} FE", v.fe), [bx, by - 10.0], 0xFFFF_7070, true);
    // Her generator's points, where a player's food is: blue pips from the right.
    if let Some((pe, max)) = v.pe {
        let (pe, max) = (usize::from(pe), usize::from(max).min(PIPS));
        let right = x + 182.0;
        for k in 0..max {
            let px = right - 5.0 * (k + 1) as f32;
            draw.fill([px, by, 4.0, 5.0], 0xFF10_1830);
            if k < pe {
                draw.fill([px + 0.5, by + 0.5, 3.0, 4.0], 0xFF55_C8FF);
            }
        }
        let label = format!("{pe} / {max} PE");
        draw.text(&label, [right - draw.text_width(&label), by - 10.0], 0xFF7F_D8FF, true);
    }
    let line = if v.fly {
        "Nitori  ·  flying: jump to climb, sneak to sink, jump twice to land  ·  Tab: let go"
    } else {
        "Nitori  ·  jump twice to fly  ·  Tab: let go"
    };
    let tw = draw.text_width(line);
    draw.text(line, [(w - tw) / 2.0, 6.0], 0xFF7F_F5B8, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_nitori_takes_the_parts() {
        assert!(fits(goals::NITORI, RECEIVER) && fits(goals::NITORI, CAMERA));
        assert!(!fits(goals::NITORI, CONTROLLER) && !fits(goals::NITORI, "minecraft:stone"));
        assert!(!fits(goals::MARISA, RECEIVER));
    }

    #[test]
    fn the_keys_are_hers_while_driving() {
        *DRIVING.lock().unwrap() = None;
        assert!(!key("key.hotbar.3", true) && !key("key.use", true));
        *DRIVING.lock().unwrap() = Some(Driving::default());
        assert!(key("key.hotbar.3", true) && key("key.attack", true) && key("key.drop", true));
        assert!(key("key.use", true));
        assert!(!key("key.jump", true));
        {
            let d = DRIVING.lock().unwrap();
            let d = d.as_ref().unwrap();
            assert_eq!((d.pick, d.use_down, d.keys.leave), (3, true, false));
        }
        // Inventory and sprint are not hers to let go with: Tab is, read in the client tick.
        assert!(key("key.use", false) && key("key.inventory", true) && !key("key.sprint", true));
        {
            let d = DRIVING.lock().unwrap();
            let d = d.as_ref().unwrap();
            assert!(!d.use_down && !d.keys.leave);
        }
        assert!(hides_layer("minecraft:hotbar") && hides_layer("minecraft:player_health") && !hides_layer("minecraft:chat"));
        *DRIVING.lock().unwrap() = None;
        assert!(!hides_layer("minecraft:hotbar"));
    }

    #[test]
    fn she_sprints_and_crouches_as_a_player() {
        let walk = goals::Drive { forward: 1.0, ..goals::Drive::default() };
        let speed = |d: goals::Drive| (goals::drive_push(&d)[1] * 1000.0).round() as i32;
        assert_eq!(speed(walk), 200);
        assert_eq!(speed(goals::Drive { sprint: true, ..walk }), 260);
        assert_eq!(speed(goals::Drive { sneak: true, ..walk }), 60);
        let fly = goals::Drive { fly: true, ..walk };
        assert_eq!((goals::drive_move(&goals::Drive { sprint: true, ..fly })[2] * 100.0).round() as i32, 60);
    }

    #[test]
    fn the_wheel_goes_round_her_row() {
        assert_eq!((turned(0, -1), turned(8, 1), turned(3, 2)), (8, 0, 5));
    }

    #[test]
    fn blocks_face_her_and_logs_lie_along_the_face() {
        assert_eq!(faced("minecraft:furnace[facing=north,lit=false]", BlockFace::Up, 90.0), "minecraft:furnace[facing=east,lit=false]");
        assert_eq!(
            faced("minecraft:oak_stairs[facing=north,half=bottom,shape=straight]", BlockFace::Up, 0.0),
            "minecraft:oak_stairs[facing=south,half=bottom,shape=straight]"
        );
        assert_eq!(faced("minecraft:oak_log[axis=y]", BlockFace::East, 0.0), "minecraft:oak_log[axis=x]");
        assert_eq!(faced("minecraft:stone", BlockFace::Up, 0.0), "minecraft:stone");
    }

    #[test]
    fn driving_goes_where_she_looks() {
        let push = |forward, left, yaw| {
            goals::drive_push(&goals::Drive { forward, left, yaw, ..goals::Drive::default() }).map(|v| (v * 1000.0).round() as i32)
        };
        // South is +z at yaw 0; west is -x at yaw 90; left of south is east.
        assert_eq!(push(1.0, 0.0, 0.0), [0, 200]);
        assert_eq!(push(1.0, 0.0, 90.0), [-200, 0]);
        assert_eq!(push(0.0, 1.0, 0.0), [200, 0]);
        assert_eq!(push(1.0, 1.0, 0.0), [141, 141]);
        assert_eq!(push(0.0, 0.0, 45.0), [0, 0]);
    }
}

#[cfg(test)]
mod guess_tests {
    use super::*;

    #[test]
    fn the_camera_runs_ahead_by_what_the_server_has_not_used() {
        let walk = goals::Drive { forward: 1.0, ..goals::Drive::default() };
        let sent: VecDeque<(u16, goals::Drive)> = (1..=5).map(|s| (s, walk)).collect();
        // Inputs 4 and 5 not used yet: two steps south of the server's eye.
        let at = guess([0.0, 64.0, 0.0], 3, &sent);
        assert_eq!(at.map(|v| (v * 100.0).round() as i32), [0, 6400, 40]);
        // Round the wrap too.
        assert!(after(2, 65_530));
        assert!(!after(65_530, 2));
    }

    #[test]
    fn flying_she_climbs_and_goes_where_she_looks() {
        let up = goals::Drive { jump: true, fly: true, ..goals::Drive::default() };
        assert_eq!(goals::drive_move(&up).map(|v| (v * 100.0).round() as i32), [0, 25, 0]);
        let dive = goals::Drive { forward: 1.0, pitch: 90.0, fly: true, ..goals::Drive::default() };
        assert_eq!(goals::drive_move(&dive).map(|v| (v * 100.0).round() as i32), [0, -30, 0]);
        let walk = goals::Drive { forward: 1.0, pitch: 90.0, ..goals::Drive::default() };
        assert_eq!(goals::drive_move(&walk)[1], 0.0);
    }
}

#[cfg(test)]
mod sprint_tests {
    use super::Sprint;

    #[test]
    fn a_double_tap_sprints_until_forward_is_let_go() {
        let mut s = Sprint::default();
        assert!(!s.step(true, false, false));
        assert!(!s.step(false, false, false));
        assert!(s.step(true, false, false));
        assert!(s.step(true, false, false));
        assert!(!s.step(false, false, false));
    }

    #[test]
    fn a_slow_second_tap_or_holding_forward_does_not_sprint() {
        let mut s = Sprint::default();
        s.step(true, false, false);
        s.step(false, false, false);
        for _ in 0..8 {
            s.step(false, false, false);
        }
        assert!(!s.step(true, false, false));
        for _ in 0..20 {
            assert!(!s.step(true, false, false));
        }
    }

    #[test]
    fn sneaking_or_backing_between_taps_cancels() {
        let mut s = Sprint::default();
        s.step(true, false, false);
        s.step(false, false, true);
        s.step(false, false, false);
        assert!(!s.step(true, false, false));
        let mut s = Sprint::default();
        s.step(true, false, false);
        s.step(false, true, false);
        assert!(!s.step(true, false, false));
    }
}
