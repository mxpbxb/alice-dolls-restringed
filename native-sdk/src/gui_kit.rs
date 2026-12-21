//! Horizon GUI Kit: Mekanism-style machine screens for Horizon native mods, and a Java-like
//! `blit` for screens ported from Java mods. One file with no dependencies beyond `mod_api`;
//! `tools/install.py` copies it into a mod's `src/` with the mod's namespace, and the kit's
//! textures (Mekanism's GUI elements, MIT) into `assets/<namespace>/textures/gui/kit/`.
//!
//! A `Style` gives the widgets another mod's look: its panel, slot, arrow and energy bar, cut
//! from that mod's own textures by `tools/port_styles.py` into `textures/styles/<name>/`
//! (`install.py --styles` copies the ones a mod uses). Mekanism's is the default.
//!
//! Every position is in GUI pixels from the screen's top left, as Java screens give them
//! (`leftPos + x`), so a ported screen's numbers carry over as they are.
//!
//! ```ignore
//! fn screen_draw(&self, _: &dyn ClientHost, event: &mut ScreenDrawEvent<'_>) {
//!     let mut gui = gui_kit::Gui::new(&mut *event.draw, event.origin);
//!     gui.panel(176.0, 166.0);
//!     gui.title("Metallurgic Infuser", 176.0);
//!     gui.slot(gui_kit::Slot::Input, 51.0, 43.0);
//!     gui.progress(gui_kit::Progress::Right, 72.0, 47.0, 0.5, None);
//!     gui.power_bar(164.0, 15.0, 52.0, 0.75);
//! }
//! ```
#![allow(dead_code)]

use mod_api::DrawContext;

/// The namespace whose `textures/gui/kit/` holds the kit's textures (set by `install.py`).
pub const NS: &str = "alice_dolls_native";

/// The kit texture `path` (`base`, `slot/input`) as a GUI sprite name.
pub fn kit(path: &str) -> String {
    format!("{NS}:gui/kit/{path}")
}

/// Mekanism's title and label grey, its screen text green, and its power green.
pub const TITLE: u32 = 0xFF40_4040;
pub const SCREEN_TEXT: u32 = 0xFF3C_FE9A;
pub const POWER: u32 = 0xFF36_E38A;

/// A slot's frame: Mekanism's, coloured by what the slot is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Normal,
    /// Red: what goes in.
    Input,
    /// Blue: what comes out.
    Output,
    /// Green: a battery or charge slot.
    Power,
    /// Yellow: an extra input (a fuel, an infuse item).
    Extra,
}

impl Slot {
    fn texture(self) -> &'static str {
        match self {
            Self::Normal => "slot/normal",
            Self::Input => "slot/input",
            Self::Output => "slot/output",
            Self::Power => "slot/power",
            Self::Extra => "slot/extra",
        }
    }
}

/// A progress arrow: Mekanism's, empty above and full below in its texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// 32 x 8, left to right.
    Right,
    /// 48 x 8.
    LargeRight,
    /// 26 x 13 flame, burning down (a fuel's time left).
    Flame,
}

impl Progress {
    /// (texture, width, height, the full row's v).
    fn layout(self) -> (&'static str, f32, f32, f32) {
        match self {
            Self::Right => ("progress/right", 32.0, 8.0, 8.0),
            Self::LargeRight => ("progress/large_right", 48.0, 8.0, 8.0),
            Self::Flame => ("progress/flame", 13.0, 13.0, 0.0),
        }
    }
}

/// A look for the kit's widgets: Mekanism's, or another mod's, from `textures/styles/<name>/`.
/// What a style has no art for (an arrow, an energy bar) is drawn in Mekanism's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    /// Its folder under `styles/`; empty for Mekanism's.
    pub name: &'static str,
    /// The panel's corner: `panel.png` is (2 x corner + 1) square, its corners and one pixel of edge.
    pub corner: u8,
    /// `progress.png`'s arrow, width and height: empty above, full below.
    pub progress: Option<[u8; 2]>,
    /// `energy.png`'s bar, width and height: empty on the left, full on the right.
    pub energy: Option<[u8; 2]>,
    /// Whether it has 20 x 20 `button.png` and `button_on.png` (a pressed or chosen button).
    pub button: bool,
    /// Its title and label colour.
    pub title: u32,
}

const fn style(name: &'static str, corner: u8, progress: Option<[u8; 2]>, energy: Option<[u8; 2]>, button: bool) -> Style {
    Style { name, corner, progress, energy, button, title: TITLE }
}

/// Mekanism 10's machines (the kit's own textures).
pub const MEKANISM: Style = style("", 4, None, None, false);
/// Thermal Series' machines (CoFH Core's elements).
pub const THERMAL: Style = style("thermal", 4, Some([24, 16]), Some([16, 42]), false);
pub const POWAH: Style = style("powah", 4, None, None, false);
pub const REFINED_STORAGE: Style = style("refined_storage", 4, None, Some([16, 59]), false);
pub const PNEUMATICCRAFT: Style = style("pneumaticcraft", 4, None, Some([16, 42]), false);
/// Touhou Little Maid's maid screens.
pub const LITTLE_MAID: Style = style("little_maid", 4, None, None, true);
/// Vault Hunters' own screens.
pub const VAULT: Style = style("vault", 5, Some([22, 16]), None, false);
pub const CREATE: Style = style("create", 4, None, None, false);
pub const IRON_FURNACES: Style = style("iron_furnaces", 4, None, None, false);
pub const BOTANIA: Style = style("botania", 4, None, None, false);
/// Titanium's (Industrial Foregoing's machines).
pub const TITANIUM: Style = style("titanium", 4, None, None, false);
/// Sophisticated Backpacks' and Storage's.
pub const SOPHISTICATED: Style = style("sophisticated", 4, None, None, false);

/// Every style, Mekanism's first.
pub const STYLES: [Style; 12] = [MEKANISM, THERMAL, POWAH, REFINED_STORAGE, PNEUMATICCRAFT, LITTLE_MAID, VAULT, CREATE, IRON_FURNACES, BOTANIA, TITANIUM, SOPHISTICATED];

impl Style {
    /// The style named `name` ("" or "mekanism" for Mekanism's).
    pub fn named(name: &str) -> Option<Style> {
        if name == "mekanism" {
            return Some(MEKANISM);
        }
        STYLES.iter().copied().find(|s| s.name == name)
    }

    /// Its texture `part` (`panel`, `slot`) as a sprite name.
    pub fn texture(&self, part: &str) -> String {
        kit(&format!("styles/{}/{part}", self.name))
    }
}

/// A screen being drawn, at `origin`, in `style`.
pub struct Gui<'a> {
    pub draw: &'a mut dyn DrawContext,
    pub x: f32,
    pub y: f32,
    pub style: Style,
}

impl<'a> Gui<'a> {
    pub fn new(draw: &'a mut dyn DrawContext, origin: [f32; 2]) -> Self {
        Self { draw, x: origin[0], y: origin[1], style: MEKANISM }
    }

    /// This screen in `style`.
    pub fn with_style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Java's `GuiGraphics.blit(texture, x, y, u, v, w, h)`: the `w` x `h` part of GUI sprite
    /// `texture` at (`u`, `v`), drawn at (`x`, `y`) from the screen's top left. `texture` is a
    /// sprite name (`mymod:gui/machine`, `assets/mymod/textures/gui/machine.png`).
    pub fn blit(&mut self, texture: &str, x: f32, y: f32, u: f32, v: f32, w: f32, h: f32) -> bool {
        self.draw.sprite(texture, [u, v, w, h], [self.x + x, self.y + y, w, h], None)
    }

    /// `blit`, stretched into `dw` x `dh` and tinted `argb`.
    pub fn blit_scaled(&mut self, texture: &str, x: f32, y: f32, dw: f32, dh: f32, u: f32, v: f32, w: f32, h: f32, argb: Option<u32>) -> bool {
        self.draw.sprite(texture, [u, v, w, h], [self.x + x, self.y + y, dw, dh], argb)
    }

    /// A `tw` x `th` texture's nine slices, corners `c` pixels, stretched to `w` x `h` at (`x`, `y`):
    /// Mekanism's `renderBackgroundTexture`.
    pub fn nine_slice(&mut self, texture: &str, tw: f32, th: f32, c: f32, x: f32, y: f32, w: f32, h: f32) {
        let (mw, mh) = ((w - 2.0 * c).max(0.0), (h - 2.0 * c).max(0.0));
        let (sw, sh) = (tw - 2.0 * c, th - 2.0 * c);
        let cols = [(0.0, c, 0.0, c), (c, sw, c, mw), (tw - c, c, c + mw, c)];
        let rows = [(0.0, c, 0.0, c), (c, sh, c, mh), (th - c, c, c + mh, c)];
        for (u, uw, dx, dw) in cols {
            for (v, vh, dy, dh) in rows {
                if dw > 0.0 && dh > 0.0 {
                    self.draw.sprite(texture, [u, v, uw, vh], [self.x + x + dx, self.y + y + dy, dw, dh], None);
                }
            }
        }
    }

    /// The screen's background, `w` x `h`: Mekanism's grey panel.
    pub fn panel(&mut self, w: f32, h: f32) {
        self.panel_at(0.0, 0.0, w, h);
    }

    /// A panel of its own at (`x`, `y`), as Mekanism's side tabs and pop-out windows are.
    pub fn panel_at(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if self.style.name.is_empty() {
            self.nine_slice(&kit("base"), 256.0, 256.0, 4.0, x, y, w, h);
        } else {
            let c = f32::from(self.style.corner);
            let size = 2.0 * c + 1.0;
            self.nine_slice(&self.style.texture("panel"), size, size, c, x, y, w, h);
        }
    }

    /// Mekanism's dark inner screen, for lines of numbers.
    pub fn inner_screen(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.nine_slice(&kit("inner_screen"), 256.0, 256.0, 3.0, x, y, w, h);
    }

    /// A slot's frame for the item drawn at (`x`, `y`), as `Screen::slots` places it.
    /// Mekanism's slots are coloured by `kind`; other styles have the one slot.
    pub fn slot(&mut self, kind: Slot, x: f32, y: f32) {
        let texture = if self.style.name.is_empty() { kit(kind.texture()) } else { self.style.texture("slot") };
        self.blit(&texture, x - 1.0, y - 1.0, 0.0, 0.0, 18.0, 18.0);
    }

    /// A button round the item drawn at (`x`, `y`), in a slot's 18 x 18: the style's button
    /// (`on`: pressed or chosen), its 20 x 20 nine-sliced to fit, or its slot where it has none.
    pub fn button(&mut self, x: f32, y: f32, on: bool) {
        if self.style.button {
            let texture = self.style.texture(if on { "button_on" } else { "button" });
            self.nine_slice(&texture, 20.0, 20.0, 2.0, x - 1.0, y - 1.0, 18.0, 18.0);
        } else {
            self.slot(if on { Slot::Output } else { Slot::Normal }, x, y);
        }
    }

    /// The style's energy bar at (`x`, `y`), `fill` (0 to 1) from the bottom; Mekanism's 52-high
    /// power bar for a style with none. Returns the bar's width and height.
    pub fn energy(&mut self, x: f32, y: f32, fill: f32) -> [f32; 2] {
        let Some([w, h]) = self.style.energy else {
            self.power_bar(x, y, 52.0, fill);
            return [6.0, 54.0];
        };
        let (w, h) = (f32::from(w), f32::from(h));
        let texture = self.style.texture("energy");
        self.blit(&texture, x, y, 0.0, 0.0, w, h);
        let f = (h * fill.clamp(0.0, 1.0)).round();
        if f > 0.0 {
            self.blit(&texture, x, y + h - f, w, h - f, w, f);
        }
        [w, h]
    }

    /// The 162 x 76 player inventory's slot frames, its first row at (`x`, `y`) (8, 84 in vanilla).
    pub fn inventory_slots(&mut self, x: f32, y: f32) {
        for row in 0..3 {
            for col in 0..9 {
                self.slot(Slot::Normal, x + 18.0 * col as f32, y + 18.0 * row as f32);
            }
        }
        for col in 0..9 {
            self.slot(Slot::Normal, x + 18.0 * col as f32, y + 58.0);
        }
    }

    /// The screen's title, centred across `w`, as Mekanism and vanilla place it.
    pub fn title(&mut self, text: &str, w: f32) {
        let tw = self.draw.text_width(text);
        let x = self.x + ((w - tw) / 2.0).round();
        self.draw.text(text, [x, self.y + 6.0], self.style.title, false);
    }

    /// A grey label at (`x`, `y`), as the "Inventory" one.
    pub fn label(&mut self, text: &str, x: f32, y: f32) {
        self.draw.text(text, [self.x + x, self.y + y], self.style.title, false);
    }

    /// A line of the inner screen's green text.
    pub fn screen_text(&mut self, text: &str, x: f32, y: f32) {
        self.draw.text(text, [self.x + x, self.y + y], SCREEN_TEXT, false);
    }

    /// Text of any colour.
    pub fn text(&mut self, text: &str, x: f32, y: f32, argb: u32) {
        self.draw.text(text, [self.x + x, self.y + y], argb, false);
    }

    /// An inset frame `w` x `h` at (`x`, `y`): Mekanism's bar background.
    pub fn frame(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.nine_slice(&kit("bar/base"), 5.0, 5.0, 2.0, x, y, w, h);
    }

    /// Mekanism's vertical power bar: a 6 x (`height` + 2) frame at (`x`, `y`), filled `fill`
    /// (0 to 1) from the bottom with its green bar (52 high in Mekanism's machines).
    pub fn power_bar(&mut self, x: f32, y: f32, height: f32, fill: f32) {
        self.frame(x, y, 6.0, height + 2.0);
        let h = (height * fill.clamp(0.0, 1.0)).round();
        if h > 0.0 {
            let v = 52.0 * (1.0 - h / height);
            self.blit_scaled(&kit("bar/vertical_power"), x + 1.0, y + 1.0 + height - h, 4.0, h, 0.0, v, 4.0, 52.0 - v, None);
        }
    }

    /// Mekanism's horizontal power bar: a (`width` + 2) x 6 frame, filled from the left.
    pub fn horizontal_power_bar(&mut self, x: f32, y: f32, width: f32, fill: f32) {
        self.frame(x, y, width + 2.0, 6.0);
        let w = (width * fill.clamp(0.0, 1.0)).round();
        if w > 0.0 {
            self.blit_scaled(&kit("bar/horizontal_power"), x + 1.0, y + 1.0, w, 4.0, 0.0, 0.0, 52.0 * w / width, 4.0, None);
        }
    }

    /// A bar of any colour (infuse, steam, heat): a framed `w` x `h` inside, filled from the bottom.
    pub fn bar(&mut self, x: f32, y: f32, w: f32, h: f32, fill: f32, argb: u32) {
        self.frame(x, y, w + 2.0, h + 2.0);
        let f = (h * fill.clamp(0.0, 1.0)).round();
        if f > 0.0 {
            self.draw.fill([self.x + x + 1.0, self.y + y + 1.0 + h - f, w, f], argb);
            // A lighter stripe down its left, as Mekanism's bars have.
            self.draw.fill([self.x + x + 1.0, self.y + y + 1.0 + h - f, 1.0, f], lighter(argb));
        }
    }

    /// Mekanism's tall gauge (18 x 60 for a fluid or gas): a frame, `argb` filled from the bottom,
    /// and the gauge's scale over it.
    pub fn gauge(&mut self, x: f32, y: f32, fill: f32, argb: u32) {
        self.nine_slice(&kit("gauge/normal"), 5.0, 5.0, 2.0, x, y, 18.0, 60.0);
        let f = (58.0 * fill.clamp(0.0, 1.0)).round();
        if f > 0.0 {
            self.draw.fill([self.x + x + 1.0, self.y + y + 1.0 + 58.0 - f, 16.0, f], argb);
        }
        self.blit(&kit("gauge/standard"), x + 1.0, y + 1.0, 0.0, 0.0, 16.0, 58.0);
    }

    /// A progress arrow at (`x`, `y`), `fill` (0 to 1) done, its full part tinted `argb` if given.
    pub fn progress(&mut self, kind: Progress, x: f32, y: f32, fill: f32, argb: Option<u32>) {
        let fill = fill.clamp(0.0, 1.0);
        // A style's own arrow, at its own size, for the arrows (not the flame).
        if let (Some([w, h]), true) = (self.style.progress, kind != Progress::Flame) {
            let (w, h) = (f32::from(w), f32::from(h));
            let tex = self.style.texture("progress");
            self.blit(&tex, x, y, 0.0, 0.0, w, h);
            let done = (w * fill).round();
            if done > 0.0 {
                self.blit_scaled(&tex, x, y, done, h, 0.0, h, done, h, argb);
            }
            return;
        }
        let (tex, w, h, full) = kind.layout();
        let tex = kit(tex);
        if kind == Progress::Flame {
            // The flame's lit part shrinks down as the fuel burns.
            self.blit(&tex, x, y, 0.0, 0.0, w, h);
            let lit = (h * fill).round();
            if lit > 0.0 {
                self.blit_scaled(&tex, x, y + h - lit, w, lit, w, h - lit, w, lit, argb);
            }
            return;
        }
        self.blit(&tex, x, y, 0.0, 0.0, w, h);
        let done = (w * fill).round();
        if done > 0.0 {
            self.blit_scaled(&tex, x, y, done, h, 0.0, full, done, h, argb);
        }
    }

    /// One of Mekanism's 26 x 26 side tabs at (`x`, `y`) (x -26 sits it left of the panel):
    /// `energy_info`, `heat_info` or `warning_info`.
    pub fn tab(&mut self, name: &str, x: f32, y: f32) {
        self.blit(&kit(&format!("tabs/{name}")), x, y, 0.0, 0.0, 26.0, 26.0);
    }

    /// An item stack's icon at (`x`, `y`).
    pub fn item(&mut self, item: mod_api::ItemKey, x: f32, y: f32) -> bool {
        self.draw.item(item, [self.x + x, self.y + y], 16.0)
    }
}

/// Whether `at` (from the screen's top left, as the hooks give it) is over `rect` (`[x, y, w, h]`).
pub fn over(at: [f32; 2], rect: [f32; 4]) -> bool {
    at[0] >= rect[0] && at[0] < rect[0] + rect[2] && at[1] >= rect[1] && at[1] < rect[1] + rect[3]
}

/// `argb` a quarter of the way to white.
pub fn lighter(argb: u32) -> u32 {
    let [a, r, g, b] = argb.to_be_bytes();
    let up = |c: u8| c + (255 - c) / 4;
    u32::from_be_bytes([a, up(r), up(g), up(b)])
}

/// An amount of power as Mekanism shows it: `950 FE`, `12.5 kFE`, `3.20 MFE`.
pub fn fe(n: u64) -> String {
    units(n, "FE")
}

/// `n` with a metric prefix and `unit`: `950 mB`, `12.5 kmB`.
pub fn units(n: u64, unit: &str) -> String {
    const PREFIXES: [(u64, &str); 4] = [(1_000_000_000_000, "T"), (1_000_000_000, "G"), (1_000_000, "M"), (1_000, "k")];
    for (size, p) in PREFIXES {
        if n >= size {
            let v = n as f64 / size as f64;
            let s = if v >= 100.0 { format!("{v:.0}") } else if v >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") };
            return format!("{s} {p}{unit}");
        }
    }
    format!("{n} {unit}")
}

/// `have` of `max` as a whole percent.
pub fn percent(have: u64, max: u64) -> String {
    format!("{}%", if max == 0 { 0 } else { have.min(max) * 100 / max })
}

/// The tooltip of Mekanism's power bar: how much it holds.
pub fn power_lines(have: u64, max: u64) -> Vec<String> {
    vec![format!("§a{} / {}", fe(have), fe(max)), format!("§7{} full", percent(have, max))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_are_named_once_and_found() {
        for (i, s) in STYLES.iter().enumerate() {
            assert!(STYLES[..i].iter().all(|o| o.name != s.name), "{}", s.name);
            assert_eq!(Style::named(if s.name.is_empty() { "mekanism" } else { s.name }), Some(*s));
        }
        assert_eq!(LITTLE_MAID.texture("slot"), format!("{NS}:gui/kit/styles/little_maid/slot"));
        assert_eq!(Style::named("nope"), None);
    }

    #[test]
    fn power_reads_as_mekanisms() {
        assert_eq!(fe(950), "950 FE");
        assert_eq!(fe(12_500), "12.5 kFE");
        assert_eq!(fe(3_200_000), "3.20 MFE");
        assert_eq!(fe(102_400_000), "102 MFE");
        assert_eq!(percent(1, 4), "25%");
        assert_eq!(percent(5, 0), "0%");
    }

    #[test]
    fn hovering_is_inside_the_rect() {
        assert!(over([10.0, 10.0], [10.0, 10.0, 6.0, 54.0]));
        assert!(!over([16.0, 10.0], [10.0, 10.0, 6.0, 54.0]));
    }
}
