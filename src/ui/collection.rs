use std::collections::HashMap;

use eframe::egui::{
    Align, Align2, Area, DragAndDrop, Frame, Id, Layout, Order, Popup, Rect, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    WidgetInfo, pos2, vec2,
};

use super::{
    Acts, App, Overlay,
    theme::{look, strong, text},
    widgets::{Field, Icon, arrow, button, cut_text, empty, heading, icon_button, menu_item, primary},
};
use crate::{
    model::{RequestDefinition, RequestRow, Settings, Tree},
    store::{leaf, parent},
};

const ROW: f32 = 32.0;

/// A request that is being dragged to a folder.
struct Dragged(RequestRow);

enum Item<'a> {
    Folder(&'a str, usize, bool),
    Request(&'a RequestRow, usize),
    Problem(&'a str, &'a str),
}

type Children<'a> = HashMap<&'a str, (Vec<&'a str>, Vec<&'a RequestRow>)>;

fn flatten<'a>(children: &Children<'a>, folder: &str, depth: usize, closed: &[String], out: &mut Vec<Item<'a>>) {
    let Some((folders, requests)) = children.get(folder) else { return };
    for id in folders {
        let is_closed = closed.iter().any(|c| c == id);
        out.push(Item::Folder(id, depth, !is_closed));
        if !is_closed {
            flatten(children, id, depth + 1, closed, out);
        }
    }
    out.extend(requests.iter().map(|r| Item::Request(r, depth)));
}

fn request_menu(ui: &mut Ui, row: &RequestRow, acts: &mut Acts) {
    let row = row.clone();
    if menu_item(ui, "Rename or move", false, false) {
        acts.run(move |app| {
            let RequestRow { id, folder, name, .. } = row;
            app.overlay = Some(Overlay::place("Rename or move", "Save", name, Some(folder), move |app, name, folder| {
                app.relocate(&id, &folder, &name);
            }));
        });
    } else if menu_item(ui, "Duplicate", false, false) {
        acts.run(move |app| app.duplicate(&row));
    } else if menu_item(ui, "Copy as cURL", false, false) {
        acts.run(move |app| app.copy_curl(&row.id));
    } else if menu_item(ui, "Delete", false, true) {
        acts.run(move |app| app.remove(&row.id));
    }
}

fn folder_menu(ui: &mut Ui, id: &str, acts: &mut Acts) {
    let folder = id.to_owned();
    if !id.is_empty() && menu_item(ui, "New request here", false, false) {
        let folder = folder.clone();
        acts.run(move |app| app.create(&folder, RequestDefinition::default()));
    }
    if menu_item(ui, "New folder", false, false) {
        let folder = folder.clone();
        acts.run(move |app| app.ask_new_folder(folder));
    }
    if menu_item(ui, "Shared auth and headers", false, false) {
        let folder = folder.clone();
        acts.run(move |app| app.open_folder(&folder));
    }
    if id.is_empty() {
        return;
    }
    if menu_item(ui, "Rename", false, false) {
        let folder = folder.clone();
        acts.run(move |app| {
            let name = leaf(&folder).to_owned();
            app.overlay =
                Some(Overlay::place("Rename folder", "Rename", name, None, move |app, name, _| app.rename_folder(&folder, &name)));
        });
    }
    if menu_item(ui, "Delete", false, true) {
        acts.run(move |app| app.ask_delete_folder(folder));
    }
}

/// The width of the buttons beside the workspace.
const BUTTONS: f32 = 216.0;

/// The words before an input. Every one has the same width, so the inputs line up.
fn label(ui: &mut Ui, words: &str) {
    ui.allocate_ui_with_layout(vec2(74.0, 32.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(74.0);
        ui.label(words);
    });
}

fn new_request(ui: &mut Ui, acts: &mut Acts) {
    if primary(ui, true, "New request").on_hover_text("Ctrl+N").clicked() {
        acts.run(|app| app.create("", RequestDefinition::default()));
    }
}

fn import(ui: &mut Ui, acts: &mut Acts) {
    if button(ui, "Import") {
        acts.run(|app| app.overlay = Some(Overlay::import()));
    }
}

fn options(ui: &mut Ui, acts: &mut Acts) {
    let options = icon_button(ui, Icon::Dots, "Collection options", true, true);
    Popup::menu(&options).show(|ui| folder_menu(ui, "", acts));
}

/// The name of the open workspace, which opens the list of workspaces.
fn workspace_menu(ui: &mut Ui, name: &str, settings: &Settings, space: f32, acts: &mut Acts) {
    let look = look(ui);
    let wanted = ui.painter().layout_no_wrap(name.to_owned(), text(14.0), look.ink).size().x + 42.0;
    let width = wanted.min(space);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let active = response.hovered() || response.has_focus();
    let edge = if response.has_focus() { Stroke::new(2.0, look.accent) } else { Stroke::new(1.0, look.edge) };
    ui.painter().rect(rect, 6.0, if active { look.hover } else { look.bg }, edge, StrokeKind::Inside);
    let place = Rect::from_min_max(pos2(rect.left() + 10.0, rect.top()), pos2(rect.right() - 28.0, rect.bottom()));
    cut_text(ui, place, name, text(14.0), look.ink, Align2::LEFT_CENTER);
    arrow(ui, rect.right_center() - vec2(16.0, 0.0), true, look.quiet);
    Popup::menu(&response).show(|ui| {
        if menu_item(ui, "My requests", settings.workspace.is_none(), false) {
            acts.run(|app| app.open_workspace(None));
        }
        for folder in &settings.recent_workspaces {
            if menu_item(ui, folder, settings.workspace.as_ref() == Some(folder), false) {
                let folder = folder.clone();
                acts.run(move |app| app.open_workspace(Some(&folder)));
            }
        }
        if menu_item(ui, "Open or create a workspace…", false, false) {
            acts.run(App::pick_workspace);
        }
    });
    response.on_hover_text(settings.workspace.as_deref().unwrap_or("Change workspace"));
}

/// The requests and folders saved in the open workspace.
pub struct Collection<'a> {
    pub tree: &'a Tree,
    pub busy: Vec<&'a str>,
    pub workspace: String,
    pub settings: &'a Settings,
    pub filter: &'a mut String,
}

impl Collection<'_> {
    pub fn show(self, ui: &mut Ui, acts: &mut Acts) {
        heading(ui, "Workspace Requests", 18.0);
        let one_line = ui.available_width() >= 440.0;
        ui.horizontal(|ui| {
            label(ui, "Workspace:");
            let space = ui.available_width() - if one_line { BUTTONS } else { 0.0 };
            workspace_menu(ui, &self.workspace, self.settings, space, acts);
            if one_line {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    options(ui, acts);
                    import(ui, acts);
                    new_request(ui, acts);
                });
            }
        });
        if !one_line {
            ui.horizontal(|ui| {
                new_request(ui, acts);
                import(ui, acts);
                options(ui, acts);
            });
        }
        ui.horizontal(|ui| {
            label(ui, "Filter:");
            Field { name: "Filter requests", hint: "Name, URL or folder", ..Default::default() }.show(ui, self.filter);
        });
        if self.tree.requests.is_empty() && self.tree.folders.is_empty() && self.tree.problems.is_empty() {
            return empty(ui, "Send a request", "Paste a URL or a cURL command, or press Ctrl+N.");
        }

        let filter = self.filter.to_lowercase();
        let words: Vec<&str> = filter.split_whitespace().collect();
        let mut items = vec![];
        if words.is_empty() {
            let mut children = Children::new();
            for id in &self.tree.folders {
                children.entry(parent(id)).or_default().0.push(id);
            }
            for request in &self.tree.requests {
                children.entry(&request.folder).or_default().1.push(request);
            }
            flatten(&children, "", 0, &self.settings.closed_folders, &mut items);
        } else {
            let found = self.tree.requests.iter().filter(|r| {
                let all = format!("{} {} {} {}", r.method, r.name, r.url, r.folder).to_lowercase();
                words.iter().all(|word| all.contains(word))
            });
            items.extend(found.map(|r| Item::Request(r, 0)));
        }
        if items.is_empty() && !words.is_empty() {
            ui.label(super::widgets::quiet(ui, "No request matches."));
        }
        items.extend(self.tree.problems.iter().map(|(id, message)| Item::Problem(id, message)));

        let area = ui.available_rect_before_wrap();
        let mut target = ui.rect_contains_pointer(area).then_some("");
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW, items.len(), |ui, range| {
            for item in &items[range] {
                let (folder, over) = match item {
                    Item::Folder(id, depth, open) => (*id, folder_row(ui, id, *depth, *open, acts)),
                    Item::Request(row, depth) => (row.folder.as_str(), request_row(ui, row, *depth, self.busy.contains(&&*row.id), acts)),
                    Item::Problem(id, message) => ("", problem_row(ui, id, message, acts)),
                };
                if over {
                    target = Some(folder);
                }
            }
        });
        dragging(ui, target, acts);
    }
}

fn dragging(ui: &Ui, target: Option<&str>, acts: &mut Acts) {
    let Some(dragged) = DragAndDrop::payload::<Dragged>(ui.ctx()) else { return };
    let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) else { return };
    let row = &dragged.0;
    let moves = target.filter(|folder| *folder != row.folder);
    if ui.input(|i| i.pointer.any_released()) {
        if let Some(folder) = moves {
            let (row, folder) = (row.clone(), folder.to_owned());
            acts.run(move |app| app.relocate(&row.id, &folder, &row.name));
        }
        return;
    }
    let words = match moves {
        Some("") => format!("Move {} to the top level", row.label()),
        Some(folder) => format!("Move {} to {}", row.label(), folder.replace('/', " / ")),
        None => row.label(),
    };
    Area::new(Id::unique("dragged")).order(Order::Tooltip).interactable(false).fixed_pos(pointer + vec2(14.0, 10.0)).show(ui.ctx(), |ui| {
        ui.style_mut().wrap_mode = Some(eframe::egui::TextWrapMode::Extend);
        Frame::popup(ui.style()).show(ui, |ui| ui.label(words));
    });
}

struct Row {
    rect: Rect,
    response: eframe::egui::Response,
}

fn row(ui: &mut Ui, id: &str, name: &str, sense: Sense) -> Row {
    let look = look(ui);
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
    let response = ui.interact(rect, ui.scope_id().with(("row", id)), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if ui.rect_contains_pointer(rect) {
        ui.painter().rect_filled(rect, 6.0, look.hover);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 6.0, Stroke::new(2.0, look.accent), StrokeKind::Inside);
    }
    Row { rect, response }
}

/// The menu button at the end of a row. It shows only while the pointer is on the row.
fn more(ui: &mut Ui, id: &str, name: &str, rect: Rect) -> eframe::egui::Response {
    let place = Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), vec2(28.0, 28.0));
    let visible = ui.rect_contains_pointer(rect);
    let builder = UiBuilder::new().id_salt(("more", id)).max_rect(place);
    ui.scope_builder(builder, |ui| icon_button(ui, Icon::Dots, name, true, visible)).inner
}

fn folder_row(ui: &mut Ui, id: &str, depth: usize, open: bool, acts: &mut Acts) -> bool {
    let look = look(ui);
    let Row { rect, response } = row(ui, id, leaf(id), Sense::click());
    let left = rect.left() + 12.0 + depth as f32 * 14.0;
    arrow(ui, pos2(left + 5.0, rect.center().y), open, look.quiet);
    let place = Rect::from_min_max(pos2(left + 20.0, rect.top()), pos2(rect.right() - 34.0, rect.bottom()));
    cut_text(ui, place, leaf(id), strong(14.0), look.ink, Align2::LEFT_CENTER);
    let options = more(ui, id, &format!("More for folder {id}"), rect);
    Popup::menu(&options).show(|ui| folder_menu(ui, id, acts));
    response.context_menu(|ui| folder_menu(ui, id, acts));
    if response.clicked() {
        let id = id.to_owned();
        acts.run(move |app| {
            app.change(|s| match s.closed_folders.iter().position(|c| *c == id) {
                Some(at) => drop(s.closed_folders.remove(at)),
                None => s.closed_folders.push(id),
            });
        });
    }
    ui.rect_contains_pointer(rect)
}

fn request_row(ui: &mut Ui, request: &RequestRow, depth: usize, busy: bool, acts: &mut Acts) -> bool {
    let look = look(ui);
    let name = request.label();
    let Row { rect, response } = row(ui, &request.id, &name, Sense::click_and_drag());
    let left = rect.left() + 12.0 + depth as f32 * 14.0;
    let method = match request.method.as_str() {
        "DELETE" => "DEL",
        "OPTIONS" => "OPT",
        method => method,
    };
    let place = Rect::from_min_max(pos2(left, rect.top()), pos2(left + 46.0, rect.bottom()));
    cut_text(ui, place, method, strong(12.0), look.method(&request.method), Align2::LEFT_CENTER);
    let place = Rect::from_min_max(pos2(left + 50.0, rect.top()), pos2(rect.right() - 34.0, rect.bottom()));
    let words = if busy { format!("{name} …") } else { name.clone() };
    cut_text(ui, place, &words, text(14.0), look.ink, Align2::LEFT_CENTER);
    let options = more(ui, &request.id, &format!("More for {name}"), rect);
    Popup::menu(&options).show(|ui| request_menu(ui, request, acts));
    response.context_menu(|ui| request_menu(ui, request, acts));
    response.dnd_set_drag_payload(Dragged(request.clone()));
    if response.clicked() {
        let id = request.id.clone();
        acts.run(move |app| app.go_to(&id));
    }
    ui.rect_contains_pointer(rect)
}

fn problem_row(ui: &mut Ui, id: &str, message: &str, acts: &mut Acts) -> bool {
    let name = format!("Cannot read {id}");
    let Row { rect, response } = row(ui, id, &name, Sense::click());
    cut_text(ui, rect.shrink2(vec2(12.0, 0.0)), &name, text(14.0), look(ui).accent, Align2::LEFT_CENTER);
    if response.on_hover_text(message).clicked() {
        let words = format!("{id}: {message}");
        acts.run(move |app| app.notify(words, true));
    }
    ui.rect_contains_pointer(rect)
}
