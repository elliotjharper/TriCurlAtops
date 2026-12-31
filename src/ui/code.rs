use std::{collections::BTreeSet, ops::Range, sync::Arc};

use eframe::egui::{
    self, Align2, Color32, CursorIcon, Event, EventFilter, FontId, Galley, Key, Modifiers, Rect, Role, ScrollArea, Sense, Stroke, Ui,
    cache::{ComputerMut, FrameCache},
    pos2,
    text::{CCursor, LayoutJob, TextFormat},
    vec2,
};

use super::{
    theme::{Look, look, mono},
    widgets::{self, Field, Icon, icon_button, quiet},
};
use crate::json::{self, Token};

const FONT_SIZE: f32 = 13.5;
const ROW: f32 = 20.0;
/// Colouring is skipped for lines longer than this, because it would have to be redone for every frame.
const MAX_COLOURED: usize = 100_000;
const MAX_MATCHES: usize = 10_000;

fn colour(look: &Look, token: Token) -> Color32 {
    match token {
        Token::Key | Token::Other => look.ink,
        Token::Text => look.text_value,
        Token::Value => look.number_value,
    }
}

#[derive(Default)]
struct Colourer;

impl ComputerMut<(&str, bool, bool), LayoutJob> for Colourer {
    fn compute(&mut self, (text, is_json, dark): (&str, bool, bool)) -> LayoutJob {
        let look = super::theme::of(dark);
        let mut job = LayoutJob::default();
        let format = |color| TextFormat { line_height: Some(ROW), ..TextFormat::simple(mono(FONT_SIZE), color) };
        if is_json && text.len() < 4 * MAX_COLOURED {
            for (start, end, token) in json::tokens(text) {
                job.append(&text[start..end], 0.0, format(colour(look, token)));
            }
        }
        if job.is_empty() {
            job.append(text, 0.0, format(look.ink));
        }
        job
    }
}

#[derive(Default)]
struct Checker;

impl ComputerMut<&str, bool> for Checker {
    fn compute(&mut self, text: &str) -> bool {
        json::is_json(text)
    }
}

/// Reports whether the text is JSON. The answer is kept while the text stays the same.
pub fn is_json(ui: &Ui, text: &str) -> bool {
    ui.memory_mut(|m| *m.caches.cache::<FrameCache<bool, Checker>>().get(text))
}

/// Edits the body of a request.
pub fn editor(ui: &mut Ui, text: &mut String, is_json: bool) -> bool {
    let look = look(ui);
    let dark = ui.visuals().dark_mode;
    let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
        let key = (text.as_str(), is_json, dark);
        let mut job = ui.memory_mut(|m| m.caches.cache::<FrameCache<LayoutJob, Colourer>>().get(key).clone());
        job.wrap.max_width = width;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let size = ui.available_size();
    let rect = ui.available_rect_before_wrap();
    let id = ui.scope_id().with("body text");
    let mut changed = false;
    ScrollArea::vertical().id_salt("body").auto_shrink(false).max_height(size.y).show(ui, |ui| {
        let edit = egui::TextEdit::multiline(text)
            .id(id)
            .code_editor()
            .font(mono(FONT_SIZE))
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 6)))
            .desired_width(f32::INFINITY)
            .min_size(size)
            .layouter(&mut layouter);
        changed = ui.add(edit).accessible_name("Body text").changed();
    });
    let edge = if ui.memory(|m| m.has_focus(id)) { Stroke::new(2.0, look.accent) } else { Stroke::new(1.0, look.edge) };
    ui.painter().rect_stroke(rect, 6.0, edge, egui::StrokeKind::Inside);
    changed
}

#[derive(Default)]
struct Find {
    query: String,
    matches: Vec<usize>,
    at: usize,
    focus: bool,
}

/// Shows text that cannot be edited. Only the rows in sight are laid out, so size hardly matters.
pub struct CodeView {
    pub text: String,
    is_json: bool,
    /// Where each line starts.
    lines: Vec<u32>,
    /// The line, start and end of each row on screen, after wrapping and folding.
    rows: Vec<(u32, u32, u32)>,
    columns: usize,
    folded: BTreeSet<u32>,
    anchor: usize,
    head: usize,
    find: Option<Find>,
    reveal: Option<usize>,
}

impl CodeView {
    pub fn new(text: String, is_json: bool) -> Self {
        let mut lines = vec![0];
        lines.extend(text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(at, _)| at as u32 + 1));
        Self { text, is_json, lines, rows: vec![], columns: 0, folded: BTreeSet::new(), anchor: 0, head: 0, find: None, reveal: None }
    }

    /// The bytes of one line, without its line break.
    fn line(&self, line: usize) -> Range<usize> {
        let start = self.lines[line] as usize;
        let end = self.lines.get(line + 1).map_or(self.text.len(), |next| *next as usize - 1);
        let cr = self.text[start..end].ends_with('\r');
        start..end - usize::from(cr)
    }

    fn indent(&self, line: usize) -> usize {
        self.text[self.line(line)].bytes().take_while(|b| *b == b' ').count()
    }

    fn opens(&self, line: usize) -> bool {
        self.is_json && self.text[self.line(line)].ends_with(['{', '['])
    }

    fn wrap(&mut self, columns: usize) {
        let mut rows = Vec::with_capacity(self.lines.len());
        let mut line = 0;
        while line < self.lines.len() {
            let Range { start, end } = self.line(line);
            let text = &self.text[start..end];
            let mut from = start;
            if text.len() > columns {
                let mut used = 0;
                for (at, c) in text.char_indices() {
                    let width = match c {
                        '\t' => 4,
                        c if c >= '\u{1100}' => 2,
                        _ => 1,
                    };
                    if used + width > columns && start + at > from {
                        rows.push((line as u32, from as u32, (start + at) as u32));
                        from = start + at;
                        used = 0;
                    }
                    used += width;
                }
            }
            rows.push((line as u32, from as u32, end as u32));
            if self.folded.contains(&(line as u32)) {
                let depth = self.indent(line);
                line += 1;
                while line < self.lines.len() && self.indent(line) > depth {
                    line += 1;
                }
            } else {
                line += 1;
            }
        }
        self.rows = rows;
        self.columns = columns;
    }

    fn row_of(&self, at: usize) -> usize {
        self.rows.partition_point(|(_, start, _)| *start as usize <= at).saturating_sub(1)
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    fn galley(&self, ui: &Ui, row: usize, tokens: &mut (usize, Vec<(usize, usize, Token)>)) -> Arc<Galley> {
        let look = look(ui);
        let (line, start, end) = self.rows[row];
        let (start, end) = (start as usize, end as usize);
        let whole = self.line(line as usize);
        let mut job = LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        if self.is_json && whole.len() < MAX_COLOURED {
            // A wrapped line fills many rows, so its tokens are found only once.
            if tokens.0 != line as usize {
                *tokens = (line as usize, json::tokens(&self.text[whole.clone()]));
            }
            for (a, b, token) in &tokens.1 {
                let (a, b) = ((whole.start + a).max(start), (whole.start + b).min(end));
                if a < b {
                    job.append(&self.text[a..b], 0.0, TextFormat::simple(mono(FONT_SIZE), colour(look, *token)));
                }
            }
        } else {
            job.append(&self.text[start..end], 0.0, TextFormat::simple(mono(FONT_SIZE), look.ink));
        }
        if self.folded.contains(&line) && end == whole.end {
            job.append(" … ", 0.0, TextFormat::simple(mono(FONT_SIZE), look.quiet));
        }
        ui.fonts_mut(|f| f.layout_job(job))
    }

    pub fn open_find(&mut self) {
        self.find.get_or_insert_default().focus = true;
    }

    fn search(&mut self) {
        let Some(find) = &mut self.find else { return };
        find.at = 0;
        find.matches.clear();
        if !find.query.is_empty() {
            // Lowering only ASCII letters keeps every position the same as in the original.
            let (text, query) = (self.text.to_ascii_lowercase(), find.query.to_ascii_lowercase());
            find.matches = text.match_indices(&query).map(|(at, _)| at).take(MAX_MATCHES).collect();
        }
        self.go(0);
    }

    fn go(&mut self, step: isize) {
        let Some(find) = &mut self.find else { return };
        if find.matches.is_empty() {
            return;
        }
        find.at = (find.at as isize + step).rem_euclid(find.matches.len() as isize) as usize;
        self.reveal = Some(find.matches[find.at]);
        if !self.folded.is_empty() {
            self.folded.clear();
            self.columns = 0;
        }
    }

    fn find_bar(&mut self, ui: &mut Ui) {
        let Some(find) = &mut self.find else { return };
        let mut step = None;
        let mut changed = false;
        let mut close = false;
        ui.horizontal(|ui| {
            let field = Field { name: "Find in response", hint: "Find", width: 220.0, mono: true, ..Default::default() };
            let id = field.id(ui);
            if ui.memory(|m| m.has_focus(id)) {
                step = ui.input_mut(|i| {
                    let back = i.consume_key(Modifiers::SHIFT, Key::Enter);
                    if back { Some(-1) } else { i.consume_key(Modifiers::NONE, Key::Enter).then_some(1) }
                });
            }
            let response = field.show(ui, &mut find.query);
            changed = response.changed();
            // Escape has already taken the focus away by the time it can be seen here.
            close = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
            if std::mem::take(&mut find.focus) {
                response.request_focus();
            }
            let count = match find.matches.len() {
                0 if find.query.is_empty() => String::new(),
                0 => "Not found".into(),
                MAX_MATCHES => format!("{} of {MAX_MATCHES} or more", find.at + 1),
                n => format!("{} of {n}", find.at + 1),
            };
            ui.label(quiet(ui, count));
            let any = !find.matches.is_empty();
            if widgets::button_if(ui, any, "Previous") {
                step = Some(-1);
            }
            if widgets::button_if(ui, any, "Next") {
                step = Some(1);
            }
            close |= icon_button(ui, Icon::Cross, "Close find", true, true).clicked();
        });
        if close {
            self.find = None;
        } else if changed {
            self.search();
        } else if let Some(step) = step {
            self.go(step);
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        self.find_bar(ui);
        let look = look(ui);
        let font: FontId = mono(FONT_SIZE);
        let advance = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
        let outer = ui.available_rect_before_wrap();
        let gutter = (self.lines.len().to_string().len().max(2) as f32 * advance + 30.0).round();
        let columns = (((outer.width() - gutter - 20.0) / advance) as usize).max(10);
        if columns != self.columns {
            // The row at the top stays at the top when the width changes.
            self.wrap(columns);
        }
        ui.painter().rect_filled(outer, 6.0, look.bg);
        let mut area = ScrollArea::vertical().id_salt("code").auto_shrink(false);
        if let Some(at) = self.reveal.take() {
            area = area.vertical_scroll_offset((self.row_of(at) as f32 * ROW - outer.height() / 3.0).max(0.0));
        }
        let id = ui.scope_id().with("code view");
        area.show_viewport(ui, |ui, viewport| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_height(self.rows.len() as f32 * ROW);
            ui.set_width(ui.available_width());
            let clip = ui.clip_rect().intersect(outer);
            let response = ui.interact(clip, id, Sense::click_and_drag());
            let left = clip.left() + gutter;
            let top = |row: usize| clip.top() + (row as f64 * f64::from(ROW) - f64::from(viewport.min.y)) as f32;
            let first = (viewport.min.y / ROW) as usize;
            let last = ((viewport.max.y / ROW).ceil() as usize + 1).min(self.rows.len());
            let mut tokens = (usize::MAX, vec![]);

            self.pointer(ui, &response, &mut tokens, clip, left, viewport.min.y);
            self.keys(ui, &response, viewport.height());

            let selection = self.selection();
            let painter = ui.painter_at(clip);
            let mut visible = String::new();
            let mut previous = first.checked_sub(1).map(|row| self.rows[row].0);
            for row in first..last {
                let (line, start, end) = self.rows[row];
                let (start, end) = (start as usize, end as usize);
                let y = top(row);
                let galley = self.galley(ui, row, &mut tokens);
                let x = |at: usize| {
                    let chars = self.text[start..at.clamp(start, end)].chars().count();
                    left + galley.pos_from_cursor(CCursor::new(chars)).left()
                };
                let mark = |range: Range<usize>, color: Color32| {
                    let past = if range.end > end { advance } else { 0.0 };
                    if range.start <= end && range.end > start && !range.is_empty() {
                        let mark = Rect::from_min_max(pos2(x(range.start), y), pos2(x(range.end) + past, y + ROW));
                        painter.rect_filled(mark, 0.0, color);
                    }
                };
                if let Some(find) = &self.find {
                    let size = find.query.len();
                    let from = find.matches.partition_point(|at| at + size <= start);
                    for (index, at) in find.matches.iter().enumerate().skip(from).take_while(|(_, at)| **at < end) {
                        mark(*at..at + size, if index == find.at { look.accent.gamma_multiply(0.45) } else { look.select });
                    }
                }
                mark(selection.clone(), look.select);
                if previous != Some(line) {
                    let at = pos2(left - 24.0, y + ROW / 2.0);
                    painter.text(at, Align2::RIGHT_CENTER, line + 1, font.clone(), look.quiet);
                    if self.opens(line as usize) {
                        widgets::arrow(ui, pos2(left - 13.0, y + ROW / 2.0), !self.folded.contains(&line), look.quiet);
                    }
                }
                previous = Some(line);
                let height = galley.size().y;
                painter.galley(pos2(left, y + (ROW - height) / 2.0), galley, look.ink);
                visible += &self.text[start..end];
                visible.push('\n');
            }
            ui.ctx().accesskit_node_builder(id, |node| {
                node.set_role(Role::MultilineTextInput);
                node.set_read_only();
                node.set_label("Response body");
                node.set_value(visible);
            });
            response.context_menu(|ui| {
                if widgets::menu_item(ui, "Copy selection", false, false) {
                    ui.ctx().copy_text(self.text[selection.clone()].to_owned());
                }
                if widgets::menu_item(ui, "Select all", false, false) {
                    (self.anchor, self.head) = (0, self.text.len());
                }
                if widgets::menu_item(ui, "Find", false, false) {
                    self.open_find();
                }
            });
        });
        let edge = if ui.memory(|m| m.has_focus(id)) { Stroke::new(2.0, look.accent) } else { Stroke::new(1.0, look.line) };
        ui.painter().rect_stroke(outer, 6.0, edge, egui::StrokeKind::Inside);
    }

    fn pointer(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        tokens: &mut (usize, Vec<(usize, usize, Token)>),
        clip: Rect,
        left: f32,
        offset: f32,
    ) {
        let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) else { return };
        if response.hovered() {
            ui.set_cursor_icon(if pointer.x < left { CursorIcon::Default } else { CursorIcon::Text });
        }
        let pressed = response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed());
        if !pressed && !response.dragged_by(egui::PointerButton::Primary) && !response.double_clicked() {
            return;
        }
        let row = ((pointer.y - clip.top() + offset) / ROW).max(0.0) as usize;
        let row = row.min(self.rows.len() - 1);
        let (line, start, end) = self.rows[row];
        if pressed {
            response.request_focus();
            if pointer.x < left && self.opens(line as usize) {
                if !self.folded.remove(&line) {
                    self.folded.insert(line);
                }
                self.columns = 0;
                (self.anchor, self.head) = (0, 0);
                return;
            }
        }
        let galley = self.galley(ui, row, tokens);
        let chars = galley.cursor_from_pos(vec2(pointer.x - left, 0.0)).index.0;
        let text = &self.text[start as usize..end as usize];
        let at = start as usize + text.char_indices().nth(chars).map_or(text.len(), |(at, _)| at);
        if response.double_clicked() {
            let part = |c: char| c.is_alphanumeric() || c == '_';
            let line = self.line(line as usize);
            self.anchor = self.text[line.start..at]
                .rfind(|c| !part(c))
                .map_or(line.start, |i| line.start + i + self.text[line.start + i..].chars().next().map_or(0, char::len_utf8));
            self.head = self.text[at..line.end].find(|c| !part(c)).map_or(line.end, |i| at + i);
        } else {
            self.head = at;
            if pressed && !ui.input(|i| i.modifiers.shift) {
                self.anchor = at;
            }
            let beyond = (pointer.y - clip.bottom()).max(0.0) + (pointer.y - clip.top()).min(0.0);
            if beyond != 0.0 {
                ui.scroll_with_delta(vec2(0.0, -beyond));
                ui.request_repaint();
            }
        }
    }

    fn keys(&mut self, ui: &Ui, response: &egui::Response, page: f32) {
        if !response.has_focus() {
            return;
        }
        let filter = EventFilter { vertical_arrows: true, horizontal_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
        let whole = self.rows.len() as f32 * ROW;
        let (copy, all, scroll) = ui.input_mut(|i| {
            let moves = [
                (Key::ArrowDown, ROW * 2.0),
                (Key::ArrowUp, -ROW * 2.0),
                (Key::PageDown, page - ROW),
                (Key::PageUp, ROW - page),
                (Key::End, whole),
                (Key::Home, -whole),
            ];
            let scroll: f32 = moves.iter().filter(|(key, _)| i.consume_key(Modifiers::NONE, *key)).map(|(_, by)| by).sum();
            (i.events.contains(&Event::Copy), i.consume_key(Modifiers::COMMAND, Key::A), scroll)
        });
        if all {
            (self.anchor, self.head) = (0, self.text.len());
        }
        if copy && !self.selection().is_empty() {
            ui.ctx().copy_text(self.text[self.selection()].to_owned());
        }
        if scroll != 0.0 {
            ui.scroll_with_delta_animation(vec2(0.0, -scroll), egui::style::ScrollAnimation::none());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_and_folds() {
        let mut view = CodeView::new("{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": \"éééééééééé\"\n}".into(), true);
        view.wrap(80);
        assert_eq!(view.rows.len(), 7);
        view.folded.insert(1);
        view.wrap(80);
        let shown: Vec<_> = view.rows.iter().map(|(_, a, b)| &view.text[*a as usize..*b as usize]).collect();
        assert_eq!(shown, ["{", "  \"a\": [", "  ],", "  \"b\": \"éééééééééé\"", "}"]);
        view.folded.clear();
        view.wrap(10);
        assert!(view.rows.iter().all(|(_, a, b)| view.text[*a as usize..*b as usize].chars().count() <= 10));
        assert_eq!(view.rows[view.row_of(view.text.len())].0, 6);
    }
}
