use eframe::egui::{Align, Align2, Event, Key, Label, Layout, Margin, Modifiers, Rect, RichText, ScrollArea, Ui, vec2};

use super::{
    Acts, code,
    theme::{look, mono, strong},
    widgets::{self, Field, auth, button, button_if, choice, code as code_text, pairs, primary, quiet, strip, tabs},
};
use crate::{
    address::to_http_url,
    curl, json,
    model::{Auth, Body, Environments, METHODS, Pair, RequestDefinition},
    query,
    variables::resolve,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Params,
    Headers,
    Auth,
    Body,
}

/// The request that is open for editing.
pub struct RequestView {
    pub id: String,
    pub definition: RequestDefinition,
    /// The text of the file when it was last read or written.
    pub version: String,
    pub tab: Tab,
}

impl RequestView {
    pub fn new(id: &str, definition: RequestDefinition, version: String) -> Self {
        let tab = if definition.body == Body::None { Tab::Params } else { Tab::Body };
        Self { id: id.into(), definition, version, tab }
    }
}

const BODY_NAMES: [&str; 6] = ["None", "JSON", "Text", "Form", "Multipart form", "File"];

fn body_kind(body: &Body) -> usize {
    match body {
        Body::None => 0,
        Body::Json { .. } => 1,
        Body::Text { .. } => 2,
        Body::Form { .. } => 3,
        Body::Multipart { .. } => 4,
        Body::File { .. } => 5,
    }
}

/// Changes the kind of body and keeps whatever the new kind can still hold.
fn switch_body(body: Body, kind: usize) -> Body {
    let (text, mut fields) = match body {
        Body::Json { text } | Body::Text { text } => (text, vec![]),
        Body::Form { fields } | Body::Multipart { fields } => (String::new(), fields),
        Body::None | Body::File { .. } => (String::new(), vec![]),
    };
    match kind {
        0 => Body::None,
        1 => Body::Json { text },
        2 => Body::Text { text },
        3 => {
            fields.retain(|f| !f.file);
            Body::Form { fields }
        }
        4 => Body::Multipart { fields },
        _ => Body::File { path: String::new() },
    }
}

fn preview(ui: &mut Ui, url: &str, environments: &Environments, active: &str, acts: &mut Acts) {
    let look = look(ui);
    let margin = Margin::symmetric(16, 1);
    let mut missing = vec![];
    let filled = resolve(url, &environments.merged(active), &mut missing);
    let row = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::left_to_right(Align::Center), add);
    };
    if url.trim().is_empty() {
        strip(ui, look.wing, margin, |ui| row(ui, &mut |ui| drop(ui.label(quiet(ui, "Type a URL, or paste a cURL command.")))));
    } else if !missing.is_empty() {
        let verb = if missing.len() == 1 { "has" } else { "have" };
        let place = environments.find(active).map(|e| format!(" in {}", e.name)).unwrap_or_default();
        let words = format!("{} {verb} no value{place}.", missing.join(", "));
        strip(ui, look.blush, margin, |ui| {
            row(ui, &mut |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().interact_size.y = 26.0;
                    ui.spacing_mut().button_padding.y = 2.0;
                    if button(ui, "Set variables") {
                        acts.run(super::App::show_environments);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(Label::new(&words).truncate()));
                });
            });
        });
    } else {
        match to_http_url(&filled) {
            Ok(url) => strip(ui, look.wing, margin, |ui| {
                row(ui, &mut |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.label("Sends to");
                    ui.add(Label::new(code_text(url.as_str())).truncate());
                });
            }),
            Err(message) => strip(ui, look.blush, margin, |ui| row(ui, &mut |ui| drop(ui.add(Label::new(&message).truncate())))),
        }
    }
}

pub struct Editor<'a> {
    pub view: &'a mut RequestView,
    pub environments: &'a Environments,
    pub active: &'a str,
    pub sending: bool,
    pub focus_url: &'a mut bool,
}

impl Editor<'_> {
    /// Shows the editor and returns true when the request was changed.
    pub fn show(self, ui: &mut Ui, acts: &mut Acts) -> bool {
        let RequestView { id, definition, tab, .. } = self.view;
        let mut changed = false;
        ui.push_id(("request", &*id), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            strip(ui, look(ui).bg, Margin { left: 16, right: 16, top: 8, bottom: 10 }, |ui| {
                changed |= line(ui, definition, self.sending, self.focus_url, acts);
            });
            preview(ui, &definition.url, self.environments, self.active, acts);
            let count = |n: usize| if n == 0 { String::new() } else { n.to_string() };
            let dot = |on: bool| if on { "•".to_owned() } else { String::new() };
            let options = [
                (Tab::Params, "Params", count(query::read(&definition.url).len())),
                (Tab::Headers, "Headers", count(definition.headers.iter().filter(|h| h.is_on()).count())),
                (Tab::Auth, "Auth", dot(!matches!(definition.auth, Auth::Inherit | Auth::None))),
                (Tab::Body, "Body", dot(definition.body != Body::None)),
            ];
            tabs(ui, &options, tab);
            let fills = *tab == Tab::Body && matches!(definition.body, Body::Json { .. } | Body::Text { .. });
            let frame = eframe::egui::Frame::new().inner_margin(Margin::symmetric(16, 12));
            if fills {
                frame.show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    changed |= body(ui, &mut definition.body, acts);
                });
            } else {
                ScrollArea::vertical().id_salt(*tab as u8).auto_shrink(false).show(ui, |ui| {
                    frame.show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 10.0;
                        ui.set_width(ui.available_width());
                        changed |= match tab {
                            Tab::Params => params(ui, definition),
                            Tab::Headers => pairs(ui, "Header", &mut definition.headers, None, |_, _| {}),
                            Tab::Auth => auth(ui, &mut definition.auth, false),
                            Tab::Body => body(ui, &mut definition.body, acts),
                        };
                    });
                });
            }
        });
        changed
    }
}

fn line(ui: &mut Ui, definition: &mut RequestDefinition, sending: bool, focus_url: &mut bool, acts: &mut Acts) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let mut methods: Vec<(String, String)> = METHODS.iter().map(|m| (m.to_string(), m.to_string())).collect();
        if !METHODS.contains(&definition.method.as_str()) {
            methods.push((definition.method.clone(), definition.method.clone()));
        }
        changed |= method(ui, &methods, &mut definition.method);

        let field =
            Field { name: "URL", hint: "https://api.example.com", width: ui.available_width() - 92.0, mono: true, ..Default::default() };
        let id = field.id(ui);
        let mut enter = false;
        if ui.memory(|m| m.has_focus(id)) {
            enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
            // A pasted cURL command becomes the whole request, so it must not reach the field.
            ui.input_mut(|i| {
                i.events.retain(|event| match event {
                    Event::Paste(text) if curl::looks_like(text) => {
                        let text = text.clone();
                        acts.run(move |app| app.paste_curl(&text));
                        false
                    }
                    _ => true,
                });
            });
        }
        let response = field.show(ui, &mut definition.url);
        changed |= response.changed();
        if std::mem::take(focus_url) {
            response.request_focus();
            super::select_all(ui.ctx(), id, &definition.url);
        }
        if enter {
            acts.run(|app| app.send(false));
        }
        if sending {
            if ui.add_sized([84.0, 32.0], eframe::egui::Button::new("Cancel")).on_hover_text("Esc").clicked() {
                acts.run(super::App::cancel);
            }
        } else if primary(ui, !definition.url.trim().is_empty(), "Send").on_hover_text("Ctrl+Enter").clicked() {
            acts.run(|app| app.send(false));
        }
    });
    changed
}

fn method(ui: &mut Ui, options: &[(String, String)], value: &mut String) -> bool {
    let color = look(ui).method(value);
    let mut changed = false;
    let selected = RichText::new(value.as_str()).font(strong(13.5)).color(color);
    let shown = eframe::egui::ComboBox::from_id_salt("method").width(104.0).selected_text(selected).show_ui(ui, |ui| {
        for (option, _) in options {
            if widgets::menu_item(ui, option, option == value, false) && option != value {
                value.clone_from(option);
                changed = true;
            }
        }
    });
    shown.response.accessible_name("Method");
    changed
}

fn params(ui: &mut Ui, definition: &mut RequestDefinition) -> bool {
    let mut rows: Vec<Pair> = query::read(&definition.url).into_iter().map(|row| Pair::new(row.name, row.value)).collect();
    rows.extend(definition.disabled_params.iter().map(|p| Pair { enabled: false, ..p.clone() }));
    let changed = pairs(ui, "Parameter", &mut rows, None, |_, _| {});
    if changed {
        (definition.url, definition.disabled_params) = query::apply(&definition.url, &rows);
    }
    changed
}

fn body(ui: &mut Ui, body: &mut Body, acts: &mut Acts) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let options: Vec<_> = BODY_NAMES.iter().map(|n| n.to_string()).enumerate().collect();
        let mut kind = body_kind(body);
        if choice(ui, "Body type", 150.0, &options, &mut kind) {
            *body = switch_body(std::mem::take(body), kind);
            changed = true;
        }
        if let Body::Json { text } = body {
            let valid = code::is_json(ui, text);
            if button_if(ui, valid, "Format")
                && let Some(formatted) = json::format(text)
            {
                *text = formatted;
                changed = true;
            }
            if !valid && !text.trim().is_empty() {
                ui.label(quiet(ui, "Not valid JSON yet"));
            }
        }
    });
    match body {
        Body::None => {}
        Body::Json { text } => changed |= code::editor(ui, text, true),
        Body::Text { text } => changed |= code::editor(ui, text, false),
        Body::Form { fields } => changed |= pairs(ui, "Field", fields, None, |_, _| {}),
        Body::Multipart { fields } => changed |= pairs(ui, "Field", fields, Some(acts), super::App::pick_field_file),
        Body::File { path } => {
            ui.horizontal(|ui| {
                let width = ui.available_width() - 100.0;
                changed |= Field { name: "File path", hint: "File path", width, mono: true, ..Default::default() }.show(ui, path).changed();
                if button(ui, "Choose…") {
                    acts.run(super::App::pick_body_file);
                }
            });
        }
    }
    changed
}

/// Shows the folder and the name of the open request above its panes.
pub fn title(ui: &mut Ui, view: &mut RequestView) -> bool {
    let look = look(ui);
    let mut changed = false;
    ui.push_id(("title", &view.id), |ui| {
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            let folder = crate::store::parent(&view.id);
            if !folder.is_empty() {
                ui.label(quiet(ui, format!("{} /", folder.replace('/', " / "))));
            }
            let hint = crate::model::label("", &view.definition.url);
            let edit = eframe::egui::TextEdit::singleline(&mut view.definition.name)
                .font(strong(17.0))
                .hint_text(RichText::new(hint).font(strong(17.0)).color(look.quiet))
                .frame(eframe::egui::Frame::new().inner_margin(Margin::symmetric(0, 4)))
                .desired_width(ui.available_width() - 16.0);
            let response = ui.add(edit).accessible_name("Request name");
            changed = response.changed();
            if response.hovered() || response.has_focus() {
                let line = Rect::from_min_max(response.rect.left_bottom() - vec2(0.0, 1.0), response.rect.right_bottom());
                ui.painter().rect_filled(line, 0.0, if response.has_focus() { look.bill } else { look.line });
            }
        });
    });
    changed
}

/// Shows a method in its colour, as used in lists.
pub fn method_label(ui: &Ui, rect: Rect, method: &str) {
    widgets::cut_text(ui, rect, method, strong(13.0), look(ui).method(method), Align2::LEFT_CENTER);
}

pub fn method_text(ui: &Ui, method: &str) -> RichText {
    RichText::new(method).font(mono(13.5)).color(look(ui).method(method))
}
