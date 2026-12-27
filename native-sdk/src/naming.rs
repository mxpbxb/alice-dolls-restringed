//! Alice names the small dolls and Goliaths: a box over her panel of your dolls (the game's own
//! text field and button). Tick one doll, type her name, and Enter or the button sends it; the
//! server names her, and the panel lists her as `Shanghai Doll "Bob"`.

use std::sync::Mutex;

use mod_api::client::widgets::{Button, Outcome, TextField, WidgetId, Widgets};
use mod_api::{ClientHost, DrawContext, ScreenView, Text};


/// The box over the open menu: the title it was made for, its widgets, the field and the button.
struct Boxes {
    title: String,
    widgets: Widgets,
    field: WidgetId,
    button: WidgetId,
}

static BOXES: Mutex<Option<Boxes>> = Mutex::new(None);
/// A name to send the server, from this client.
static TO_SEND: Mutex<Option<String>> = Mutex::new(None);
/// Names players sent, for the server's tick: the player and the name.
static RECEIVED: Mutex<Vec<(u128, String)>> = Mutex::new(Vec::new());

/// How high the box is, and the gap under it to the menu.
const HEIGHT: f32 = 20.0;
const GAP: f32 = 2.0;
const BUTTON_WIDTH: f32 = 44.0;

/// The title of Alice's panel of your dolls, where the box is.
pub(crate) const ALICE_TITLE: &str = "Alice: your dolls";

/// Where the field and the button go, over a menu at `rect`.
fn rects(rect: [f32; 4]) -> ([f32; 4], [f32; 4]) {
    let [x, y, w, _] = rect;
    let top = y - HEIGHT - GAP;
    ([x, top, w - BUTTON_WIDTH - GAP, HEIGHT], [x + w - BUTTON_WIDTH, top, BUTTON_WIDTH, HEIGHT])
}

/// Runs `f` on the box over `screen`, made for it if it is new; None when it is not Alice's panel of
/// your dolls.
fn with<R>(host: &dyn ClientHost, screen: &ScreenView<'_>, f: impl FnOnce(&mut Boxes) -> R) -> Option<R> {
    let title = screen.title.and_then(|t| host.text_string(t).ok());
    let mut boxes = BOXES.lock().ok()?;
    let Some(title) = title.filter(|t| t == ALICE_TITLE || t == crate::tend::TITLE) else {
        *boxes = None;
        return None;
    };
    if boxes.as_ref().is_none_or(|b| b.title != title) {
        let name = String::new();
        let (field_at, button_at) = rects(screen.rect);
        let mut widgets = Widgets::new();
        let mut field = TextField::new(field_at, crate::NICKNAME_MAX);
        field.set_value(&name);
        field.suggestion = name.is_empty().then(|| "Name the ticked doll".to_owned());
        field.message = "Doll name".to_owned();
        let field = widgets.add_text_field(field);
        let button = widgets.add_button(Button::new(button_at, Text::literal("Name")));
        *boxes = Some(Boxes { title, widgets, field, button });
    }
    let b = boxes.as_mut()?;
    // The screen may have moved (a resized window): the box goes with it.
    let (field_at, button_at) = rects(screen.rect);
    if let Some(field) = b.widgets.text_field_mut(b.field) {
        field.rect = field_at;
        if !field.value().is_empty() {
            field.suggestion = None;
        }
    }
    if let Some(button) = b.widgets.button_mut(b.button) {
        button.rect = button_at;
    }
    Some(f(b))
}

/// The name in the box goes to the server, and the box starts empty again.
fn submit(b: &mut Boxes) {
    let name = b.widgets.text_field(b.field).map(|f| f.value().to_owned()).unwrap_or_default();
    TO_SEND.lock().ok().map(|mut s| *s = Some(name));
    b.title.clear();
}

fn answer(b: &mut Boxes, outcome: Outcome) -> bool {
    match outcome {
        Outcome::Pressed(id) if id == b.button => submit(b),
        Outcome::Submitted(id) if id == b.field => submit(b),
        _ => {}
    }
    outcome.handled()
}

pub(crate) fn draw(host: &dyn ClientHost, draw: &mut dyn DrawContext, screen: &ScreenView<'_>) {
    with(host, screen, |b| {
        let _ = b.widgets.draw(draw, host, screen.mouse);
    });
}

/// A press over the box: true when it took it.
pub(crate) fn pressed(host: &dyn ClientHost, screen: &ScreenView<'_>, button: i32, modifiers: u32) -> bool {
    with(host, screen, |b| {
        let outcome = b.widgets.mouse_pressed(host, screen.mouse, button, modifiers);
        answer(b, outcome)
    })
    .unwrap_or(false)
}

pub(crate) fn released(host: &dyn ClientHost, screen: &ScreenView<'_>, button: i32) -> bool {
    with(host, screen, |b| b.widgets.mouse_released(button).handled()).unwrap_or(false)
}

pub(crate) fn dragged(host: &dyn ClientHost, screen: &ScreenView<'_>, button: i32) -> bool {
    with(host, screen, |b| b.widgets.mouse_dragged(host, screen.mouse, button).handled()).unwrap_or(false)
}

/// A key while the box has the focus: all but Escape are the box's, so typing an `e` doesn't
/// close the panel. True when it took it.
pub(crate) fn key(host: &dyn ClientHost, screen: &ScreenView<'_>, key: &str, modifiers: u32) -> bool {
    with(host, screen, |b| {
        if b.widgets.focused().is_none() || key == "key.keyboard.escape" {
            return false;
        }
        let outcome = b.widgets.key_pressed(host, key, modifiers);
        answer(b, outcome);
        true
    })
    .unwrap_or(false)
}

pub(crate) fn typed(host: &dyn ClientHost, screen: &ScreenView<'_>, c: char) -> bool {
    with(host, screen, |b| {
        if b.widgets.focused().is_none() {
            return false;
        }
        let outcome = b.widgets.char_typed(host, c);
        answer(b, outcome);
        true
    })
    .unwrap_or(false)
}

/// Client: the name to send the server, if one was given.
pub(crate) fn take_to_send() -> Option<String> {
    TO_SEND.lock().ok().and_then(|mut s| s.take())
}

/// Server: a player sent a name.
pub(crate) fn received(player: u128, bytes: &[u8]) {
    let Ok(name) = std::str::from_utf8(&bytes[..bytes.len().min(256)]) else { return };
    if let Ok(mut r) = RECEIVED.lock()
        && r.len() < 64
    {
        r.push((player, name.to_owned()));
    }
}

pub(crate) fn take_received() -> Vec<(u128, String)> {
    RECEIVED.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_sits_over_the_menu() {
        let (field, button) = rects([100.0, 50.0, 176.0, 222.0]);
        assert_eq!(field, [100.0, 28.0, 130.0, 20.0]);
        assert_eq!(button, [232.0, 28.0, 44.0, 20.0]);
    }
}
