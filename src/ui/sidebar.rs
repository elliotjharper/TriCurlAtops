use std::collections::HashMap;

use eframe::egui::{
    Align2, Area, Button, DragAndDrop, Frame, Id, Order, Popup, Rect, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    WidgetInfo, pos2, vec2,
};

use super::{
    Acts, Overlay,
    theme::{look, strong, text},
    widgets::{Field, Icon, arrow, cut_text, icon_button, menu_item},
};
use crate::{
    model::{RequestDefinition, RequestRow, Tree},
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

pub struct Sidebar<'a> {
    pub tree: &'a Tree,
    pub selected: Option<&'a str>,
    pub busy: Vec<&'a str>,
    pub closed: &'a [String],
    pub filter: &'a mut String,
}

impl Sidebar<'_> {
    pub fn show(self, ui: &mut Ui, acts: &mut Acts) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let width = ui.available_width() - 28.0 - 74.0 - 12.0;
            if ui.add_sized([width, 32.0], Button::new("New request")).on_hover_text("Ctrl+N").clicked() {
                acts.run(|app| app.create("", RequestDefinition::default()));
            }
            if ui.add_sized([74.0, 32.0], Button::new("Import")).clicked() {
                acts.run(|app| app.overlay = Some(Overlay::import()));
            }
            let options = icon_button(ui, Icon::Dots, "Collection options", true, true);
            Popup::menu(&options).show(|ui| folder_menu(ui, "", acts));
        });
        Field { name: "Filter requests", hint: "Filter", ..Default::default() }.show(ui, self.filter);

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
            flatten(&children, "", 0, self.closed, &mut items);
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
                    Item::Request(row, depth) => {
                        let selected = self.selected == Some(&row.id);
                        (row.folder.as_str(), request_row(ui, row, *depth, selected, self.busy.contains(&&*row.id), acts))
                    }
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

fn row(ui: &mut Ui, id: &str, name: &str, selected: bool, sense: Sense) -> Row {
    let look = look(ui);
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
    let response = ui.interact(rect, ui.scope_id().with(("row", id)), sense);
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, name));
    if selected || ui.rect_contains_pointer(rect) {
        ui.painter().rect_filled(rect, 6.0, if selected { look.bg } else { look.hover });
    }
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 6.0, Stroke::new(2.0, look.bill), StrokeKind::Inside);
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
    let Row { rect, response } = row(ui, id, leaf(id), false, Sense::click());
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

fn request_row(ui: &mut Ui, request: &RequestRow, depth: usize, selected: bool, busy: bool, acts: &mut Acts) -> bool {
    let look = look(ui);
    let name = request.label();
    let Row { rect, response } = row(ui, &request.id, &name, selected, Sense::click_and_drag());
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
    cut_text(ui, place, &words, if selected { strong(14.0) } else { text(14.0) }, look.ink, Align2::LEFT_CENTER);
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
    let Row { rect, response } = row(ui, id, &name, false, Sense::click());
    cut_text(ui, rect.shrink2(vec2(12.0, 0.0)), &name, text(14.0), look(ui).bill, Align2::LEFT_CENTER);
    if response.on_hover_text(message).clicked() {
        let words = format!("{id}: {message}");
        acts.run(move |app| app.notify(words, true));
    }
    ui.rect_contains_pointer(rect)
}
