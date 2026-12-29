//! Small reusable controls drawn in the app's style: quiet text links (with or without an
//! icon), framed and primary buttons, tabs, section headings, help text, round transport
//! buttons, labels that shorten to fit.

use egui::{Color32, FontId, Rect, Response, RichText, Sense, Stroke, Ui, Role, WidgetInfo, pos2, vec2};

use super::icons::{self, Icon};
use super::layout::{CONTROL, ICON, ROW, S1, S2, S3, row, font};
use super::theme::{Ink, ink};

/// What a control drawn here is called, for screen readers.
pub fn name(ui: &Ui, resp: &Response, role: Role, text: &str) {
    resp.widget_info(|| WidgetInfo::labeled(role, ui.is_enabled(), text));
}

/// Keyboard focus (Tab gives it; a click doesn't): a ring in the accent just outside the
/// control, so it shows where Space or Enter would act.
pub fn focus_ring(ui: &Ui, resp: &Response, rect: Rect, radius: f32) {
    if resp.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), radius + 2.0, Stroke::new(2.0, ink(ui).accent), egui::StrokeKind::Outside);
    }
}

/// The background of a song or album row: the selection's tint with a bar of the accent at
/// its left edge, or a darker step under the pointer or the keyboard's focus.
pub fn row_background(ui: &Ui, resp: &Response, rect: Rect, selected: bool) {
    let ink = ink(ui);
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 4.0, ink.selected);
        p.rect_filled(Rect::from_min_size(rect.min, vec2(2.0, rect.height())), 1.0, ink.accent);
    } else {
        let t = heat(ui, resp);
        if t > 0.0 {
            p.rect_filled(rect, 4.0, ink.row_hover.gamma_multiply(t));
        }
    }
}

/// Under the pointer or the keyboard's focus: either way, the control shows it's the one.
fn hot(resp: &Response) -> bool {
    resp.hovered() || resp.has_focus()
}

/// How hot a control is, 0 to 1: it warms and cools over `motion::HOVER` (at once when motion
/// is reduced), so a row or a link doesn't flicker as the pointer crosses it.
fn heat(ui: &Ui, resp: &Response) -> f32 {
    ui.ctx().animate_bool_with_time(resp.id.with("heat"), hot(resp), super::motion::time(ui.ctx(), super::motion::HOVER))
}

/// `cold`, warming to `warm` as the control does.
fn warm(cold: Color32, warm: Color32, t: f32) -> Color32 {
    cold.lerp_to_gamma(warm, t)
}

/// A quiet text link: muted, darkening and underlined on hover. A row tall, the words centred.
pub fn link(ui: &mut Ui, text: impl Into<String>) -> Response {
    let ink = ink(ui);
    let text = text.into();
    let galley = ui.painter().layout_no_wrap(text.clone(), FontId::proportional(font::UI), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x, ROW), Sense::click());
    name(ui, &resp, Role::Link, &text);
    focus_ring(ui, &resp, rect, 2.0);
    let t = heat(ui, &resp);
    let color = warm(ink.muted, ink.text, t);
    let top = rect.center().y - galley.size().y / 2.0;
    if t > 0.0 {
        ui.painter().hline(rect.x_range(), top + galley.size().y - 1.0, Stroke::new(0.8, color.gamma_multiply(t)));
    }
    ui.painter().galley(pos2(rect.left(), top), galley, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// An icon in its `ICON` square, `inset` in from its edges, centred on `y` from `x`.
fn icon_at(ui: &Ui, x: f32, y: f32, inset: f32, icon: Icon, color: Color32) {
    let square = Rect::from_min_size(pos2(x, y - ICON / 2.0), vec2(ICON, ICON));
    icons::paint(ui.painter(), square.shrink(inset), icon, color);
}

/// Words laid out at `x`, centred on `y`.
fn words_at(ui: &Ui, x: f32, y: f32, galley: std::sync::Arc<egui::Galley>, color: Color32) {
    let top = y - galley.size().y / 2.0;
    ui.painter().galley(pos2(x, top), galley, color);
}

/// A command: an icon and a word, muted until hovered, on a soft background when hovered.
/// Commands read as commands this way; plain `link`s stay for small in-text actions.
pub fn icon_link(ui: &mut Ui, icon: Icon, text: impl Into<String>) -> Response {
    let ink = ink(ui);
    let text = text.into();
    let galley = ui.painter().layout_no_wrap(text.clone(), FontId::proportional(font::UI), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2(icon_link_width(ui, &text), ROW), Sense::click());
    name(ui, &resp, Role::Button, &text);
    focus_ring(ui, &resp, rect, 4.0);
    let t = heat(ui, &resp);
    let color = warm(ink.muted, ink.text, t);
    if t > 0.0 {
        ui.painter().rect_filled(rect, 4.0, ink.hover.gamma_multiply(t));
    }
    let y = rect.center().y;
    icon_at(ui, rect.left() + S1, y, 1.5, icon, color);
    words_at(ui, rect.left() + S1 + ICON + S1, y, galley, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The width `icon_link` takes for these words.
pub fn icon_link_width(ui: &Ui, text: &str) -> f32 {
    S1 + ICON + S1 + text_width(ui, text, font::UI) + S1
}

/// An icon on its own, not a control, in a row beside words.
pub fn icon(ui: &mut Ui, icon: Icon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ICON, ROW), Sense::hover());
    icon_at(ui, rect.left(), rect.center().y, 1.5, icon, color);
}

/// Just an icon, for compact commands (move up, remove from list). `label` says what it does,
/// on hover and to screen readers.
pub fn icon_button(ui: &mut Ui, icon: Icon, label: &str) -> Response {
    icon_button_with(ui, icon, label, ROW, ICON - 2.0, false)
}

/// `icon_button` in a square `side` across, its icon `drawn` across, in the warning colour when
/// `warn` (something it controls needs a look).
pub fn icon_button_with(ui: &mut Ui, icon: Icon, label: &str, side: f32, drawn: f32, warn: bool) -> Response {
    let ink = ink(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    name(ui, &resp, Role::Button, label);
    focus_ring(ui, &resp, rect, 4.0);
    let t = heat(ui, &resp);
    if t > 0.0 {
        ui.painter().rect_filled(rect, 4.0, ink.hover.gamma_multiply(t));
    }
    let color = if warn { ink.warn } else { warm(ink.muted, ink.text, t) };
    icons::paint(ui.painter(), Rect::from_center_size(rect.center(), vec2(drawn, drawn)), icon, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(label)
}

/// An icon that's on or off (shuffle, repeat): in the accent with a dot beneath while on, so
/// it doesn't rest on colour alone. `drawn` is the icon's side inside the `side` square, which
/// sits in the middle of a `slot` as tall as the buttons beside it, so they share a centre line.
pub fn toggle_button(ui: &mut Ui, icon: Icon, label: &str, side: f32, slot: f32, drawn: f32, on: bool) -> Response {
    let ink = ink(ui);
    let (slot_rect, resp) = ui.allocate_exact_size(vec2(side, slot.max(side)), Sense::click());
    let rect = Rect::from_center_size(slot_rect.center(), vec2(side, side));
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), on, label));
    focus_ring(ui, &resp, rect, 4.0);
    let t = heat(ui, &resp);
    if t > 0.0 {
        ui.painter().rect_filled(rect, 4.0, ink.hover.gamma_multiply(t));
    }
    let color = if on { ink.accent } else { warm(ink.muted, ink.text, t) };
    let icon_rect = Rect::from_center_size(rect.center() - vec2(0.0, if on { 1.5 } else { 0.0 }), vec2(drawn, drawn));
    icons::paint(ui.painter(), icon_rect, icon, color);
    if on {
        ui.painter().circle_filled(pos2(rect.center().x, icon_rect.bottom() + (rect.bottom() - icon_rect.bottom()) / 2.0), 1.5, ink.accent);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(label)
}

/// The heart: filled, in the accent, on a favourite song; an outline otherwise. A click
/// changes it (⌘L does too).
pub fn heart_button(ui: &mut Ui, on: bool) -> Response {
    let ink = ink(ui);
    let label = if on { "Take out of Favorites" } else { "Add to Favorites" };
    let (rect, resp) = ui.allocate_exact_size(vec2(ROW, ROW), Sense::click());
    name(ui, &resp, Role::Button, label);
    focus_ring(ui, &resp, rect, 4.0);
    let t = heat(ui, &resp);
    if t > 0.0 {
        ui.painter().rect_filled(rect, 4.0, ink.hover.gamma_multiply(t));
    }
    let (icon, color) = if on { (Icon::Loved, ink.accent) } else { (Icon::Heart, warm(ink.muted, ink.text, t)) };
    icons::paint(ui.painter(), rect.shrink((ROW - ICON) / 2.0 + 1.0), icon, color);
    let tip = format!("{label} ({})", ui.ctx().format_shortcut(&super::keys::FAVORITE));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip)
}

/// A fact that leads somewhere: icon and text in an outlined pill.
pub fn chip(ui: &mut Ui, icon: Icon, text: impl Into<String>, color: Color32) -> Response {
    let ink = ink(ui);
    let text = text.into();
    // Never wider than its column (a long genre ends in "…"): anything wider would push the
    // column, and what's beside it, out of place.
    let pad = S1 + ICON + S1 + S1 + S1;
    let galley = truncated(ui, text.clone(), FontId::proportional(font::UI), Color32::PLACEHOLDER, ui.max_rect().width() - pad);
    let (rect, resp) = ui.allocate_exact_size(vec2(pad + galley.size().x, ROW), Sense::click());
    let resp = if galley.elided { resp.on_hover_text(&text) } else { resp };
    name(ui, &resp, Role::Button, &text);
    focus_ring(ui, &resp, rect, rect.height() / 2.0);
    let t = heat(ui, &resp);
    ui.painter().rect(rect, rect.height() / 2.0, ink.hover.gamma_multiply(t), Stroke::new(1.0, warm(ink.faint, color, t)), egui::StrokeKind::Inside);
    let y = rect.center().y;
    icon_at(ui, rect.left() + S1, y, 2.0, icon, color);
    words_at(ui, rect.left() + S1 + ICON + S1, y, galley, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A search box. Once something is typed, a clear button sits inside its right end (drawn
/// over the box, so nothing beside it moves); Esc clears it too while typing.
pub fn search_field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let ink = ink(ui);
    let edit = egui::TextEdit::singleline(text)
        .hint_text(hint)
        .desired_width(width)
        .min_size(vec2(0.0, ROW))
        .align(egui::Align2::LEFT_CENTER)
        .margin(egui::Margin { left: S1 as i8, right: S3 as i8, top: 0, bottom: 0 });
    let r = ui.add(edit);
    if (r.has_focus() || r.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        text.clear();
    }
    if !text.is_empty() {
        let rect = Rect::from_center_size(pos2(r.rect.right() - S3 / 2.0, r.rect.center().y), vec2(ICON, ICON));
        let clear = ui.interact(rect, r.id.with("clear"), Sense::click()).on_hover_text("clear (Esc)").on_hover_cursor(egui::CursorIcon::PointingHand);
        name(ui, &clear, Role::Button, "clear the search");
        focus_ring(ui, &clear, rect, ICON / 2.0);
        let t = heat(ui, &clear);
        if t > 0.0 {
            ui.painter().circle_filled(rect.center(), ICON / 2.0, ink.faint.gamma_multiply(t));
        }
        icons::paint(ui.painter(), rect.shrink(4.0), Icon::Close, warm(ink.muted, ink.text, t));
        if clear.clicked() {
            text.clear();
        }
    }
    r
}

/// A word that describes, not a control: a genre, in a small filled pill.
pub fn tag(ui: &mut Ui, text: impl Into<String>) -> Response {
    let ink = ink(ui);
    let galley = ui.painter().layout_no_wrap(text.into(), FontId::proportional(font::META), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2(S1 + galley.size().x + S1, ROW), Sense::hover());
    ui.painter().rect_filled(rect, rect.height() / 2.0, ink.chip);
    words_at(ui, rect.left() + S1, rect.center().y, galley, ink.text);
    resp
}

/// A section heading: icon, small capitals, and a hairline to the edge.
pub fn section(ui: &mut Ui, icon: Icon, title: &str) {
    let ink = ink(ui);
    row(ui, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(ICON, ICON), Sense::hover());
        icons::paint(ui.painter(), rect.shrink(1.0), icon, ink.muted);
        let r = ui.label(RichText::new(title.to_uppercase()).size(font::META).extra_letter_spacing(1.3).color(ink.text));
        ui.painter().hline(r.rect.right() + S1..=ui.max_rect().right(), r.rect.center().y, Stroke::new(0.5, ink.faint));
    });
}

/// The width of the column settings have their names in.
pub const LABEL_W: f32 = 21.0 * S1;

/// One setting: its name in a column on the left, the controls (and their help) on the right.
/// Both columns start at the top: the name lines up with the first row of controls.
pub fn setting(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let ink = ink(ui);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(LABEL_W, ROW), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_width(LABEL_W);
            ui.add(egui::Label::new(RichText::new(label).color(ink.text)).wrap());
        });
        ui.vertical(add);
    });
    ui.add_space(S2);
}

/// Explanatory text under a setting: smaller than what it explains, so the setting reads first.
pub fn help(ui: &mut Ui, text: impl Into<String>) -> Response {
    let ink = ink(ui);
    ui.add(egui::Label::new(RichText::new(text.into()).size(font::UI).color(ink.muted)).wrap())
}

/// Navigation tab: the active one is set in full ink, others muted.
pub fn tab(ui: &mut Ui, text: &str, active: bool) -> Response {
    let ink = ink(ui);
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(font::BODY), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x, ROW), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Tab, ui.is_enabled(), active, text));
    focus_ring(ui, &resp, rect, 2.0);
    let color = if active { ink.text } else { warm(ink.muted, ink.text, heat(ui, &resp)) };
    words_at(ui, rect.left(), rect.center().y, galley, color);
    if active {
        ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.5, ink.accent));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Small-caps style section label.
pub fn caps(ui: &mut Ui, text: &str) {
    let ink = ink(ui);
    ui.label(egui::RichText::new(text.to_uppercase()).size(font::CAPS).extra_letter_spacing(1.2).color(ink.muted));
}

pub fn muted(ui: &mut Ui, text: impl Into<String>) -> Response {
    let ink = ink(ui);
    ui.label(egui::RichText::new(text.into()).color(ink.muted))
}

/// A framed button for primary actions; quieter `link`s remain for secondary ones.
pub fn button(ui: &mut Ui, text: impl Into<String>) -> Response {
    framed(ui, None, text.into(), false)
}

/// The one button per screen that does the main thing: solid ink, paper-coloured text.
pub fn primary_button(ui: &mut Ui, text: impl Into<String>) -> Response {
    framed(ui, None, text.into(), true)
}

/// `button` with an icon before the words.
pub fn button_with(ui: &mut Ui, icon: Icon, text: impl Into<String>) -> Response {
    framed(ui, Some(icon), text.into(), false)
}

/// `primary_button` with an icon before the words.
pub fn primary_with(ui: &mut Ui, icon: Icon, text: impl Into<String>) -> Response {
    framed(ui, Some(icon), text.into(), true)
}

fn framed(ui: &mut Ui, icon: Option<Icon>, text: String, primary: bool) -> Response {
    let ink = ink(ui);
    let galley = ui.painter().layout_no_wrap(text.clone(), FontId::proportional(font::UI), Color32::PLACEHOLDER);
    let lead = if icon.is_some() { ICON + S1 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(S2 + lead + galley.size().x + S2, CONTROL), Sense::click());
    name(ui, &resp, Role::Button, &text);
    focus_ring(ui, &resp, rect, 6.0);
    let t = heat(ui, &resp);
    let fg = if primary {
        ui.painter().rect_filled(rect, 6.0, warm(ink.accent, pressed(&ink), t));
        ink.bg
    } else {
        ui.painter().rect(rect, 6.0, ink.hover.gamma_multiply(t), Stroke::new(1.0, warm(ink.muted, ink.text, t)), egui::StrokeKind::Inside);
        ink.text
    };
    let y = rect.center().y;
    if let Some(icon) = icon {
        icon_at(ui, rect.left() + S2, y, 1.0, icon, fg);
    }
    words_at(ui, rect.left() + S2 + lead, y, galley, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy)]
pub enum Media {
    Previous,
    Play,
    Pause,
    Next,
}

/// Round transport button with a drawn (font-independent) icon. The circle is `size` across and
/// centred in a `slot` tall space, so buttons of different sizes in one row share a centre line.
pub fn media_button(ui: &mut Ui, icon: Media, size: f32, slot: f32, primary: bool) -> Response {
    use egui::{Pos2, Shape, pos2};
    let ink = ink(ui);
    let (slot_rect, resp) = ui.allocate_exact_size(vec2(size, slot.max(size)), Sense::click());
    let rect = egui::Rect::from_center_size(slot_rect.center(), vec2(size, size));
    let label = match icon {
        Media::Previous => "previous",
        Media::Play => "play",
        Media::Pause => "pause",
        Media::Next => "next",
    };
    name(ui, &resp, Role::Button, label);
    focus_ring(ui, &resp, rect, size / 2.0);
    let c = rect.center();
    let r = size / 2.0 - 1.0;
    let t = heat(ui, &resp);
    let (bg, fg) = if primary { (warm(ink.accent, pressed(&ink), t), ink.bg) } else { (ink.hover.gamma_multiply(t), ink.text) };
    ui.painter().circle(c, r, bg, Stroke::new(1.0, if primary { bg } else { ink.faint }));
    let s = size * 0.2;
    let tri = |pts: Vec<Pos2>| Shape::convex_polygon(pts, fg, Stroke::NONE);
    let bar = |x: f32, w: f32| egui::Rect::from_min_max(pos2(x, c.y - s), pos2(x + w, c.y + s));
    let p = ui.painter();
    match icon {
        Media::Play => {
            p.add(tri(vec![pos2(c.x - s * 0.7, c.y - s), pos2(c.x + s, c.y), pos2(c.x - s * 0.7, c.y + s)]));
        }
        Media::Pause => {
            p.rect_filled(bar(c.x - s * 0.8, s * 0.55), 1.0, fg);
            p.rect_filled(bar(c.x + s * 0.25, s * 0.55), 1.0, fg);
        }
        Media::Previous => {
            p.rect_filled(bar(c.x - s, s * 0.3), 0.0, fg);
            p.add(tri(vec![pos2(c.x + s * 0.9, c.y - s), pos2(c.x + s * 0.9, c.y + s), pos2(c.x - s * 0.6, c.y)]));
        }
        Media::Next => {
            p.rect_filled(bar(c.x + s * 0.7, s * 0.3), 0.0, fg);
            p.add(tri(vec![pos2(c.x - s * 0.9, c.y - s), pos2(c.x + s * 0.6, c.y), pos2(c.x - s * 0.9, c.y + s)]));
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Width `text` would take in the proportional font at `size`.
/// The width of figures set in the typed face (`data`).
pub fn data_width(ui: &Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.to_string(), data(), Color32::PLACEHOLDER).size().x
}

/// Figures standing alone (durations, years, sizes, formats): typed, so they line up in columns.
pub fn data() -> FontId {
    FontId::monospace(super::layout::font::META)
}

pub fn text_width(ui: &Ui, text: &str, size: f32) -> f32 {
    ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(size), Color32::PLACEHOLDER).size().x
}

/// A label that never takes more than `max_w`, ending in "…" when it has to.
pub fn fitted(ui: &mut Ui, text: egui::RichText, max_w: f32, sense: Sense) -> Response {
    ui.scope(|ui| {
        ui.set_max_width(max_w.max(40.0));
        ui.add(egui::Label::new(text).truncate().sense(sense))
    })
    .inner
}

pub fn hairline_progress(ui: &mut Ui, frac: f32, width: f32) {
    let ink = ink(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(width, S1), Sense::hover());
    let y = rect.center().y;
    ui.painter().hline(rect.x_range(), y, Stroke::new(1.0, ink.faint));
    ui.painter().hline(rect.left()..=rect.left() + width * frac.clamp(0.0, 1.0), y, Stroke::new(1.5, ink.accent));
}

/// A colour to choose: a filled dot, ringed when it's the chosen one.
pub fn swatch(ui: &mut Ui, colour: Color32, chosen: bool, label: &str) -> Response {
    let ink = ink(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, ui.is_enabled(), chosen, label));
    focus_ring(ui, &resp, rect.shrink(1.0), 11.0);
    let c = rect.center();
    ui.painter().circle_filled(c, 8.0, colour);
    if chosen || hot(&resp) {
        ui.painter().circle_stroke(c, 11.0, Stroke::new(1.5, if chosen { ink.text } else { ink.faint }));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A filled button under the pointer: the accent a step towards the ink, so its words stay as
/// readable as before (graphite, already the ink, steps towards grey instead).
fn pressed(ink: &Ink) -> Color32 {
    if ink.accent == ink.text { ink.muted } else { ink.accent.lerp_to_gamma(ink.text, 0.25) }
}

pub fn truncated(ui: &Ui, text: String, font: FontId, color: Color32, max_w: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(40.0));
    ui.painter().layout_job(job)
}

pub trait StrikeIf {
    fn strikethrough_if(self, on: bool) -> Self;
}

impl StrikeIf for RichText {
    fn strikethrough_if(self, on: bool) -> Self {
        if on { self.strikethrough() } else { self }
    }
}

