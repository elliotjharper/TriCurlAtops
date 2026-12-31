use eframe::egui::{
    Align, Align2, Context, Frame, Id, Key, Label, Layout, Margin, Modal, Modifiers, RichText, Role, ScrollArea, Sense, Ui, WidgetInfo,
    vec2,
};

use super::{
    Action, App,
    request::method_text,
    theme::{look, strong, text},
    widgets::{Field, button, choice, code, cut_text, heading, primary, quiet},
};
use crate::{
    curl,
    model::{ImportPlan, RequestDefinition, label},
};

type Place = Box<dyn FnOnce(&mut App, String, String)>;

/// A dialog that covers the window. Only one can be open.
pub enum Overlay {
    Palette {
        search: String,
        index: usize,
    },
    Import {
        text: String,
        plan: Option<ImportPlan>,
    },
    Place {
        title: &'static str,
        action: &'static str,
        name: String,
        folder: Option<String>,
        run: Option<Place>,
    },
    Confirm {
        title: String,
        text: String,
        action: String,
        run: Option<Action>,
    },
    /// The open request changed on disk while it was being edited.
    Conflict {
        disk: Box<RequestDefinition>,
        version: String,
    },
}

impl Overlay {
    pub fn palette() -> Self {
        Self::Palette { search: String::new(), index: 0 }
    }
    pub fn import() -> Self {
        Self::Import { text: String::new(), plan: None }
    }
    pub fn confirm(title: &str, text: &str, action: &str, run: impl FnOnce(&mut App) + 'static) -> Self {
        Self::Confirm { title: title.into(), text: text.into(), action: action.into(), run: Some(Box::new(run)) }
    }
    pub fn place(
        title: &'static str,
        action: &'static str,
        name: String,
        folder: Option<String>,
        run: impl FnOnce(&mut App, String, String) + 'static,
    ) -> Self {
        Self::Place { title, action, name, folder, run: Some(Box::new(run)) }
    }
}

/// What the user did with a dialog in this frame.
enum Answer {
    Nothing,
    Close,
    Run(Action),
}

fn act(run: impl FnOnce(&mut App) + 'static) -> Answer {
    Answer::Run(Box::new(run))
}

fn end_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), add);
}

/// Asks for keyboard focus once, when the dialog opens.
fn focus_first(ui: &Ui, response: &eframe::egui::Response) -> bool {
    let id = Id::unique("dialog focus");
    let first = ui.data_mut(|d| !std::mem::replace(d.get_temp_mut_or_default::<bool>(id), true));
    if first {
        response.request_focus();
    }
    first
}

impl App {
    pub(super) fn show_overlay(&mut self, ctx: &Context) {
        let Some(mut overlay) = self.overlay.take() else {
            ctx.data_mut(|d| d.remove::<bool>(Id::unique("dialog focus")));
            return;
        };
        let (width, top): (f32, bool) = match overlay {
            Overlay::Palette { .. } => (600.0, true),
            Overlay::Import { .. } => (720.0, false),
            _ => (460.0, false),
        };
        let screen = ctx.content_rect();
        let mut modal = Modal::new(Id::unique("dialog")).backdrop_color(eframe::egui::Color32::from_black_alpha(119));
        if top {
            modal = modal.area(Modal::default_area(Id::unique("palette")).anchor(Align2::CENTER_TOP, vec2(0.0, screen.height() * 0.12)));
        }
        let style = ctx.global_style();
        let margin = Margin::same(if top { 8 } else { 20 });
        let shown = modal.frame(Frame::window(&style).inner_margin(margin)).show(ctx, |ui| {
            ui.set_width(width.min(screen.width() * 0.92 - 40.0));
            ui.spacing_mut().item_spacing.y = 12.0;
            self.overlay_content(ui, &mut overlay)
        });
        let must_answer = matches!(overlay, Overlay::Conflict { .. });
        match shown.inner {
            Answer::Run(run) => {
                ctx.data_mut(|d| d.remove::<bool>(Id::unique("dialog focus")));
                run(self);
            }
            Answer::Close => {}
            Answer::Nothing if shown.should_close() && !must_answer => {}
            Answer::Nothing => self.overlay = Some(overlay),
        }
    }

    fn overlay_content(&mut self, ui: &mut Ui, overlay: &mut Overlay) -> Answer {
        match overlay {
            Overlay::Palette { search, index } => self.palette(ui, search, index),
            Overlay::Import { text, plan } => self.import(ui, text, plan),
            Overlay::Place { title, action, name, folder, run } => {
                heading(ui, *title, 18.0);
                ui.label(RichText::new("Name").font(strong(14.0)));
                let field = Field { name: "Name", ..Default::default() };
                let id = field.id(ui);
                let response = field.show(ui, name);
                if focus_first(ui, &response) {
                    super::select_all(ui.ctx(), id, name);
                }
                let entered = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if let Some(folder) = folder {
                    ui.label(RichText::new("Folder").font(strong(14.0)));
                    let mut options = vec![(String::new(), "Top level".to_owned())];
                    options.extend(self.tree.folders.iter().map(|id| (id.clone(), id.replace('/', " / "))));
                    choice(ui, "Folder", ui.available_width(), &options, folder);
                }
                let valid = folder.is_some() || !name.trim().is_empty();
                let mut answer = Answer::Nothing;
                end_row(ui, |ui| {
                    if (primary(ui, valid, action).clicked() || entered)
                        && valid
                        && let Some(run) = run.take()
                    {
                        let (name, folder) = (name.trim().to_owned(), folder.clone().unwrap_or_default());
                        answer = act(move |app| run(app, name, folder));
                    } else if button(ui, "Cancel") {
                        answer = Answer::Close;
                    }
                });
                answer
            }
            Overlay::Confirm { title, text, action, run } => {
                heading(ui, title.as_str(), 18.0);
                ui.label(text.as_str());
                let mut answer = Answer::Nothing;
                end_row(ui, |ui| {
                    let yes = primary(ui, true, action);
                    focus_first(ui, &yes);
                    if yes.clicked() {
                        answer = run.take().map_or(Answer::Close, Answer::Run);
                    } else if button(ui, "Cancel") {
                        answer = Answer::Close;
                    }
                });
                answer
            }
            Overlay::Conflict { disk, version } => {
                heading(ui, "This request also changed on disk", 18.0);
                ui.label("Another program changed this file while you were editing it:");
                if let super::View::Request(view) = &self.view {
                    ui.label(code(&view.id));
                }
                let mut answer = Answer::Nothing;
                end_row(ui, |ui| {
                    if primary(ui, true, "Keep mine").clicked() {
                        answer = act(App::keep_mine);
                    } else if button(ui, "Use the version on disk") {
                        let (disk, version) = (std::mem::take(&mut **disk), std::mem::take(version));
                        answer = act(move |app| app.use_disk(disk, version));
                    }
                });
                answer
            }
        }
    }

    fn import(&mut self, ui: &mut Ui, text: &mut String, plan: &mut Option<ImportPlan>) -> Answer {
        heading(ui, plan.as_ref().map_or("Import", |p| p.title.as_str()), 18.0);
        let mut parsed = None;
        let mut warnings: &[String] = &[];
        if let Some(plan) = plan {
            let n = plan.requests.len();
            let noun = if n == 1 { "request" } else { "requests" };
            ui.label(format!("Creates {n} {noun} in a new folder. Variables that already have a value keep it."));
            ui.spacing_mut().item_spacing.y = 4.0;
            ScrollArea::vertical().id_salt("plan").max_height(260.0).auto_shrink([false, true]).show_rows(ui, 24.0, n, |ui, range| {
                ui.spacing_mut().interact_size.y = 0.0;
                for (folder, request) in &plan.requests[range] {
                    ui.horizontal(|ui| {
                        ui.set_height(24.0);
                        ui.label(method_text(ui, &request.method));
                        let place = if folder.is_empty() { String::new() } else { format!("{folder} / ") };
                        ui.add(Label::new(format!("{place}{}", label(&request.name, &request.url))).truncate());
                    });
                }
            });
            warnings = &plan.warnings;
        } else {
            ui.label(RichText::new("cURL command").font(strong(14.0)));
            ScrollArea::vertical().id_salt("curl").max_height(220.0).show(ui, |ui| {
                let response = Field { name: "cURL command", mono: true, rows: 8, ..Default::default() }.show(ui, text);
                focus_first(ui, &response);
            });
            let mut choose = false;
            ui.horizontal(|ui| {
                ui.label("or");
                choose = button(ui, "Choose an OpenAPI 3 file");
            });
            if choose {
                return act(App::plan_openapi);
            }
            if !text.trim().is_empty() {
                parsed = Some(curl::parse(text));
            }
        }
        match &parsed {
            Some(Err(error)) => {
                let words = if curl::looks_like(text) { error } else { "Paste a command that starts with curl." };
                ui.label(RichText::new(words).color(look(ui).accent));
            }
            Some(Ok((request, left_out))) => {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Creates");
                    ui.label(RichText::new(&request.method).font(strong(14.0)));
                    ui.label(code(&request.url));
                });
                warnings = left_out;
            }
            None => {}
        }
        if !warnings.is_empty() {
            ui.label(RichText::new("Not converted").font(strong(14.0)).color(look(ui).accent));
            ScrollArea::vertical().id_salt("warnings").max_height(160.0).auto_shrink([false, true]).show(ui, |ui| {
                for warning in warnings {
                    ui.add(Label::new(warning).wrap());
                }
            });
        }
        let ready = plan.is_some() || matches!(parsed, Some(Ok(_)));
        let mut answer = Answer::Nothing;
        end_row(ui, |ui| {
            if primary(ui, ready, "Import").clicked() {
                if let Some(plan) = plan.take() {
                    answer = act(move |app| app.apply_import(&plan));
                } else if let Some(Ok((request, _))) = parsed {
                    answer = act(move |app| app.create("", request));
                }
            } else if button(ui, "Cancel") {
                answer = Answer::Close;
            }
        });
        answer
    }

    fn palette(&mut self, ui: &mut Ui, search: &mut String, index: &mut usize) -> Answer {
        let (step, enter) = ui.input_mut(|i| {
            let down = i.consume_key(Modifiers::NONE, Key::ArrowDown);
            let up = i.consume_key(Modifiers::NONE, Key::ArrowUp);
            (isize::from(down) - isize::from(up), i.consume_key(Modifiers::NONE, Key::Enter))
        });
        let words = "Go to a request or command";
        let response = Field { name: words, hint: words, ..Default::default() }.show(ui, search);
        focus_first(ui, &response);
        if response.changed() {
            *index = 0;
        }
        let lower = search.to_lowercase();
        let wanted: Vec<&str> = lower.split_whitespace().collect();
        let mut found: Vec<_> = self.commands();
        found.retain(|(title, hint, _)| {
            let all = format!("{title} {hint}").to_lowercase();
            wanted.iter().all(|word| all.contains(word))
        });
        found.truncate(50);
        if found.is_empty() {
            ui.label(quiet(ui, "Nothing matches."));
            return Answer::Nothing;
        }
        *index = (*index as isize + step).rem_euclid(found.len() as isize) as usize;
        let mut chosen = enter.then_some(*index);
        ui.spacing_mut().item_spacing.y = 0.0;
        let height = ui.ctx().content_rect().height() * 0.5;
        ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            let look = look(ui);
            for (at, (title, hint, _)) in found.iter().enumerate() {
                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                response.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, at == *index, title));
                if at == *index || response.hovered() {
                    ui.painter().rect_filled(rect, 6.0, look.panel);
                }
                if at == *index && step != 0 {
                    response.scroll_to_me(None);
                }
                let inner = rect.shrink2(vec2(10.0, 0.0));
                let (main, side) = inner.split_left_right_at_fraction(0.62);
                cut_text(ui, main, title, text(14.0), look.ink, Align2::LEFT_CENTER);
                cut_text(ui, side, hint, text(14.0), look.quiet, Align2::RIGHT_CENTER);
                if response.clicked() {
                    chosen = Some(at);
                }
            }
        });
        chosen.map_or(Answer::Nothing, |at| Answer::Run(found.swap_remove(at).2))
    }
}
