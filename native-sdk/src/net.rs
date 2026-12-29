//! What the server half tells each player's client, and what a client tells the server, as mod
//! messages (`net_send_to_player`, `net_send_to_server`). In single player both halves share the
//! process and could read each other's state; on a server, or as a LAN guest, they can't, so
//! everything a client draws from the dolls' goals comes in these.

/// Each tick, to each player: what to draw of the dolls in their level near them.
pub const FX: &str = "alice_dolls_native:fx";
/// A doll inventory screen opened, changed or closed: its layout, for the slot outlines and scrolling.
pub const MENU: &str = "alice_dolls_native:menu";
/// One of the player's Aya dolls took a photo: the screenshot is theirs to take.
pub const PHOTO: &str = "alice_dolls_native:photo";
/// From a client: the mouse wheel turned over a long doll inventory, rows down (negative up).
pub const ROCK_SWITCH: &str = "alice_dolls_native:rock_switch";
pub const SCROLL: &str = "alice_dolls_native:scroll";
/// From a client: the ender chest tab on Moscow's screen clicked.
pub const ENDER: &str = "alice_dolls_native:ender";
/// Client to server: a button of a doll's menu or filter screen was clicked: [button, shift, right].
pub const PANEL: &str = "alice_dolls_native:panel";
/// A doll item right-clicked in a slot of an open screen: the menu's slot.
pub const ITEM_MENU: &str = "alice_dolls_native:item_menu";
/// A doll's name, typed over her menu (client to server).
pub const NAME: &str = "alice_dolls_native:name";
/// Server to client: ask Yukari Gaps for the travel screen from this Yukari Doll (her id, u32 LE).
pub const GAPS: &str = "alice_dolls_native:gaps";
/// What Yukari Gaps reads on a player whose next travel screen lists every gap.
pub const GAPS_ALL_TAG: &str = "yukari_gap.open_all";
/// Yukari Gaps' own request for that, which the client sends on.
pub const GAPS_DOLL: &str = "yukari_gap_native:doll";
/// A click on Moscow's screen the server does itself (her slots hold more than a stack).
pub const BIG_CLICK: &str = "alice_dolls_native:big_click";

/// To every client: who wears which dolls on their back.
pub const WORN: &str = "alice_dolls_native:worn";
/// To a player: whether a phantom Satori lends them her sight (one byte).
pub const SIGHT: &str = "alice_dolls_native:sight";
/// From a client: the key that opens the storage doll on its player's back.
pub const OPEN_BACK: &str = "alice_dolls_native:open_back";
pub const TEND: &str = "alice_dolls_native:wa";

/// Joon's screen: what it shows (sent when it opens or changes; empty when it closes).
pub const JOON: &str = "alice_dolls_native:joon";
/// From a client: what was done on Joon's screen (`JoonAct`).
pub const JOON_ACT: &str = "alice_dolls_native:joon_act";

/// To a Nitori's owner, every two seconds: she is out, in that dimension, there.
pub const NITORI_AT: &str = "alice_dolls_native:nitori_at";
/// From her owner's client: the blocks of their Horizonmatica placement round her still to build.
pub const NITORI_FE: &str = "alice_dolls_native:nitori_fe";
pub const NITORI_JOBS: &str = "alice_dolls_native:nitori_jobs";
/// To a player driving a doll with a Remote Controller: what they drive (empty: no more).
pub const REMOTE: &str = "alice_dolls_native:remote";
pub const POSSESS: &str = "alice_dolls_native:possess";
/// From them, each tick: their keys and look.
pub const REMOTE_INPUT: &str = "alice_dolls_native:remote_input";
/// To a client: Satori's screen (`SatoriView`), or empty for none.
pub const SATORI: &str = "alice_dolls_native:satori";
/// From a client: what was asked of Satori on her screen (`SatoriAct`).
pub const SATORI_ACT: &str = "alice_dolls_native:satori_act";
/// The most blocks one message carries, and the bytes they may take.
pub const MAX_JOBS: usize = 256;
const MAX_JOB_BYTES: usize = 24_000;

/// The most shots and beams one message carries: a message holds 30 000 bytes.
pub const MAX_SHOTS: usize = 400;
pub const MAX_BEAMS: usize = 64;
const MAX_IDS: usize = 512;
/// The most doll names one message carries, and the most bytes of each: a full message stays
/// within what one may carry.
pub const MAX_NAMES: usize = 16;
pub const NAME_BYTES: usize = 32;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fx {
    pub shots: Vec<(u8, [f64; 3], [f64; 3])>,
    pub beams: Vec<([f64; 3], [f64; 3])>,
    pub swings: Vec<(u32, f32)>,
    pub riders: Vec<u32>,
    pub missions: Vec<u32>,
    /// Each doll near: its id, favour level, points into it, points it takes, health and max health.
    pub favour: Vec<(u32, u32, u32, u32, u32, u32)>,
    /// Each named doll near: its id and the name its owner gave it.
    pub names: Vec<(u32, String)>,
    /// Each doll near in a Pacifier: how many forms back she looks (0 her own) and whether the
    /// pacifier is drawn on her.
    pub looks: Vec<(u32, u8, bool)>,
}

const VERSION: u8 = 4;

/// The most dolls in a Pacifier one message tells of.
const MAX_LOOKS: usize = 12;

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: usize) {
        self.0.extend_from_slice(&(v.min(u16::MAX as usize) as u16).to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn vec3(&mut self, v: [f64; 3]) {
        v.iter().for_each(|&c| self.f64(c));
    }
    fn str(&mut self, s: &str) {
        let b = &s.as_bytes()[..s.len().min(1024)];
        self.u16(b.len());
        self.0.extend_from_slice(b);
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_at_checked(N)?;
        self.0 = rest;
        head.try_into().ok()
    }
    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|b| b[0])
    }
    fn u16(&mut self) -> Option<usize> {
        self.take::<2>().map(|b| usize::from(u16::from_le_bytes(b)))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take::<4>().map(u32::from_le_bytes)
    }
    fn f32(&mut self) -> Option<f32> {
        self.take::<4>().map(f32::from_le_bytes).filter(|v| v.is_finite())
    }
    fn f64(&mut self) -> Option<f64> {
        self.take::<8>().map(f64::from_le_bytes).filter(|v| v.is_finite())
    }
    fn vec3(&mut self) -> Option<[f64; 3]> {
        Some([self.f64()?, self.f64()?, self.f64()?])
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u16()?;
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        String::from_utf8(head.to_vec()).ok()
    }
    /// A count, no more than `max` (a message from a client is checked by nothing).
    fn count(&mut self, max: usize) -> Option<usize> {
        self.u16().filter(|&n| n <= max)
    }
}

pub fn encode_fx(fx: &Fx) -> Vec<u8> {
    let mut w = Writer(Vec::with_capacity(64));
    w.u8(VERSION);
    let shots = &fx.shots[..fx.shots.len().min(MAX_SHOTS)];
    w.u16(shots.len());
    for &(kind, at, was) in shots {
        w.u8(kind);
        w.vec3(at);
        w.vec3(was);
    }
    let beams = &fx.beams[..fx.beams.len().min(MAX_BEAMS)];
    w.u16(beams.len());
    for &(from, to) in beams {
        w.vec3(from);
        w.vec3(to);
    }
    let swings = &fx.swings[..fx.swings.len().min(MAX_IDS)];
    w.u16(swings.len());
    for &(id, t) in swings {
        w.u32(id);
        w.f32(t);
    }
    for ids in [&fx.riders, &fx.missions] {
        let ids = &ids[..ids.len().min(MAX_IDS)];
        w.u16(ids.len());
        ids.iter().for_each(|&id| w.u32(id));
    }
    let favour = &fx.favour[..fx.favour.len().min(MAX_IDS)];
    w.u16(favour.len());
    for &(id, level, into, need, health, max) in favour {
        w.u32(id);
        w.u32(level);
        w.u32(into);
        w.u32(need);
        w.u32(health);
        w.u32(max);
    }
    let names = &fx.names[..fx.names.len().min(MAX_NAMES)];
    w.u16(names.len());
    for (id, name) in names {
        let mut end = name.len().min(NAME_BYTES);
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        w.u32(*id);
        w.str(&name[..end]);
    }
    let looks = &fx.looks[..fx.looks.len().min(MAX_LOOKS)];
    w.u16(looks.len());
    for &(id, back, drawn) in looks {
        w.u32(id);
        w.u8(back.min(0x7F) | if drawn { 0x80 } else { 0 });
    }
    w.0
}

pub fn decode_fx(data: &[u8]) -> Option<Fx> {
    let mut r = Reader(data);
    if r.u8()? != VERSION {
        return None;
    }
    let mut fx = Fx::default();
    for _ in 0..r.count(MAX_SHOTS)? {
        fx.shots.push((r.u8()?, r.vec3()?, r.vec3()?));
    }
    for _ in 0..r.count(MAX_BEAMS)? {
        fx.beams.push((r.vec3()?, r.vec3()?));
    }
    for _ in 0..r.count(MAX_IDS)? {
        fx.swings.push((r.u32()?, r.f32()?));
    }
    for _ in 0..r.count(MAX_IDS)? {
        fx.riders.push(r.u32()?);
    }
    for _ in 0..r.count(MAX_IDS)? {
        fx.missions.push(r.u32()?);
    }
    for _ in 0..r.count(MAX_IDS)? {
        fx.favour.push((r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u32()?));
    }
    for _ in 0..r.count(MAX_NAMES)? {
        fx.names.push((r.u32()?, r.str()?.chars().take(NAME_BYTES).collect()));
    }
    for _ in 0..r.count(MAX_LOOKS)? {
        let id = r.u32()?;
        let b = r.u8()?;
        fx.looks.push((id, b & 0x7F, b & 0x80 != 0));
    }
    r.0.is_empty().then_some(fx)
}

/// Each player's name with the doll items on their back.
pub fn encode_worn(worn: &[(String, Vec<String>)]) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    let worn = &worn[..worn.len().min(MAX_IDS)];
    w.u16(worn.len());
    for (player, items) in worn {
        w.str(player);
        w.u16(items.len());
        items.iter().for_each(|i| w.str(i));
    }
    w.0
}

pub fn decode_worn(data: &[u8]) -> Option<Vec<(String, Vec<String>)>> {
    let mut r = Reader(data);
    let mut out = Vec::new();
    for _ in 0..r.count(MAX_IDS)? {
        let player = r.str()?;
        let items = (0..r.count(16)?).map(|_| r.str()).collect::<Option<Vec<String>>>()?;
        out.push((player, items));
    }
    r.0.is_empty().then_some(out)
}

/// A doll inventory screen as its viewer's client needs it: its title, the doll's slot count, which
/// of them the screen shows from where, and which of those are empty.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub title: String,
    pub total: usize,
    pub offset: usize,
    pub view: usize,
    pub empty: Vec<bool>,
    pub switch_window: Option<i32>,
    /// The shown slots holding more than an item's stack (Moscow's): the slot, its item and how
    /// many, for the client to draw the real count over the game's.
    pub big: Vec<(u16, String, u32)>,
    /// Whether the server does Moscow's clicks itself (0.43.3 on): a server from before sends the
    /// older message, without the big counts, and takes no `big_click`.
    pub big_clicks: bool,
    /// Whether this doll's slots hold more than an item's stack (Storage Chips; Moscow's always do).
    pub deep: bool,
}

/// None: the screen closed.
pub fn encode_menu(menu: Option<&Menu>) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    let Some(m) = menu else { return w.0 };
    w.str(&m.title);
    w.u16(m.total);
    w.u16(m.offset);
    w.u16(m.view);
    let empty = &m.empty[..m.empty.len().min(256)];
    w.u16(empty.len());
    empty.iter().for_each(|&e| w.u8(u8::from(e)));
    w.u8(u8::from(m.switch_window.is_some()));
    if let Some(window) = m.switch_window {
        w.u32(window as u32);
    }
    let big = &m.big[..m.big.len().min(256)];
    w.u16(big.len());
    for (slot, item, count) in big {
        w.u16(usize::from(*slot));
        w.str(item);
        w.u32(*count);
    }
    // Two bytes: with one, the shortest such message would read as one from before 0.43.3.
    if m.deep {
        w.u16(1);
    }
    w.0
}

/// The screen, or None for a closed one; Err for a message that doesn't read.
pub fn decode_menu(data: &[u8]) -> Result<Option<Menu>, ()> {
    if data.is_empty() {
        return Ok(None);
    }
    let mut r = Reader(data);
    let read = |r: &mut Reader<'_>| -> Option<Menu> {
        let title = r.str()?;
        let (total, offset, view) = (r.u16()?, r.u16()?, r.u16()?);
        let n = r.count(256)?;
        let empty = (0..n).map(|_| r.u8().map(|b| b != 0)).collect::<Option<Vec<bool>>>()?;
        // A server before 0.43.3 ends here, or with the switch window alone (4 bytes); the newer
        // message has a flag byte and the big counts' length at least, never exactly 4 bytes.
        if matches!(r.0.len(), 0 | 4) {
            let switch_window = if r.0.is_empty() { None } else { Some(r.u32()? as i32) };
            return Some(Menu { title, total, offset, view, empty, switch_window, big: Vec::new(), big_clicks: false, deep: false });
        }
        let switch_window = if r.u8()? != 0 { Some(r.u32()? as i32) } else { None };
        let n = r.count(256)?;
        let big = (0..n).map(|_| Some((r.u16()? as u16, r.str()?, r.u32()?))).collect::<Option<Vec<_>>>()?;
        let deep = !r.0.is_empty() && r.u16()? != 0;
        Some(Menu { title, total, offset, view, empty, switch_window, big, big_clicks: true, deep })
    };
    let menu = read(&mut r).ok_or(())?;
    if r.0.is_empty() { Ok(Some(menu)) } else { Err(()) }
}

/// A stack as Joon's screen shows it: item id and count.
pub type Shown = Option<(String, u32)>;

/// One of her trades on her screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShownTrade {
    /// What is paid (`joon::PAY` stacks), then what is got (`joon::GET`).
    pub parts: [Shown; crate::joon::PARTS],
    /// How many times her stock pays it out; `u32::MAX` when it pays nothing out.
    pub stock: u32,
    /// Whether the viewer has what it takes.
    pub affordable: bool,
    /// For each part, what an enchanted book in it holds ("Sharpness III, Mending"); else empty.
    pub notes: [String; crate::joon::PARTS],
    /// Her owner's screen only: whether it is hidden, and who sees it while it is.
    pub hidden: bool,
    pub shared: Vec<u128>,
}

/// A player she can be sent to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShownPlayer {
    pub uuid: u128,
    pub name: String,
    /// Seconds before she can go to them again.
    pub wait: u32,
    pub you: bool,
}

/// Joon's screen: her owner's (her trades, and who to send her to) or the visited player's (her
/// trade offer, `visitor`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JoonView {
    pub visitor: bool,
    /// Her owner's name.
    pub owner: String,
    /// Seconds left of her visit.
    pub secs: u32,
    pub trades: Vec<ShownTrade>,
    /// The viewer's own stacks (their 36 slots, then the off hand), to set trades from.
    pub items: Vec<Shown>,
    pub players: Vec<ShownPlayer>,
}

const MAX_JOON: usize = 64;

fn put_shown(w: &mut Writer, s: &Shown) {
    match s {
        Some((id, n)) => {
            w.u8(1);
            w.str(id);
            w.u32(*n);
        }
        None => w.u8(0),
    }
}

fn read_shown(r: &mut Reader<'_>) -> Option<Shown> {
    match r.u8()? {
        0 => Some(None),
        1 => Some(Some((r.str()?, r.u32()?))),
        _ => None,
    }
}

/// None: the screen closed.
pub fn encode_joon(v: Option<&JoonView>) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    let Some(v) = v else { return w.0 };
    w.u8(u8::from(v.visitor));
    w.str(&v.owner);
    w.u32(v.secs);
    let trades = &v.trades[..v.trades.len().min(MAX_JOON)];
    w.u16(trades.len());
    for t in trades {
        t.parts.iter().for_each(|p| put_shown(&mut w, p));
        w.u32(t.stock);
        w.u8(u8::from(t.affordable));
        t.notes.iter().for_each(|n| w.str(n));
        w.u8(u8::from(t.hidden));
        let shared = &t.shared[..t.shared.len().min(MAX_JOON)];
        w.u16(shared.len());
        shared.iter().for_each(|u| w.0.extend_from_slice(&u.to_le_bytes()));
    }
    let items = &v.items[..v.items.len().min(MAX_JOON)];
    w.u16(items.len());
    items.iter().for_each(|i| put_shown(&mut w, i));
    let players = &v.players[..v.players.len().min(MAX_JOON)];
    w.u16(players.len());
    for p in players {
        w.0.extend_from_slice(&p.uuid.to_le_bytes());
        w.str(&p.name);
        w.u32(p.wait);
        w.u8(u8::from(p.you));
    }
    w.0
}

/// The screen, or None for a closed one; Err for a message that doesn't read.
pub fn decode_joon(data: &[u8]) -> Result<Option<JoonView>, ()> {
    if data.is_empty() {
        return Ok(None);
    }
    let mut r = Reader(data);
    let read = |r: &mut Reader<'_>| -> Option<JoonView> {
        let visitor = r.u8()? != 0;
        let owner = r.str()?;
        let secs = r.u32()?;
        let n = r.count(MAX_JOON)?;
        let trades = (0..n)
            .map(|_| {
                let mut parts: [Shown; crate::joon::PARTS] = Default::default();
                for p in &mut parts {
                    *p = read_shown(r)?;
                }
                let (stock, affordable) = (r.u32()?, r.u8()? != 0);
                let mut notes: [String; crate::joon::PARTS] = Default::default();
                for n in &mut notes {
                    *n = r.str()?;
                }
                let hidden = r.u8()? != 0;
                let n = r.count(MAX_JOON)?;
                let shared = (0..n).map(|_| Some(u128::from_le_bytes(r.take::<16>()?))).collect::<Option<Vec<_>>>()?;
                Some(ShownTrade { parts, stock, affordable, notes, hidden, shared })
            })
            .collect::<Option<Vec<_>>>()?;
        let n = r.count(MAX_JOON)?;
        let items = (0..n).map(|_| read_shown(r)).collect::<Option<Vec<_>>>()?;
        let n = r.count(MAX_JOON)?;
        let players = (0..n)
            .map(|_| {
                let uuid = u128::from_le_bytes(r.take::<16>()?);
                Some(ShownPlayer { uuid, name: r.str()?, wait: r.u32()?, you: r.u8()? != 0 })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(JoonView { visitor, owner, secs, trades, items, players })
    };
    let v = read(&mut r).ok_or(())?;
    if r.0.is_empty() { Ok(Some(v)) } else { Err(()) }
}

/// What a player did on Joon's screen. Trades and parts are by index (parts: `0..joon::PAY` what is
/// paid, then what is got); the server checks every one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoonAct {
    /// Part `part` of trade `trade` set to what is in their slot `slot` (as `JoonView::items`
    /// counts): its whole stack, or with `one` one of it.
    Set { trade: u8, part: u8, slot: u8, one: bool },
    /// A part's count changed; 0 empties it.
    Count { trade: u8, part: u8, count: u8 },
    Delete { trade: u8 },
    /// Her stock (her own inventory) opened.
    Stock,
    Send { player: u128 },
    /// A trade made: once, or with `many` as many times as it can be.
    Trade { trade: u8, many: bool },
    /// The visited player sends her home.
    Home,
    /// The screen closed.
    Close,
    /// Part `part` of trade `trade` set to one of item `id`, picked from every item in the game.
    SetId { trade: u8, part: u8, id: String },
    /// A trade moved one place up or down her list.
    Move { trade: u8, up: bool },
    /// A trade hidden, or shown again.
    Hide { trade: u8 },
    /// A player added to or taken off who sees a hidden trade.
    Share { trade: u8, player: u128 },
}

pub fn encode_joon_act(a: JoonAct) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    match a {
        JoonAct::Set { trade, part, slot, one } => [0, trade, part, slot, u8::from(one)].iter().for_each(|&b| w.u8(b)),
        JoonAct::Count { trade, part, count } => [1, trade, part, count].iter().for_each(|&b| w.u8(b)),
        JoonAct::Delete { trade } => [2, trade].iter().for_each(|&b| w.u8(b)),
        JoonAct::Stock => w.u8(3),
        JoonAct::Send { player } => {
            w.u8(4);
            w.0.extend_from_slice(&player.to_le_bytes());
        }
        JoonAct::Trade { trade, many } => [5, trade, u8::from(many)].iter().for_each(|&b| w.u8(b)),
        JoonAct::Home => w.u8(6),
        JoonAct::Close => w.u8(7),
        JoonAct::SetId { trade, part, id } => {
            [8, trade, part].iter().for_each(|&b| w.u8(b));
            w.str(&id);
        }
        JoonAct::Move { trade, up } => [9, trade, u8::from(up)].iter().for_each(|&b| w.u8(b)),
        JoonAct::Hide { trade } => [10, trade].iter().for_each(|&b| w.u8(b)),
        JoonAct::Share { trade, player } => {
            [11, trade].iter().for_each(|&b| w.u8(b));
            w.0.extend_from_slice(&player.to_le_bytes());
        }
    }
    w.0
}

pub fn decode_joon_act(data: &[u8]) -> Option<JoonAct> {
    let mut r = Reader(data);
    let a = match r.u8()? {
        0 => JoonAct::Set { trade: r.u8()?, part: r.u8()?, slot: r.u8()?, one: r.u8()? != 0 },
        1 => JoonAct::Count { trade: r.u8()?, part: r.u8()?, count: r.u8()? },
        2 => JoonAct::Delete { trade: r.u8()? },
        3 => JoonAct::Stock,
        4 => JoonAct::Send { player: u128::from_le_bytes(r.take::<16>()?) },
        5 => JoonAct::Trade { trade: r.u8()?, many: r.u8()? != 0 },
        6 => JoonAct::Home,
        7 => JoonAct::Close,
        8 => JoonAct::SetId { trade: r.u8()?, part: r.u8()?, id: r.str()? },
        9 => JoonAct::Move { trade: r.u8()?, up: r.u8()? != 0 },
        10 => JoonAct::Hide { trade: r.u8()? },
        11 => JoonAct::Share { trade: r.u8()?, player: u128::from_le_bytes(r.take::<16>()?) },
        _ => return None,
    };
    r.0.is_empty().then_some(a)
}

/// Aya's photo: from her eyes, turned as she looks.
pub fn encode_photo(eye: [f64; 3], yaw: f32, pitch: f32) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    w.vec3(eye);
    w.f32(yaw);
    w.f32(pitch);
    w.0
}

pub fn decode_photo(data: &[u8]) -> Option<([f64; 3], f32, f32)> {
    let mut r = Reader(data);
    let photo = (r.vec3()?, r.f32()?, r.f32()?);
    r.0.is_empty().then_some(photo)
}

/// Rows a wheel turn scrolls: a client says, and no more than three at a time are believed.
pub fn decode_scroll(data: &[u8]) -> Option<i32> {
    match data {
        [b] => Some(i32::from(*b as i8).clamp(-3, 3)).filter(|&r| r != 0),
        _ => None,
    }
}

pub fn encode_scroll(rows: i32) -> Vec<u8> {
    vec![rows.clamp(-3, 3) as i8 as u8]
}

/// A click on Moscow's screen: the screen's slot, the right button or the left, shift held or not.
pub fn encode_big_click(slot: usize, right: bool, shift: bool) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    w.u16(slot);
    w.u8(u8::from(right) | u8::from(shift) << 1);
    w.0
}

pub fn decode_big_click(data: &[u8]) -> Option<(usize, bool, bool)> {
    let mut r = Reader(data);
    let slot = r.u16()?;
    let flags = r.u8()?;
    (r.0.is_empty() && flags < 4).then_some((slot, flags & 1 != 0, flags & 2 != 0))
}

/// Nitori's power and the most she holds, for her screen.
pub fn encode_nitori_fe(fe: u32, max: u32) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    w.u32(fe);
    w.u32(max);
    w.0
}

pub fn decode_nitori_fe(data: &[u8]) -> Option<(u32, u32)> {
    let mut r = Reader(data);
    let v = (r.u32()?, r.u32()?);
    r.0.is_empty().then_some(v)
}

/// Nitori `id`, in `dimension` at `at`.
pub fn encode_nitori_at(id: u32, dimension: &str, at: [f64; 3]) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    w.u32(id);
    w.str(dimension);
    w.vec3(at);
    w.0
}

pub fn decode_nitori_at(data: &[u8]) -> Option<(u32, String, [f64; 3])> {
    let mut r = Reader(data);
    let at = (r.u32()?, r.str()?, r.vec3()?);
    r.0.is_empty().then_some(at)
}

/// Nitori `id`'s blocks to build: as many as fit in a message, in their order.
/// The doll a player drives, as their screen shows her.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Remote {
    pub id: u32,
    /// She has a Camera Extension: they see through her.
    pub camera: bool,
    pub fe: u32,
    /// What her battery holds at most.
    pub fe_max: u32,
    /// The slot of her row she builds from.
    pub slot: u8,
    pub row: Vec<Shown>,
    /// Her eyes on the server, after the driver's input `ack`: the client adds what it sent since.
    pub eye: [f64; 3],
    pub ack: u16,
    pub fly: bool,
    /// Her PE Generator's Point Energy and its most, if she has one.
    pub pe: Option<(u8, u8)>,
}

pub fn encode_remote(v: Option<&Remote>) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    let Some(v) = v else { return w.0 };
    w.u32(v.id);
    w.u8(u8::from(v.camera));
    w.u32(v.fe);
    w.u8(v.slot);
    let row = &v.row[..v.row.len().min(64)];
    w.u16(row.len());
    for s in row {
        let (item, count) = s.as_ref().map_or(("", 0), |(i, c)| (i.as_str(), *c));
        w.str(item);
        w.u32(count);
    }
    for v in v.eye {
        w.f64(v);
    }
    w.u16(v.ack as usize);
    w.u8(u8::from(v.fly));
    let (pe, max) = v.pe.unwrap_or((0, 0));
    w.u8(pe);
    w.u8(max);
    w.u32(v.fe_max);
    w.0
}

/// What they drive, or None for nothing any more; Err for a message that doesn't read.
pub fn decode_remote(data: &[u8]) -> Result<Option<Remote>, ()> {
    if data.is_empty() {
        return Ok(None);
    }
    let mut r = Reader(data);
    let mut read = || -> Option<Remote> {
        let (id, camera, fe, slot) = (r.u32()?, r.u8()? != 0, r.u32()?, r.u8()?);
        let n = r.count(64)?;
        let row = (0..n).map(|_| Some((r.str()?, r.u32()?)).map(|(i, c)| (c > 0).then_some((i, c)))).collect::<Option<Vec<_>>>()?;
        let eye = [r.f64()?, r.f64()?, r.f64()?];
        let (ack, fly) = (r.u16()? as u16, r.u8()? != 0);
        let (pe, max) = (r.u8()?, r.u8()?);
        let pe = (max > 0).then_some((pe, max));
        let fe_max = r.u32().unwrap_or(crate::goals::NITORI_FE);
        Some(Remote { id, camera, fe, fe_max, slot, row, eye, ack, fly, pe })
    };
    read().map(Some).ok_or(())
}

/// A driver's keys and look, one tick's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RemoteInput {
    pub forward: i8,
    pub left: i8,
    pub jump: bool,
    /// Sprinting, and sneaking (crouched on the ground, sinking while flying).
    pub sprint: bool,
    pub sneak: bool,
    pub place: bool,
    pub leave: bool,
    /// Slots the mouse wheel moved along her row.
    pub turn: i8,
    /// A slot of her row picked with a number key, 1 to 9; 0 for none.
    pub pick: u8,
    pub yaw: f32,
    pub pitch: f32,
    /// Counts each tick's input, so the client knows which the server has used.
    pub seq: u16,
    /// Flying, and sinking (the sneak key) while flying.
    pub fly: bool,
    pub down: bool,
    /// The inventory key, in her: her menu.
    pub menu: bool,
}

pub fn encode_remote_input(i: &RemoteInput) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    w.u8(i.forward as u8);
    w.u8(i.left as u8);
    w.u8([i.jump, i.sprint, i.place, i.leave, i.fly, i.down, i.sneak, i.menu].iter().enumerate().map(|(k, b)| u8::from(*b) << k).sum());
    w.u8(i.turn as u8);
    w.u8(i.pick);
    w.f32(i.yaw);
    w.f32(i.pitch);
    w.u16(i.seq as usize);
    w.0
}

/// None for one that doesn't read, or looks nowhere.
pub fn decode_remote_input(data: &[u8]) -> Option<RemoteInput> {
    let mut r = Reader(data);
    let (forward, left) = ((r.u8()? as i8).clamp(-1, 1), (r.u8()? as i8).clamp(-1, 1));
    let keys = r.u8()?;
    let turn = (r.u8()? as i8).clamp(-9, 9);
    let pick = r.u8()?.min(9);
    let (yaw, pitch) = (r.f32()?, r.f32()?);
    let seq = r.u16()? as u16;
    if !r.0.is_empty() || !yaw.is_finite() || !pitch.is_finite() {
        return None;
    }
    let key = |k: u8| keys & (1 << k) != 0;
    Some(RemoteInput {
        forward,
        left,
        jump: key(0),
        sprint: key(1),
        place: key(2),
        leave: key(3),
        fly: key(4),
        down: key(5),
        sneak: key(6),
        menu: key(7),
        turn,
        pick,
        yaw: yaw.rem_euclid(360.0),
        pitch: pitch.clamp(-90.0, 90.0),
        seq,
    })
}

pub fn encode_jobs(id: u32, jobs: &[([i32; 3], String)]) -> Vec<u8> {
    let mut size = 0;
    let n = jobs
        .iter()
        .take(MAX_JOBS)
        .take_while(|(_, state)| {
            size += 14 + state.len().min(1024);
            size <= MAX_JOB_BYTES
        })
        .count();
    let mut w = Writer(Vec::new());
    w.u32(id);
    w.u16(n);
    for (at, state) in &jobs[..n] {
        for c in at {
            w.u32(*c as u32);
        }
        w.str(state);
    }
    w.0
}

pub fn decode_jobs(data: &[u8]) -> Option<(u32, Vec<([i32; 3], String)>)> {
    let mut r = Reader(data);
    let id = r.u32()?;
    let n = r.count(MAX_JOBS)?;
    let mut jobs = Vec::with_capacity(n);
    for _ in 0..n {
        let at = [r.u32()? as i32, r.u32()? as i32, r.u32()? as i32];
        jobs.push((at, r.str()?));
    }
    r.0.is_empty().then_some((id, jobs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_players_wear_round_trips() {
        let worn = vec![("Steve".to_owned(), vec!["alice_dolls:aya_doll".to_owned()]), ("Alex".to_owned(), Vec::new())];
        assert_eq!(decode_worn(&encode_worn(&worn)), Some(worn));
        assert_eq!(decode_worn(&encode_worn(&[])), Some(Vec::new()));
        assert_eq!(decode_worn(&[9]), None);
    }

    #[test]
    fn nitoris_blocks_reach_the_server_as_they_were() {
        let jobs: Vec<([i32; 3], String)> = (0..300)
            .map(|i| ([i, -64 + i, -i], format!("minecraft:oak_stairs[facing=east,half=bottom,shape=straight,waterlogged=false]#{i}")))
            .collect();
        let bytes = encode_jobs(9, &jobs);
        assert!(bytes.len() <= 30_000);
        let (id, back) = decode_jobs(&bytes).unwrap();
        assert_eq!(id, 9);
        assert!(!back.is_empty() && back.len() <= MAX_JOBS);
        assert_eq!(back[..], jobs[..back.len()]);
        assert_eq!(decode_nitori_at(&encode_nitori_at(3, "minecraft:the_nether", [1.5, 64.0, -2.25])), Some((3, "minecraft:the_nether".into(), [1.5, 64.0, -2.25])));
        assert_eq!(decode_jobs(&bytes[..bytes.len() - 1]), None);
    }

    #[test]
    fn what_the_dolls_show_reaches_a_client_as_it_was() {
        let fx = Fx {
            shots: vec![(0, [1.5, 64.0, -3.25], [1.0, 64.0, -3.0]), (1, [-1e6, 5.0, 2e6], [0.0; 3])],
            beams: vec![([0.0, 70.0, 0.0], [4.0, 71.0, -2.0])],
            swings: vec![(7, 0.5)],
            riders: vec![3, 9],
            missions: vec![11],
            favour: vec![(7, 2, 125, 306, 41, 72), (3, 0, 0, 100, 30, 30)],
            names: vec![(7, "Bob".into()), (3, "Shanghai ✿".into())],
            looks: vec![(7, 1, true), (3, 0, false), (9, 2, true)],
        };
        assert_eq!(decode_fx(&encode_fx(&fx)), Some(fx));
        assert_eq!(decode_fx(&encode_fx(&Fx::default())), Some(Fx::default()));
    }

    #[test]
    fn a_full_message_stays_within_what_one_may_carry() {
        let fx = Fx {
            shots: vec![(1, [0.0; 3], [0.0; 3]); 1000],
            beams: vec![([0.0; 3], [0.0; 3]); 100],
            swings: vec![(1, 0.1); 200],
            riders: vec![1; 50],
            missions: vec![1; 10],
            favour: vec![(1, 1, 1, 1, 1, 1); 200],
            names: vec![(1, "x".repeat(32)); 200],
            looks: vec![(1, 2, true); 200],
        };
        let bytes = encode_fx(&fx);
        assert!(bytes.len() <= 30_000, "{}", bytes.len());
        let back = decode_fx(&bytes).unwrap();
        assert_eq!((back.shots.len(), back.beams.len()), (MAX_SHOTS, MAX_BEAMS));
        assert_eq!(back.names.len(), MAX_NAMES);
    }

    #[test]
    fn a_broken_message_is_dropped() {
        let bytes = encode_fx(&Fx { riders: vec![1, 2], ..Fx::default() });
        assert_eq!(decode_fx(&bytes[..bytes.len() - 1]), None);
        assert_eq!(decode_fx(&[]), None);
        assert_eq!(decode_fx(&[9]), None);
        let mut nan = encode_fx(&Fx { swings: vec![(1, 0.5)], ..Fx::default() });
        // The swing's progress: just before the three empty lists' counts.
        let at = nan.len() - 2 * 3;
        nan[at - 4..at].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(decode_fx(&nan), None);
    }

    #[test]
    fn a_doll_screen_reaches_its_viewer() {
        let m = Menu { title: "Horai Doll".into(), total: 18, offset: 0, view: 18, empty: vec![true, false, true], switch_window: Some(9), big: vec![(2, "minecraft:cobblestone".into(), 200)], big_clicks: true, deep: true };
        assert_eq!(decode_big_click(&encode_big_click(40, true, false)), Some((40, true, false)));
        // 0.43.2's message: no flag byte, the switch window as the last 4 bytes or nothing.
        let mut old = Writer(Vec::new());
        old.str("Moscow Doll");
        old.u16(18);
        old.u16(0);
        old.u16(18);
        old.u16(1);
        old.u8(1);
        let without = old.0.clone();
        old.u32(7);
        let with = decode_menu(&old.0).unwrap().unwrap();
        assert_eq!((with.switch_window, with.big_clicks, with.empty), (Some(7), false, vec![true]));
        let none = decode_menu(&without).unwrap().unwrap();
        assert_eq!((none.switch_window, none.big_clicks), (None, false));
        let plain = Menu { switch_window: None, big: Vec::new(), ..m.clone() };
        assert!(decode_menu(&encode_menu(Some(&plain))).unwrap().unwrap().big_clicks);
        assert_eq!(decode_big_click(&encode_big_click(3, false, true)), Some((3, false, true)));
        assert_eq!(decode_menu(&encode_menu(Some(&m))), Ok(Some(m)));
        assert_eq!(decode_menu(&encode_menu(None)), Ok(None));
        assert_eq!(decode_menu(&[1, 0]), Err(()));
    }

    #[test]
    fn joons_screen_reaches_its_viewer() {
        let v = JoonView {
            visitor: true,
            owner: "Alice".into(),
            secs: 120,
            trades: vec![ShownTrade {
                parts: [
                    Some(("minecraft:emerald".into(), 3)),
                    None,
                    Some(("minecraft:gold_ingot".into(), 1)),
                    None,
                    Some(("minecraft:bread".into(), 6)),
                    None,
                    None,
                    Some(("minecraft:apple".into(), 2)),
                ],
                stock: 4,
                affordable: true,
                notes: std::array::from_fn(|p| if p == 1 { "Sharpness III, Mending".into() } else { String::new() }),
                hidden: true,
                shared: vec![3, u128::MAX],
            }],
            items: vec![None, Some(("minecraft:dirt".into(), 64))],
            players: vec![ShownPlayer { uuid: u128::MAX - 7, name: "Steve".into(), wait: 30, you: false }],
        };
        assert_eq!(decode_joon(&encode_joon(Some(&v))), Ok(Some(v)));
        assert_eq!(decode_joon(&encode_joon(None)), Ok(None));
        assert_eq!(decode_joon(&[1, 0]), Err(()));
        for a in [
            JoonAct::Set { trade: 2, part: 1, slot: 36, one: true },
            JoonAct::Count { trade: 0, part: 2, count: 64 },
            JoonAct::Delete { trade: 11 },
            JoonAct::Stock,
            JoonAct::Send { player: 0x1234_5678_9ABC_DEF0_1122_3344_5566_7788 },
            JoonAct::Trade { trade: 3, many: true },
            JoonAct::Home,
            JoonAct::Close,
            JoonAct::SetId { trade: 1, part: 2, id: "minecraft:water_bucket".into() },
        ] {
            assert_eq!(decode_joon_act(&encode_joon_act(a.clone())), Some(a));
        }
        assert_eq!(decode_joon_act(&[9]), None);
        assert_eq!(decode_joon_act(&[2]), None);
    }

    #[test]
    fn a_photo_and_a_scroll_read_back() {
        assert_eq!(decode_photo(&encode_photo([1.0, 2.0, 3.0], 90.0, -10.0)), Some(([1.0, 2.0, 3.0], 90.0, -10.0)));
        assert_eq!(decode_scroll(&encode_scroll(-1)), Some(-1));
        assert_eq!(decode_scroll(&encode_scroll(40)), Some(3));
        assert_eq!(decode_scroll(&[0]), None);
        assert_eq!(decode_scroll(&[1, 2]), None);
    }

    #[test]
    fn a_driver_and_their_doll_survive_the_wire() {
        let v = Remote { id: 9, camera: true, fe: 4200, fe_max: 10_000, slot: 3, row: vec![None, Some(("minecraft:stone".into(), 12))], eye: [1.5, 64.25, -3.0], ack: 65535, fly: true, pe: Some((3, 10)) };
        assert_eq!(decode_remote(&encode_remote(Some(&v))), Ok(Some(v)));
        assert_eq!(decode_remote(&encode_remote(None)), Ok(None));
        assert_eq!(decode_remote(&[1, 2]), Err(()));
        let i = RemoteInput { forward: -1, left: 1, jump: true, sprint: true, sneak: true, pick: 7, place: true, menu: true, leave: false, turn: -2, yaw: 90.0, pitch: -30.0, seq: 40_000, fly: true, down: true };
        assert_eq!(decode_remote_input(&encode_remote_input(&i)), Some(i));
        // No client pushes her past a walk, or looks nowhere.
        let fast = RemoteInput { forward: 100, left: -100, turn: 100, pitch: 500.0, ..i };
        let got = decode_remote_input(&encode_remote_input(&fast)).unwrap();
        assert_eq!((got.forward, got.left, got.turn, got.pitch), (1, -1, 9, 90.0));
        assert_eq!(decode_remote_input(&encode_remote_input(&RemoteInput { yaw: f32::NAN, ..i })), None);
    }
}

// ---- Satori ----

/// The most names of one kind Satori's screen is sent (structures, biomes or players).
pub const MAX_SATORI: usize = 4096;

/// Satori's screen: what she can look for, and who she can read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SatoriView {
    pub structures: Vec<String>,
    pub biomes: Vec<String>,
    /// Everyone else on the server: uuid and name.
    pub players: Vec<(u128, String)>,
    /// She is on her owner's head, so she reads minds: where a player is.
    pub on_head: bool,
}

pub fn encode_satori(v: Option<&SatoriView>) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    let Some(v) = v else { return w.0 };
    w.u8(u8::from(v.on_head));
    for list in [&v.structures, &v.biomes] {
        let list = &list[..list.len().min(MAX_SATORI)];
        w.u16(list.len());
        list.iter().for_each(|s| w.str(s));
    }
    let players = &v.players[..v.players.len().min(MAX_SATORI)];
    w.u16(players.len());
    for (uuid, name) in players {
        w.0.extend_from_slice(&uuid.to_le_bytes());
        w.str(name);
    }
    w.0
}

/// The screen, or None for a closed one; Err for a message that doesn't read.
pub fn decode_satori(data: &[u8]) -> Result<Option<SatoriView>, ()> {
    if data.is_empty() {
        return Ok(None);
    }
    let mut r = Reader(data);
    let read = |r: &mut Reader<'_>| -> Option<SatoriView> {
        let on_head = r.u8()? != 0;
        let mut lists = [Vec::new(), Vec::new()];
        for list in &mut lists {
            let n = r.count(MAX_SATORI)?;
            for _ in 0..n {
                list.push(r.str()?);
            }
        }
        let n = r.count(MAX_SATORI)?;
        let mut players = Vec::with_capacity(n);
        for _ in 0..n {
            players.push((u128::from_le_bytes(r.take::<16>()?), r.str()?));
        }
        let [structures, biomes] = lists;
        Some(SatoriView { structures, biomes, players, on_head })
    };
    read(&mut r).map(Some).ok_or(())
}

/// What a client asked of Satori.
#[derive(Clone, Debug, PartialEq)]
pub enum SatoriAct {
    Structure(String),
    Biome(String),
    Player(u128),
    Close,
}

pub fn encode_satori_act(a: &SatoriAct) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    match a {
        SatoriAct::Structure(id) => {
            w.u8(0);
            w.str(id);
        }
        SatoriAct::Biome(id) => {
            w.u8(1);
            w.str(id);
        }
        SatoriAct::Player(uuid) => {
            w.u8(2);
            w.0.extend_from_slice(&uuid.to_le_bytes());
        }
        SatoriAct::Close => w.u8(3),
    }
    w.0
}

pub fn decode_satori_act(data: &[u8]) -> Option<SatoriAct> {
    let mut r = Reader(data);
    let a = match r.u8()? {
        0 => SatoriAct::Structure(r.str().filter(|s| s.len() <= 256)?),
        1 => SatoriAct::Biome(r.str().filter(|s| s.len() <= 256)?),
        2 => SatoriAct::Player(u128::from_le_bytes(r.take::<16>()?)),
        3 => SatoriAct::Close,
        _ => return None,
    };
    r.0.is_empty().then_some(a)
}

#[cfg(test)]
mod satori_tests {
    use super::*;

    #[test]
    fn satori_messages_read_back() {
        let v = SatoriView {
            structures: vec!["minecraft:village_plains".into()],
            biomes: vec!["minecraft:plains".into(), "minecraft:desert".into()],
            players: vec![(7, "Koishi".into())],
            on_head: true,
        };
        assert_eq!(decode_satori(&encode_satori(Some(&v))), Ok(Some(v)));
        assert_eq!(decode_satori(&encode_satori(None)), Ok(None));
        for a in [SatoriAct::Structure("minecraft:stronghold".into()), SatoriAct::Biome("#minecraft:is_ocean".into()), SatoriAct::Player(9), SatoriAct::Close] {
            assert_eq!(decode_satori_act(&encode_satori_act(&a)), Some(a));
        }
        assert_eq!(decode_satori_act(&[9]), None);
    }
}

pub const TEND_VIEW: &str = "alice_dolls_native:wv";
pub const TEND_ACT: &str = "alice_dolls_native:wc";
pub const TEND_PE: &str = "alice_dolls_native:wp";
pub const TEND_STANCE: &str = "alice_dolls_native:ws";
/// Who of those wearing her flies an assault boost now: sent the tick it changes.
pub const TEND_GLIDE: &str = "alice_dolls_native:wg";
pub const TEND_FIRE: &str = "alice_dolls_native:wf";
/// From her wearer: what a tick of her flight cost (`tend_flight::Spent`).
pub const TEND_FLY: &str = "alice_dolls_native:wy";
/// To her wearer: their assault boost's kick landed, and it ended.
pub const KICK_B: &str = "alice_dolls_native:kick_b";
