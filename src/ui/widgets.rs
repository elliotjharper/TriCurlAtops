use eframe::egui::{
    Align, Align2, Button, Checkbox, ComboBox, CornerRadius, Event, EventFilter, Frame, Id, Key, Layout, Margin, Modifiers, Rect, Response,
    RichText, Role, Sense, Stroke, TextEdit, Ui, ViewportCommand, WidgetInfo, WidgetText, pos2,
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
    vec2,
};

use super::{
    Acts,
    theme::{look, mono, strong, text},
};
use crate::model::{Auth, KeyPlace, Pair};

pub fn quiet(ui: &Ui, words: impl Into<String>) -> RichText {
    RichText::new(words).color(look(ui).quiet)
}
pub fn heading(ui: &mut Ui, words: impl Into<String>, size: f32) -> Response {
    ui.label(RichText::new(words).font(strong(size)))
}
pub fn code(words: impl Into<String>) -> RichText {
    RichText::new(words).font(mono(13.5))
}

pub fn button(ui: &mut Ui, words: &str) -> bool {
    ui.button(words).clicked()
}
pub fn button_if(ui: &mut Ui, enabled: bool, words: &str) -> bool {
    ui.add_enabled(enabled, Button::new(words)).clicked()
}
pub fn primary(ui: &mut Ui, enabled: bool, words: &str) -> Response {
    let look = look(ui);
    let button = Button::new(RichText::new(words).color(look.on_accent)).fill(look.accent).stroke(Stroke::new(1.0, look.accent));
    ui.add_enabled(enabled, button.min_size(vec2(84.0, 32.0)))
}

#[derive(Clone, Copy)]
pub enum Icon {
    Dots,
    Cross,
}

/// A button without a border. Its icon is drawn, so no font needs to have it.
pub fn icon_button(ui: &mut Ui, icon: Icon, name: &str, enabled: bool, visible: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    if visible || response.hovered() || response.has_focus() {
        let look = look(ui);
        let color = if !enabled {
            look.line
        } else if response.hovered() {
            look.ink
        } else {
            look.quiet
        };
        if response.has_focus() {
            ui.painter().rect_stroke(rect, 5.0, Stroke::new(2.0, look.accent), eframe::egui::StrokeKind::Inside);
        }
        let center = rect.center();
        match icon {
            Icon::Dots => {
                for x in [-5.0, 0.0, 5.0] {
                    ui.painter().circle_filled(center + vec2(x, 0.0), 1.5, color);
                }
            }
            Icon::Cross => {
                for y in [-4.0, 4.0] {
                    ui.painter().line_segment([center + vec2(-4.0, y), center + vec2(4.0, -y)], Stroke::new(1.5, color));
                }
            }
        }
    }
    response
}

/// Draws a small triangle that points down when open and right when closed.
pub fn arrow(ui: &Ui, center: eframe::egui::Pos2, open: bool, color: eframe::egui::Color32) {
    let points = if open { [(-4.0, -2.0), (4.0, -2.0), (0.0, 3.0)] } else { [(-2.0, -4.0), (3.0, 0.0), (-2.0, 4.0)] };
    let points = points.map(|(x, y)| center + vec2(x, y)).to_vec();
    ui.painter().add(eframe::egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

pub struct Field<'a> {
    pub name: &'a str,
    pub hint: &'a str,
    pub width: f32,
    pub mono: bool,
    /// The number of lines. One gives a single-line field.
    pub rows: usize,
}

impl Default for Field<'_> {
    fn default() -> Self {
        Self { name: "", hint: "", width: f32::INFINITY, mono: false, rows: 1 }
    }
}

impl Field<'_> {
    pub fn id(&self, ui: &Ui) -> Id {
        ui.scope_id().with(("field", self.name))
    }

    pub fn show(self, ui: &mut Ui, value: &mut String) -> Response {
        let look = look(ui);
        let id = self.id(ui);
        let edge = if ui.memory(|m| m.has_focus(id)) { Stroke::new(2.0, look.accent) } else { Stroke::new(1.0, look.edge) };
        let font = if self.mono { mono(13.5) } else { text(14.0) };
        let edit = if self.rows == 1 { TextEdit::singleline(value) } else { TextEdit::multiline(value).desired_rows(self.rows) };
        let hint = RichText::new(self.hint).font(font.clone()).color(look.quiet);
        let edit = edit
            .id(id)
            .font(font)
            .hint_text(hint)
            .desired_width(self.width.min(ui.available_width()))
            .align(if self.rows == 1 { Align2::LEFT_CENTER } else { Align2::LEFT_TOP })
            .min_size(vec2(0.0, 32.0))
            .frame(Frame::new().fill(look.bg).stroke(edge).corner_radius(6).inner_margin(Margin::symmetric(9, 5)));
        ui.add(edit).accessible_name(self.name)
    }
}

/// A field with its name written above it.
pub fn named_field(ui: &mut Ui, name: &str, value: &mut String) -> Response {
    ui.label(RichText::new(name).font(strong(14.0)));
    Field { name, width: 420.0, ..Default::default() }.show(ui, value)
}

/// A drop-down list. Returns true when the choice changed.
pub fn choice<T: PartialEq + Clone>(ui: &mut Ui, name: &str, width: f32, options: &[(T, String)], value: &mut T) -> bool {
    let current = options.iter().find(|(option, _)| option == value).map_or("", |(_, words)| words);
    let mut changed = false;
    let shown =
        ComboBox::from_id_salt(name).width(width).truncate().selected_text(RichText::new(current).font(text(14.0))).show_ui(ui, |ui| {
            for (option, words) in options {
                if menu_item(ui, words, option == value, false) && option != value {
                    *value = option.clone();
                    changed = true;
                }
            }
        });
    shown.response.accessible_name(name);
    changed
}

/// A list whose choice also moves with the up and down arrows, whether the list is open or closed.
/// Each step is a real choice, so use it only where passing over an option loses nothing.
pub fn stepped_choice<T: PartialEq + Clone>(ui: &mut Ui, name: &str, width: f32, options: &[(T, String)], value: &mut T) {
    let before = value.clone();
    let seen_id = ui.scope_id().with((name, "row in sight"));
    let seen = ui.data(|d| d.get_temp::<Option<usize>>(seen_id)).flatten();
    let current = options.iter().position(|(option, _)| option == value);
    let words = current.map_or("", |at| &options[at].1);
    let list = ComboBox::from_id_salt(name).width(width).truncate().selected_text(RichText::new(words).font(text(14.0)));
    let shown = list.show_ui(ui, |ui| {
        for (at, (option, words)) in options.iter().enumerate() {
            let row = ui.scope(|ui| menu_item(ui, words, Some(at) == current, false));
            if row.inner {
                *value = option.clone();
            }
            if Some(at) == current && seen != current {
                row.response.scroll_to_me(None);
            }
        }
    });
    let open = shown.inner.is_some();
    ui.data_mut(|d| _ = d.insert_temp(seen_id, current.filter(|_| open)));
    let button = shown.response;
    if open || *value != before {
        button.request_focus();
    }
    if button.has_focus() {
        // Without this, the arrows would move to another control.
        let arrows = EventFilter { vertical_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(button.id, arrows));
        let steps = ui.input_mut(|i| {
            let mut count = |key| i.count_and_consume_key(Modifiers::NONE, key) as isize;
            count(Key::ArrowDown) - count(Key::ArrowUp)
        });
        if let Some(at) = current.filter(|_| steps != 0) {
            *value = options[at.saturating_add_signed(steps).min(options.len() - 1)].0.clone();
        }
    }
    button.accessible_name(name);
}

pub fn menu_item(ui: &mut Ui, words: &str, selected: bool, danger: bool) -> bool {
    let look = look(ui);
    let color = if danger { look.bad } else { look.ink };
    let label = RichText::new(words).font(text(14.0)).color(color);
    ui.set_min_width(170.0);
    let fill = if selected { look.select } else { eframe::egui::Color32::TRANSPARENT };
    let mut clicked = false;
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for state in [&mut widgets.inactive, &mut widgets.hovered] {
            state.bg_stroke = Stroke::NONE;
        }
        widgets.inactive.weak_bg_fill = fill;
        widgets.hovered.weak_bg_fill = look.panel;
        ui.with_layout(Layout::top_down_justified(Align::Min), |ui| clicked = ui.add(Button::new(label)).clicked());
    });
    if clicked {
        ui.close();
    }
    clicked
}

/// The height of a row of tabs and of a title bar, so that the lines under them meet.
const BAR: f32 = 38.0;

/// A title with the same line under it as a row of tabs.
pub fn title_bar(ui: &mut Ui, words: &str) {
    let look = look(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), BAR), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Heading, true, words));
    cut_text(ui, rect.shrink2(vec2(16.0, 0.0)), words, strong(14.0), look.ink, Align2::LEFT_CENTER);
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, look.line));
    // A coloured strip that follows would cover the line.
    ui.add_space(1.0);
}

pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, options: &[(T, &str, String)], active: &mut T) {
    let look = look(ui);
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(10.0);
        for (tab, name, extra) in options {
            let title = WidgetText::from(RichText::new(*name).font(strong(14.0)).color(look.ink));
            let title = title.into_galley(ui, None, f32::INFINITY, text(14.0));
            let count = ui.painter().layout_no_wrap(extra.clone(), text(13.0), look.quiet);
            let gap = if extra.is_empty() { 0.0 } else { 5.0 };
            let size = vec2(title.size().x + gap + count.size().x + 22.0, BAR);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            response.widget_info(|| WidgetInfo::selected(Role::Tab, true, tab == active, name));
            if response.hovered() || response.has_focus() {
                ui.painter().rect_filled(rect, CornerRadius::same(4), look.hover);
            }
            let at = rect.min + vec2(11.0, (BAR - title.size().y) / 2.0);
            let count_at = pos2(at.x + title.size().x + gap, at.y + 1.0);
            ui.painter().galley(at, title, look.ink);
            ui.painter().galley(count_at, count, look.quiet);
            if tab == active || response.has_focus() {
                let line = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 3.0), rect.max);
                ui.painter().rect_filled(line, 0.0, if tab == active { look.accent } else { look.edge });
            }
            if response.clicked() {
                *active = *tab;
            }
        }
    });
    let y = row.response.rect.bottom();
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, look.line));
}

/// Shows a strip of colour across the whole width.
pub fn strip<R>(ui: &mut Ui, fill: eframe::egui::Color32, margin: Margin, add: impl FnOnce(&mut Ui) -> R) -> R {
    let frame = Frame::new().fill(fill).inner_margin(margin);
    frame.show(ui, |ui| (ui.set_width(ui.available_width()), add(ui)).1).inner
}

pub fn empty(ui: &mut Ui, title: &str, words: &str) {
    let rect = ui.available_rect_before_wrap();
    let look = look(ui);
    let y = rect.center().y;
    if !title.is_empty() {
        let label = RichText::new(title).font(strong(18.0));
        ui.put(Rect::from_center_size(pos2(rect.center().x, y - 14.0), vec2(rect.width(), 28.0)), eframe::egui::Label::new(label));
    }
    let label = RichText::new(words).color(look.quiet);
    ui.put(Rect::from_center_size(pos2(rect.center().x, y + 14.0), vec2(rect.width() - 24.0, 28.0)), eframe::egui::Label::new(label));
}

/// Draws text on one line and cuts it off with an ellipsis where it would leave the box.
pub fn cut_text(ui: &Ui, rect: Rect, words: &str, font: eframe::egui::FontId, color: eframe::egui::Color32, align: Align2) {
    let mut job = eframe::egui::text::LayoutJob::simple_singleline(words.into(), font, color);
    job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(rect.width());
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let at = align.align_size_within_rect(galley.size(), rect).min;
    ui.painter().galley(at, galley, color);
}

/// An editable list of names and values. The empty last row becomes a real row when typed in.
/// Returns true when anything changed. `pick` asks for a file and is given only where files can be sent.
pub fn pairs(ui: &mut Ui, kind: &str, rows: &mut Vec<Pair>, files: Option<&mut Acts>, pick: fn(&mut super::App, usize)) -> bool {
    let mut changed = false;
    let mut remove = None;
    let mut wants_file = None;
    let with_files = files.is_some();
    ui.push_id(("pairs", kind), |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for index in 0..=rows.len() {
            let real = index < rows.len();
            let mut fresh = Pair::default();
            let row = rows.get_mut(index).unwrap_or(&mut fresh);
            let label = format!("{kind} {}", index + 1);
            let mut edited = false;
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    let mut on = real && row.enabled;
                    let check = ui.add_enabled(real, Checkbox::without_text(&mut on)).accessible_name(format!("Use {label}"));
                    if check.changed() {
                        row.enabled = on;
                        edited = true;
                    }
                    let used = if with_files { 28.0 + 86.0 + 18.0 } else { 28.0 + 12.0 };
                    let space = ui.available_width() - used;
                    if real && !row.enabled {
                        ui.visuals_mut().override_text_color = Some(look(ui).quiet);
                    }
                    let name = format!("{label} name");
                    let hint = if real { "" } else { "Name" };
                    edited |=
                        Field { name: &name, hint, width: space * 0.4, mono: true, ..Default::default() }.show(ui, &mut row.name).changed();
                    let name = format!("{label} value");
                    let hint = if row.file {
                        "File path"
                    } else if real {
                        ""
                    } else {
                        "Value"
                    };
                    edited |= Field { name: &name, hint, width: space * 0.6, mono: true, ..Default::default() }
                        .show(ui, &mut row.value)
                        .changed();
                    if with_files && ui.add_sized([86.0, 32.0], Button::new(if row.file { "Use text" } else { "File…" })).clicked() {
                        if row.file {
                            *row = Pair { file: false, value: String::new(), ..row.clone() };
                            edited = true;
                        } else {
                            wants_file = Some(index);
                        }
                    }
                    if icon_button(ui, Icon::Cross, &format!("Remove {label}"), real, true).clicked() {
                        remove = Some(index);
                    }
                });
            });
            if edited {
                changed = true;
                if !real {
                    rows.push(fresh);
                }
            }
        }
    });
    if let Some(index) = remove {
        rows.remove(index);
        changed = true;
    }
    if let (Some(index), Some(acts)) = (wants_file, files) {
        acts.run(move |app| pick(app, index));
    }
    changed
}

/// Takes the word "Bearer" off the front of a copied token, in any mix of capitals.
fn without_bearer(pasted: &str) -> &str {
    let pasted = pasted.trim();
    match pasted.split_once(char::is_whitespace) {
        Some((first, token)) if first.eq_ignore_ascii_case("bearer") => token.trim_start(),
        _ => pasted,
    }
}

fn token_field(ui: &mut Ui, token: &mut String) -> bool {
    const PASTE_WIDTH: f32 = 72.0;
    ui.label(RichText::new("Token").font(strong(14.0)));
    let changed = ui.horizontal(|ui| {
        let width = 420.0_f32.min(ui.available_width()) - PASTE_WIDTH - ui.spacing().item_spacing.x;
        let field = Field { name: "Token", width, ..Default::default() };
        let id = field.id(ui);
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                for event in &mut i.events {
                    if let Event::Paste(text) = event {
                        *text = without_bearer(text).to_owned();
                    }
                }
            });
        }
        let changed = field.show(ui, token).changed();
        if ui.add_sized([PASTE_WIDTH, 32.0], Button::new("Paste")).clicked() {
            // The clipboard text arrives in a later frame as a normal paste, which replaces what is selected here.
            let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
            let all = CCursorRange::two(CCursor::new(0), CCursor::new(token.chars().count()));
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
            ui.memory_mut(|m| m.request_focus(id));
            ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
            ui.ctx().request_repaint();
        }
        changed
    });
    ui.label(quiet(ui, "If you paste a token that starts with “Bearer”, that word is removed."));
    changed.inner
}

fn auth_kind(auth: &Auth) -> usize {
    match auth {
        Auth::Inherit => 0,
        Auth::None => 1,
        Auth::Basic { .. } => 2,
        Auth::Bearer { .. } => 3,
        Auth::ApiKey { .. } => 4,
    }
}

pub fn auth(ui: &mut Ui, auth: &mut Auth, is_root: bool) -> bool {
    let names = ["From the folder", "None", "Username and password", "Bearer token", "API key"];
    let mut options: Vec<_> = names.iter().map(|n| n.to_string()).enumerate().collect();
    if is_root {
        options.remove(0);
    }
    let mut kind = auth_kind(auth).max(usize::from(is_root));
    ui.label(RichText::new("Type").font(strong(14.0)));
    let mut changed = choice(ui, "Auth type", 420.0_f32.min(ui.available_width()), &options, &mut kind);
    if changed {
        let empty = String::new;
        *auth = match kind {
            0 => Auth::Inherit,
            1 => Auth::None,
            2 => Auth::Basic { username: empty(), password: empty() },
            3 => Auth::Bearer { token: empty() },
            _ => Auth::ApiKey { name: empty(), value: empty(), place: KeyPlace::Header },
        };
    }
    match auth {
        Auth::Inherit if !is_root => {
            ui.label(quiet(ui, "Uses the auth set on the nearest folder that has one."));
        }
        Auth::Inherit | Auth::None => {}
        Auth::Basic { username, password } => {
            changed |= named_field(ui, "Username", username).changed();
            changed |= named_field(ui, "Password", password).changed();
        }
        Auth::Bearer { token } => changed |= token_field(ui, token),
        Auth::ApiKey { name, value, place } => {
            changed |= named_field(ui, "Name", name).changed();
            changed |= named_field(ui, "Value", value).changed();
            ui.label(RichText::new("Send in").font(strong(14.0)));
            let places = [(KeyPlace::Header, "Header".into()), (KeyPlace::Query, "Query string".into())];
            changed |= choice(ui, "Send in", 420.0_f32.min(ui.available_width()), &places, place);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::without_bearer;

    #[test]
    fn removes_only_a_whole_bearer_word() {
        for pasted in ["abc.def", "Bearer abc.def", "bearer abc.def", " BEARER \t abc.def\r\n"] {
            assert_eq!(without_bearer(pasted), "abc.def", "{pasted:?}");
        }
        for kept in ["bearerabc", "{{token}}", "abc bearer", "é bearer", ""] {
            assert_eq!(without_bearer(kept), kept);
        }
        assert_eq!(without_bearer("Bearer {{token}}"), "{{token}}");
    }
}
