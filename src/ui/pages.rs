use std::{collections::BTreeSet, time::Instant};

use eframe::egui::{
    Align, Align2, Button, Frame, Grid, Layout, Margin, Rect, RichText, Role, ScrollArea, Sense, Stroke, Ui, WidgetInfo, pos2, vec2,
};
use jiff::{Timestamp, tz::TimeZone};

use super::{
    Acts, App, Overlay, request,
    response::{Panel, time},
    theme::{look, strong, text},
    widgets::{
        Field, Icon, auth, button, button_if, choice, code, cut_text, empty, heading, icon_button, named_field, pairs, primary, quiet,
    },
};
use crate::{
    history::HistoryRow,
    model::{Environment, Environments, FolderSettings, RequestDefinition, Settings, ThemeChoice},
    variables::{GENERATED, is_name},
};

fn page(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical().id_salt(id).auto_shrink(false).show(ui, |ui| {
        Frame::new().inner_margin(Margin { left: 32, right: 32, top: 28, bottom: 60 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 12.0;
            add(ui);
        });
    });
}

pub fn home(ui: &mut Ui, acts: &mut Acts) {
    let rect = ui.available_rect_before_wrap();
    ui.add_space((rect.height() / 2.0 - 130.0).max(20.0));
    Frame::new().inner_margin(Margin::symmetric((rect.width() * 0.08) as i8, 0)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 16.0;
        heading(ui, "Send a request", 42.0);
        ui.scope(|ui| {
            ui.set_max_width(460.0);
            let words = "Start with a URL, or paste a cURL command. Everything you type is saved on this computer as you go.";
            ui.label(RichText::new(words).font(text(16.0)));
        });
        ui.horizontal(|ui| {
            if primary(ui, true, "New request").clicked() {
                acts.run(|app| app.create("", RequestDefinition::default()));
            }
            if button(ui, "Import") {
                acts.run(|app| app.overlay = Some(Overlay::import()));
            }
        });
        ui.label(quiet(ui, "Ctrl+N new request, Ctrl+K go to anything"));
    });
}

#[derive(Default)]
pub struct EnvironmentsDraft {
    variable: String,
    environment: String,
}

/// Adds a text field with a button after it. Returns true on Enter or a click.
fn add_row(ui: &mut Ui, name: &str, hint: &str, action: &str, value: &mut String, valid: bool) -> bool {
    let response = Field { name, hint, width: 180.0, ..Default::default() }.show(ui, value);
    let entered = response.lost_focus() && ui.input(|i| i.key_pressed(eframe::egui::Key::Enter));
    if entered {
        response.request_focus();
    }
    (button_if(ui, valid, action) || entered) && valid
}

/// Shows the table of variables and returns true when a value was edited.
/// Adding or removing an environment changes ids, so those go through `acts` and are saved at once.
pub fn environments(ui: &mut Ui, draft: &mut EnvironmentsDraft, value: &mut Environments, active: &str, acts: &mut Acts) -> bool {
    let mut changed = false;
    page(ui, "environments", |ui| {
        heading(ui, "Variables and environments", 26.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(quiet(ui, "Write"));
            ui.label(code("{{name}}"));
            ui.label(quiet(ui, "anywhere in a request. An environment’s value wins over the shared one. Built in:"));
            for name in GENERATED {
                ui.label(code(format!("{{{{{name}}}}}")));
            }
        });
        let names: BTreeSet<String> = value.shared.keys().chain(value.list.iter().flat_map(|e| e.variables.keys())).cloned().collect();
        ScrollArea::horizontal().id_salt("grid").show(ui, |ui| {
            Grid::new("variables").spacing([10.0, 8.0]).show(ui, |ui| {
                changed |= grid_head(ui, value, active, acts);
                for name in &names {
                    changed |= grid_row(ui, name, value);
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let name = draft.variable.trim().to_owned();
            let valid = is_name(&name) && !names.contains(&name);
            if add_row(ui, "New variable name", "New variable", "Add variable", &mut draft.variable, valid) {
                value.shared.insert(name, String::new());
                draft.variable.clear();
                changed = true;
            }
            ui.add_space(16.0);
            let name = draft.environment.trim().to_owned();
            if add_row(ui, "New environment name", "New environment", "Add environment", &mut draft.environment, !name.is_empty()) {
                draft.environment.clear();
                acts.run(move |app| app.commit_environments(|e| e.list.push(Environment { name, ..Default::default() })));
            }
        });
        if !draft.variable.trim().is_empty() && !is_name(draft.variable.trim()) {
            ui.label(quiet(ui, "Use letters, numbers, dots, dashes and underscores."));
        }
    });
    changed
}

fn grid_head(ui: &mut Ui, value: &mut Environments, active: &str, acts: &mut Acts) -> bool {
    let mut changed = false;
    let head = |ui: &mut Ui, words: &str, width: f32| {
        ui.vertical(|ui| {
            ui.set_min_width(width);
            ui.label(RichText::new(words).font(strong(14.0)));
        });
    };
    head(ui, "Variable", 150.0);
    head(ui, "Shared", 210.0);
    for environment in &mut value.list {
        ui.push_id(&environment.id, |ui| {
            ui.vertical(|ui| {
                ui.set_width(210.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                changed |= Field { name: "Environment name", ..Default::default() }.show(ui, &mut environment.name).changed();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui.radio(active == environment.id, "Active").clicked() {
                        let id = environment.id.clone();
                        acts.run(move |app| app.activate(&id));
                    }
                    let hint = "Ask before sending anything but GET, HEAD and OPTIONS";
                    changed |= ui.checkbox(&mut environment.protected, "Protected").on_hover_text(hint).changed();
                    if icon_button(ui, Icon::Cross, &format!("Remove {}", environment.name), true, true).clicked() {
                        let (id, name) = (environment.id.clone(), environment.name.clone());
                        acts.run(move |app| {
                            app.overlay = Some(Overlay::confirm(
                                &format!("Remove {name}?"),
                                "Its file goes to the Recycle Bin.",
                                "Remove",
                                move |app| {
                                    app.commit_environments(|e| e.list.retain(|e| e.id != id));
                                },
                            ));
                        });
                    }
                });
            });
        });
    }
    ui.end_row();
    changed
}

fn grid_row(ui: &mut Ui, name: &str, value: &mut Environments) -> bool {
    let mut changed = false;
    ui.push_id(("name", name), |ui| ui.label(code(name)));
    let mut shared = value.shared.get(name).cloned().unwrap_or_default();
    let label = format!("{name}, shared");
    let field = Field { name: &label, width: 210.0, mono: true, ..Default::default() };
    if field.show(ui, &mut shared).changed() {
        value.shared.insert(name.into(), shared.clone());
        changed = true;
    }
    for environment in &mut value.list {
        let mut own = environment.variables.get(name).cloned().unwrap_or_default();
        let label = format!("{name}, {}", environment.name);
        let hint = if shared.is_empty() { "Not set" } else { &shared };
        let edited = ui.push_id(&environment.id, |ui| {
            Field { name: &label, hint, width: 210.0, mono: true, ..Default::default() }.show(ui, &mut own).changed()
        });
        if edited.inner {
            if own.is_empty() {
                environment.variables.remove(name);
            } else {
                environment.variables.insert(name.into(), own);
            }
            changed = true;
        }
    }
    if icon_button(ui, Icon::Cross, &format!("Remove {name}"), true, true).clicked() {
        value.shared.remove(name);
        for environment in &mut value.list {
            environment.variables.remove(name);
        }
        changed = true;
    }
    ui.end_row();
    changed
}

pub fn folder(ui: &mut Ui, id: &str, value: &mut FolderSettings) -> bool {
    let mut changed = false;
    page(ui, id, |ui| {
        heading(ui, if id.is_empty() { "Whole collection" } else { crate::store::leaf(id) }, 26.0);
        let place = if id.is_empty() { "" } else { " in this folder" };
        ui.label(quiet(ui, format!("Every request{place} uses these, unless it sets its own.")));
        ui.add_space(8.0);
        heading(ui, "Auth", 18.0);
        changed |= auth(ui, &mut value.auth, id.is_empty());
        ui.add_space(8.0);
        heading(ui, "Headers", 18.0);
        changed |= pairs(ui, "Header", &mut value.headers, None, |_, _| {});
    });
    changed
}

/// The numbers being typed, which may not be valid yet.
pub struct SettingsDraft {
    timeout: String,
    days: String,
}

impl SettingsDraft {
    pub fn new(settings: &Settings) -> Self {
        Self { timeout: settings.timeout_seconds.to_string(), days: settings.history_days.to_string() }
    }
}

pub fn settings(ui: &mut Ui, draft: &mut SettingsDraft, current: &Settings, acts: &mut Acts) {
    let mut next = current.clone();
    page(ui, "settings", |ui| {
        let small = |ui: &mut Ui, words: &str| drop(ui.label(quiet(ui, words).font(text(13.0))));
        heading(ui, "Settings", 26.0);
        heading(ui, "Sending", 18.0);
        if named_field(ui, "Wait for a response, in seconds", &mut draft.timeout).changed()
            && let Some(seconds) = draft.timeout.trim().parse().ok().filter(|s| (0.0..=3600.0).contains(s))
        {
            next.timeout_seconds = seconds;
        }
        small(ui, "Zero waits for ever.");
        ui.checkbox(&mut next.follow_redirects, "Follow redirects");
        ui.label(RichText::new("Proxy").font(strong(14.0)));
        Field { name: "Proxy", hint: "http://proxy.example.com:8080", width: 420.0, ..Default::default() }.show(ui, &mut next.proxy);
        named_field(ui, "Hosts that skip the proxy", &mut next.no_proxy);

        ui.add_space(8.0);
        heading(ui, "Certificates", 18.0);
        ui.label(quiet(ui, "Tern already trusts every certificate that this computer trusts."));
        ui.horizontal(|ui| {
            ui.label("Extra CA certificate:");
            ui.label(if next.ca_file.is_empty() { RichText::new("none") } else { code(&next.ca_file) });
            if button(ui, "Choose…") {
                acts.run(|app| {
                    app.pick_ca();
                });
            }
            if !next.ca_file.is_empty() && button(ui, "Remove") {
                next.ca_file.clear();
            }
        });
        if !next.insecure_hosts.is_empty() {
            ui.label("Certificates are not checked for:");
        }
        next.insecure_hosts.retain(|host| ui.horizontal(|ui| (ui.label(code(host)), !button(ui, "Check again")).1).inner);

        ui.add_space(8.0);
        heading(ui, "App", 18.0);
        ui.label(RichText::new("Theme").font(strong(14.0)));
        let themes = [(ThemeChoice::System, "Same as Windows"), (ThemeChoice::Light, "Light"), (ThemeChoice::Dark, "Dark")]
            .map(|(t, n)| (t, n.to_owned()));
        choice(ui, "Theme", 420.0, &themes, &mut next.theme);
        if named_field(ui, "Keep history, in days", &mut draft.days).changed()
            && let Some(days) = draft.days.trim().parse().ok().filter(|d| (1..=3650).contains(d))
        {
            next.history_days = days;
        }
        small(ui, "Older entries are removed when Tern starts.");
        if !next.recent_workspaces.is_empty() {
            ui.add_space(8.0);
            heading(ui, "Recent workspaces", 18.0);
        }
        let open = next.workspace.clone();
        next.recent_workspaces.retain(|path| {
            let row = ui.horizontal(|ui| (ui.label(code(path)), !button_if(ui, open.as_ref() != Some(path), "Remove from list")).1);
            row.inner
        });
    });
    if next != *current {
        acts.run(move |app| {
            app.change(|s| *s = next);
        });
    }
}

pub struct OpenEntry {
    pub id: i64,
    pub definition: RequestDefinition,
    pub request_id: Option<String>,
    pub panel: Panel,
}

#[derive(Default)]
pub struct HistoryView {
    pub search: String,
    /// None means the list must be read again.
    pub rows: Option<Vec<HistoryRow>>,
    pub entry: Option<OpenEntry>,
}

fn local(at: i64, format: &str) -> String {
    let zoned = Timestamp::from_millisecond(at).unwrap_or_default().to_zoned_datetime(TimeZone::system());
    zoned.strftime(format).to_string()
}

pub fn history(
    ui: &mut Ui,
    view: &mut HistoryView,
    exists: impl Fn(&str) -> bool,
    resending: Option<Instant>,
    settings: &Settings,
    acts: &mut Acts,
) {
    let whole = ui.available_rect_before_wrap();
    let middle = whole.center().x.round();
    let (left, right) = whole.split_left_right_at_x(middle);
    super::pane(ui, "history list", left, |ui| history_list(ui, view, acts));
    ui.painter().vline(middle, whole.y_range(), Stroke::new(1.0, look(ui).line));
    super::pane(ui, "history entry", right, |ui| {
        let Some(entry) = &mut view.entry else {
            return empty(ui, "", "Choose an entry to see what was sent and what came back.");
        };
        Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if primary(ui, resending.is_none(), if resending.is_some() { "Sending…" } else { "Resend" }).clicked() {
                    acts.run(App::resend);
                }
                if let Some(id) = entry.request_id.clone().filter(|id| exists(id))
                    && button(ui, "Go to request")
                {
                    acts.run(move |app| app.go_to(&id));
                }
                if button(ui, "Copy to a new request") {
                    let definition = entry.definition.clone();
                    acts.run(move |app| app.create("", definition));
                }
            });
        });
        ui.push_id(entry.id, |ui| entry.panel.show(ui, settings, App::resend, acts));
    });
}

enum Line<'a> {
    Day(String),
    Entry(&'a HistoryRow),
}

fn history_list(ui: &mut Ui, view: &mut HistoryView, acts: &mut Acts) {
    Frame::new().inner_margin(12).show(ui, |ui| {
        ui.horizontal(|ui| {
            let hint = "Search by URL, status or environment";
            let width = ui.available_width() - 76.0;
            if (Field { name: "Search history", hint, width, ..Default::default() }).show(ui, &mut view.search).changed() {
                acts.run(App::read_history);
            }
            let any = view.rows.as_ref().is_some_and(|rows| !rows.is_empty());
            if button_if(ui, any, "Clear") {
                acts.run(|app| {
                    let text = "This removes every stored request and response. Saved requests are not affected.";
                    app.overlay = Some(Overlay::confirm("Clear all history?", text, "Clear history", App::clear_history));
                });
            }
        });
    });
    let rows = view.rows.as_deref().unwrap_or_default();
    if rows.is_empty() {
        let words = if view.search.is_empty() { "Requests you send are listed here." } else { "Nothing matches." };
        return empty(ui, "", words);
    }
    let mut lines = vec![];
    let mut last = String::new();
    for row in rows {
        let day = local(row.at, "%A, %-d %B");
        if day != last {
            lines.push(Line::Day(day.clone()));
            last = day;
        }
        lines.push(Line::Entry(row));
    }
    let shown = view.entry.as_ref().map(|e| e.id);
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical().auto_shrink(false).show_rows(ui, 38.0, lines.len(), |ui, range| {
        for line in &lines[range] {
            match line {
                Line::Day(day) => {
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 38.0), Layout::left_to_right(Align::Max), |ui| {
                        ui.set_min_height(38.0);
                        ui.add_space(12.0);
                        ui.label(quiet(ui, day).font(strong(13.0)));
                    });
                }
                Line::Entry(row) => history_row(ui, row, shown == Some(row.id), acts),
            }
        }
    });
}

fn history_row(ui: &mut Ui, row: &HistoryRow, selected: bool, acts: &mut Acts) {
    let look = look(ui);
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 38.0));
    let response = ui.interact(rect, ui.scope_id().with(("entry", row.id)), Sense::click());
    let status = row.status.map_or("No reply".to_owned(), |s| s.to_string());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, format!("{} {} {status}", row.method, row.url)));
    if selected || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 0.0, if selected { look.wing } else { look.hover });
    }
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 0.0, Stroke::new(2.0, look.bill), eframe::egui::StrokeKind::Inside);
    }
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, look.line));
    let cell = |left: f32, right: f32| Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom()));
    let (l, r) = (rect.left() + 12.0, rect.right() - 12.0);
    let environment = if row.environment.is_empty() || rect.width() < 460.0 { 0.0 } else { 80.0 };
    cut_text(ui, cell(l, l + 42.0), &local(row.at, "%H:%M"), text(14.0), look.quiet, Align2::LEFT_CENTER);
    request::method_label(ui, cell(l + 50.0, l + 112.0), &row.method);
    let time_at = r - environment - 58.0;
    cut_text(ui, cell(l + 116.0, time_at - 72.0), &row.url, text(14.0), look.ink, Align2::LEFT_CENTER);
    let color = if row.status.is_none_or(|s| s >= 400) { look.bill } else { look.ink };
    cut_text(ui, cell(time_at - 66.0, time_at - 6.0), &status, strong(14.0), color, Align2::LEFT_CENTER);
    let took = row.ms.map(|ms| time(ms as f64)).unwrap_or_default();
    cut_text(ui, cell(time_at, r - environment - 4.0), &took, text(14.0), look.quiet, Align2::LEFT_CENTER);
    cut_text(ui, cell(r - environment, r), &row.environment, text(14.0), look.quiet, Align2::LEFT_CENTER);
    if response.clicked() {
        let id = row.id;
        acts.run(move |app| app.open_entry(id));
    }
}

pub fn header_button(ui: &mut Ui, words: &str, hint: &str, selected: bool) -> bool {
    let fill = if selected { super::theme::CAP_HOVER } else { eframe::egui::Color32::TRANSPARENT };
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.weak_bg_fill = fill;
        ui.add(Button::new(RichText::new(words).color(eframe::egui::Color32::WHITE))).on_hover_text(hint).clicked()
    })
    .inner
}
