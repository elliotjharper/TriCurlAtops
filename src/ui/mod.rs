mod code;
mod dialogs;
mod pages;
mod request;
mod response;
mod sidebar;
mod theme;
mod widgets;

use std::{
    collections::HashMap,
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Align2, Area, CentralPanel, Color32, Context, CursorIcon, Event, Frame, Id, Key, Label, Layout, Margin, Modifiers, Order,
    Panel as SidePanel, Popup, Rect, RichText, Sense, Stroke, ThemePreference, Ui, UiBuilder, ViewportCommand,
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
    vec2,
};

use crate::{
    curl,
    http::Cancel,
    model::{
        Body, Environments, Failure, FolderSettings, ImportPlan, Outcome, RequestDefinition, RequestRow, Res, Settings, Stage, ThemeChoice,
        Tree,
    },
    openapi,
    service::{Job, Service},
    store::{Saved, at, leaf},
};
pub use dialogs::Overlay;
use pages::{EnvironmentsDraft, HistoryView, OpenEntry, SettingsDraft};
use request::{Editor, RequestView};
use response::Panel;
use theme::look;
use widgets::{Icon, icon_button, menu_item};

const SAVE_AFTER: Duration = Duration::from_millis(300);
const RETRY_SAVE_AFTER: Duration = Duration::from_secs(5);
const SAFE_METHODS: [&str; 3] = ["GET", "HEAD", "OPTIONS"];

pub type Action = Box<dyn FnOnce(&mut App)>;

/// What the user asked for while a frame was drawn. It is carried out once the frame is done.
#[derive(Default)]
pub struct Acts(Vec<Action>);

impl Acts {
    fn run(&mut self, action: impl FnOnce(&mut App) + 'static) {
        self.0.push(Box::new(action));
    }
}

/// A finished send, with the token of the pending entry it answers.
type Done = (u64, Panel);
type Pick = Box<dyn Fn() -> Option<PathBuf>>;
type PickNamed = Box<dyn Fn(&str) -> Option<PathBuf>>;

/// The dialogs that belong to Windows. Tests put their own answers here.
pub struct Host {
    pub pick_file: Pick,
    pub pick_folder: Pick,
    /// Asks where to save. It is given a file name to suggest.
    pub save_file: PickNamed,
}

enum View {
    Home,
    Request(Box<RequestView>),
    Folder(String, FolderSettings),
    Environments(EnvironmentsDraft),
    History(Box<HistoryView>),
    Settings(SettingsDraft),
}

#[derive(PartialEq)]
enum Target {
    Request(String),
    Entry(i64),
}

struct Pending {
    token: u64,
    target: Target,
    since: Instant,
    cancel: Cancel,
}

struct Notice {
    text: String,
    bad: bool,
    until: Instant,
}

pub struct App {
    ctx: Context,
    service: Service,
    host: Host,
    tree: Tree,
    environments: Environments,
    view: View,
    overlay: Option<Overlay>,
    panels: HashMap<String, Panel>,
    pending: Vec<Pending>,
    next_token: u64,
    done: (mpsc::Sender<Done>, mpsc::Receiver<Done>),
    notice: Option<Notice>,
    /// When the open view must be written to disk. None when everything is saved.
    save_at: Option<Instant>,
    focus_url: bool,
    filter: String,
    split: f32,
}

/// Selects the whole text of a field.
fn select_all(ctx: &Context, id: Id, text: &str) {
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    let all = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(ctx, id);
}

/// Draws inside a fixed part of the window.
fn pane<R>(ui: &mut Ui, id: &str, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let builder = UiBuilder::new().id_salt(id).max_rect(rect).layout(Layout::top_down(Align::Min));
    let mut inner = ui.new_child(builder);
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    add(&mut inner)
}

fn within(id: &str, folder: &str) -> bool {
    id == folder || id.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

impl App {
    pub fn new(ctx: &Context, service: Service, host: Host) -> Self {
        theme::install(ctx);
        let mut app = Self {
            ctx: ctx.clone(),
            split: service.settings.current.split,
            service,
            host,
            tree: Tree::default(),
            environments: Environments::default(),
            view: View::Home,
            overlay: None,
            panels: HashMap::new(),
            pending: vec![],
            next_token: 0,
            done: mpsc::channel(),
            notice: None,
            save_at: None,
            focus_url: false,
            filter: String::new(),
        };
        app.apply_theme();
        app.enter();
        let notice = std::mem::take(&mut app.service.notice);
        if !notice.is_empty() {
            app.notify(notice, true);
        }
        app
    }

    fn apply_theme(&self) {
        self.ctx.set_theme(match self.service.settings.current.theme {
            ThemeChoice::System => ThemePreference::System,
            ThemeChoice::Light => ThemePreference::Light,
            ThemeChoice::Dark => ThemePreference::Dark,
        });
    }

    fn notify(&mut self, text: impl Into<String>, bad: bool) {
        let until = Instant::now() + Duration::from_secs(if bad { 10 } else { 3 });
        self.notice = Some(Notice { text: text.into(), bad, until });
    }

    /// Unwraps a result, or tells the user what went wrong.
    fn told<T>(&mut self, result: Res<T>) -> Option<T> {
        result.map_err(|error| self.notify(error, true)).ok()
    }

    fn change(&mut self, change: impl FnOnce(&mut Settings)) {
        let result = self.service.settings.update(change);
        self.told(result);
        self.apply_theme();
    }

    /// Shows the open collection as if the app had just started with it.
    fn enter(&mut self) {
        for pending in self.pending.drain(..) {
            pending.cancel.cancel();
        }
        self.panels.clear();
        self.view = View::Home;
        self.save_at = None;
        self.tree = Tree::default();
        self.environments = Environments::default();
        self.reload();
        let last = self.service.settings.current.last_request.get(&self.service.key()).cloned();
        if let Some(id) = last.filter(|id| self.exists(id)) {
            self.open(&id);
        }
    }

    fn reload(&mut self) {
        let tree = self.service.tree();
        if let Some(tree) = self.told(tree) {
            self.tree = tree;
        }
        let environments = self.service.store.environments();
        if let Some(environments) = self.told(environments) {
            self.environments = environments;
        }
    }

    fn exists(&self, id: &str) -> bool {
        self.tree.requests.iter().any(|r| r.id == id)
    }

    fn active(&self) -> String {
        let id = self.service.settings.current.active_environment.get(&self.service.key());
        id.filter(|id| self.environments.find(id).is_some()).cloned().unwrap_or_default()
    }

    // Saving

    fn touched(&mut self) {
        self.save_at = Some(Instant::now() + SAVE_AFTER);
        if let View::Request(view) = &self.view
            && let Some(row) = self.tree.requests.iter_mut().find(|r| r.id == view.id)
        {
            let RequestDefinition { name, method, url, .. } = &view.definition;
            row.name.clone_from(name);
            row.method.clone_from(method);
            row.url.clone_from(url);
        }
    }

    /// Writes the last edits. Returns false when they are not safely on disk, and then nothing may replace the open view.
    fn flush(&mut self) -> bool {
        if self.save_at.is_none() {
            return true;
        }
        let store = &self.service.store;
        let result = match &mut self.view {
            View::Request(view) => match store.save(&view.id, &view.definition, Some(&view.version)) {
                Ok(Saved::Written(version)) => {
                    view.version = version;
                    Ok(())
                }
                Ok(Saved::Conflict { disk, version }) => {
                    self.save_at = None;
                    self.overlay = Some(Overlay::Conflict { disk, version });
                    return false;
                }
                Err(error) => Err(error),
            },
            View::Folder(id, settings) => store.write_folder(id, settings),
            View::Environments(_) => store.save_environments(&self.environments).map(|_| ()),
            View::Home | View::History(_) | View::Settings(_) => Ok(()),
        };
        match result {
            Ok(()) => {
                self.save_at = None;
                true
            }
            Err(error) => {
                self.save_at = Some(Instant::now() + RETRY_SAVE_AFTER);
                self.notify(format!("Not saved, but still here. {error}"), true);
                false
            }
        }
    }

    /// Saves when it is time to, and holds the window open while a conflict waits for an answer.
    fn keep_safe(&mut self, ctx: &Context) {
        if let Some(due) = self.save_at {
            match due.checked_duration_since(Instant::now()) {
                Some(left) => ctx.request_repaint_after(left),
                None => {
                    self.flush();
                    ctx.request_repaint();
                }
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.flush();
            // Closing now would lose the edits. Any other failure must not trap the user here.
            if matches!(self.overlay, Some(Overlay::Conflict { .. })) {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
        }
    }

    fn keep_mine(&mut self) {
        let View::Request(view) = &mut self.view else { return };
        match self.service.store.save(&view.id, &view.definition, None) {
            Ok(Saved::Written(version)) => view.version = version,
            Ok(Saved::Conflict { .. }) => {}
            Err(error) => self.notify(error, true),
        }
    }

    fn use_disk(&mut self, disk: RequestDefinition, disk_version: String) {
        if let View::Request(view) = &mut self.view {
            view.definition = disk;
            view.version = disk_version;
        }
        self.reload();
    }

    /// Reads the files again, because they may have been edited elsewhere while the window was in the background.
    fn returned(&mut self) {
        if self.save_at.is_some() || self.overlay.is_some() {
            return;
        }
        self.reload();
        match &mut self.view {
            View::Request(view) => {
                let id = view.id.clone();
                if !self.tree.requests.iter().any(|r| r.id == id) {
                    self.view = View::Home;
                    return;
                }
                if let Ok((definition, version)) = self.service.store.read(&id)
                    && version != view.version
                {
                    view.definition = definition;
                    view.version = version;
                    self.notify("This request changed on disk, so it was read again.", false);
                }
            }
            View::Folder(id, settings) => match self.service.store.read_folder(id) {
                Ok(read) if self.tree.folders.contains(id) || id.is_empty() => *settings = read,
                _ => self.view = View::Home,
            },
            _ => {}
        }
    }

    // Moving between views

    fn open(&mut self, id: &str) {
        let read = self.service.store.read(id);
        if let Some((definition, version)) = self.told(read) {
            self.view = View::Request(Box::new(RequestView::new(id, definition, version)));
            let key = self.service.key();
            self.change(|s| drop(s.last_request.insert(key, id.into())));
        }
    }

    fn go_to(&mut self, id: &str) {
        let already = matches!(&self.view, View::Request(view) if view.id == id);
        if !already && self.flush() {
            self.open(id);
        }
    }

    fn open_folder(&mut self, id: &str) {
        if self.flush() {
            let read = self.service.store.read_folder(id);
            if let Some(settings) = self.told(read) {
                self.view = View::Folder(id.into(), settings);
            }
        }
    }

    fn show_environments(&mut self) {
        if self.flush() {
            self.view = View::Environments(EnvironmentsDraft::default());
        }
    }

    fn show_settings(&mut self) {
        if self.flush() {
            self.view = View::Settings(SettingsDraft::new(&self.service.settings.current));
        }
    }

    fn show_history(&mut self) {
        if self.flush() && !matches!(self.view, View::History(_)) {
            self.view = View::History(Box::default());
            self.read_history();
        }
    }

    fn open_workspace(&mut self, folder: Option<&str>) {
        if self.flush() {
            let opened = self.service.open_workspace(folder);
            if self.told(opened).is_some() {
                self.enter();
            }
        }
    }

    fn pick_workspace(&mut self) {
        if let Some(folder) = (self.host.pick_folder)() {
            self.open_workspace(Some(&folder.display().to_string()));
        }
    }

    // Changing the collection

    fn create(&mut self, folder: &str, definition: RequestDefinition) {
        if !self.flush() {
            return;
        }
        let is_blank = definition.url.is_empty();
        let unused = self.tree.requests.iter().find(|r| is_blank && r.folder == folder && r.url.is_empty() && r.name.is_empty());
        let id = match unused {
            Some(row) => Ok(row.id.clone()),
            None => self.service.store.create(folder, &definition),
        };
        if let Some(id) = self.told(id) {
            self.reload();
            self.open(&id);
            self.focus_url = is_blank;
        }
    }

    /// Follows requests and folders to their new ids after a move.
    fn moved(&mut self, from: &str, to: &str) {
        let renamed = |id: &str| within(id, from).then(|| format!("{to}{}", &id[from.len()..]));
        self.panels = self.panels.drain().map(|(id, panel)| (renamed(&id).unwrap_or(id), panel)).collect();
        for pending in &mut self.pending {
            if let Target::Request(id) = &mut pending.target
                && let Some(next) = renamed(id)
            {
                *id = next;
            }
        }
        self.reload();
        match &mut self.view {
            View::Request(view) => {
                if let Some(next) = renamed(&view.id) {
                    let tab = view.tab;
                    self.open(&next);
                    if let View::Request(view) = &mut self.view {
                        view.tab = tab;
                    }
                }
            }
            View::Folder(id, _) => {
                if let Some(next) = renamed(id) {
                    *id = next;
                }
            }
            _ => {}
        }
    }

    fn relocate(&mut self, id: &str, folder: &str, name: &str) {
        if self.flush() {
            let next = self.service.store.relocate(id, folder, name);
            if let Some(next) = self.told(next) {
                self.moved(id, &next);
            }
        }
    }

    fn rename_folder(&mut self, id: &str, name: &str) {
        if self.flush() {
            let next = self.service.store.rename_folder(id, name);
            if let Some(next) = self.told(next) {
                self.moved(id, &next);
            }
        }
    }

    fn duplicate(&mut self, row: &RequestRow) {
        if self.flush() {
            let read = self.service.store.read(&row.id);
            if let Some((mut definition, _)) = self.told(read) {
                if !definition.name.is_empty() {
                    definition.name += " copy";
                }
                self.create(&row.folder, definition);
            }
        }
    }

    /// Moves a request or folder to the Recycle Bin and leaves its view if it was open.
    fn remove(&mut self, id: &str) {
        let open = match &self.view {
            View::Request(view) => within(&view.id, id),
            View::Folder(folder, _) => within(folder, id),
            _ => false,
        };
        if !open && !self.flush() {
            return;
        }
        let removed = self.service.store.remove(id);
        if self.told(removed).is_some() {
            if open {
                self.save_at = None;
                self.view = View::Home;
            }
            self.panels.retain(|other, _| !within(other, id));
            self.reload();
            self.notify("Moved to the Recycle Bin", false);
        }
    }

    fn ask_delete_folder(&mut self, id: String) {
        let count = self.tree.requests.iter().filter(|r| within(&r.folder, &id)).count();
        let noun = if count == 1 { "request" } else { "requests" };
        let text = format!("The folder and its {count} {noun} go to the Recycle Bin.");
        self.overlay = Some(Overlay::confirm(&format!("Delete {}?", leaf(&id)), &text, "Delete folder", move |app| app.remove(&id)));
    }

    fn ask_new_folder(&mut self, parent: String) {
        self.overlay = Some(Overlay::place("New folder", "Create", String::new(), None, move |app, name, _| {
            if !app.flush() {
                return;
            }
            let created = app.service.store.create_folder(&parent, &name);
            if app.told(created).is_some() {
                app.reload();
            }
        }));
    }

    fn activate(&mut self, id: &str) {
        let key = self.service.key();
        self.change(|s| drop(s.active_environment.insert(key, id.into())));
    }

    /// Adds or removes environments. This is saved at once, because it gives them their ids.
    fn commit_environments(&mut self, change: impl FnOnce(&mut Environments)) {
        let mut next = self.environments.clone();
        change(&mut next);
        let saved = self.service.store.save_environments(&next);
        let Some(saved) = self.told(saved) else { return };
        self.save_at = None;
        let added = saved.list.iter().find(|e| self.environments.find(&e.id).is_none()).map(|e| e.id.clone());
        self.environments = saved;
        if let Some(id) = added.filter(|_| self.active().is_empty()) {
            self.activate(&id);
        }
    }

    // cURL, OpenAPI and files

    fn paste_curl(&mut self, text: &str) {
        let parsed = curl::parse(text);
        let Some((definition, warnings)) = self.told(parsed) else { return };
        if let View::Request(view) = &mut self.view {
            let name = std::mem::take(&mut view.definition.name);
            let tab = if definition.body == Body::None { view.tab } else { request::Tab::Body };
            view.definition = RequestDefinition { name, ..definition };
            view.tab = tab;
            self.touched();
        } else {
            self.create("", definition);
        }
        if !warnings.is_empty() {
            self.notify(format!("Not converted: {}", warnings.join(", ")), false);
        }
    }

    fn copy(&mut self, text: String, notice: &str) {
        self.ctx.copy_text(text);
        self.notify(notice, false);
    }

    fn copy_curl(&mut self, id: &str) {
        if !self.flush() {
            return;
        }
        let read = self.service.store.read(id);
        let Some((definition, _)) = self.told(read) else { return };
        let made = self.service.curl(Some(id), &definition, &self.active());
        if let Some((command, missing)) = self.told(made) {
            let notice = if missing.is_empty() { "Copied as cURL".into() } else { format!("Copied. {} had no value.", missing.join(", ")) };
            self.copy(command, &notice);
        }
    }

    fn plan_openapi(&mut self) {
        self.overlay = Some(Overlay::import());
        let Some(file) = (self.host.pick_file)() else { return };
        let plan = fs::read_to_string(&file).map_err(at(&file)).and_then(|text| openapi::plan(&text));
        if let Some(plan) = self.told(plan) {
            self.overlay = Some(Overlay::Import { text: String::new(), plan: Some(plan) });
        }
    }

    fn apply_import(&mut self, plan: &ImportPlan) {
        if !self.flush() {
            return;
        }
        let applied = self.service.apply_import(plan);
        if self.told(applied).is_some() {
            self.notify(format!("Imported {} requests", plan.requests.len()), false);
        }
        self.reload();
    }

    fn pick_ca(&mut self) -> bool {
        let file = (self.host.pick_file)();
        if let Some(file) = &file {
            self.change(|s| s.ca_file = file.display().to_string());
        }
        file.is_some()
    }

    fn pick_body_file(&mut self) {
        if let Some(file) = (self.host.pick_file)()
            && let View::Request(view) = &mut self.view
        {
            view.definition.body = Body::File { path: file.display().to_string() };
            self.touched();
        }
    }

    fn pick_field_file(&mut self, index: usize) {
        if let Some(file) = (self.host.pick_file)()
            && let View::Request(view) = &mut self.view
            && let Body::Multipart { fields } = &mut view.definition.body
        {
            if index >= fields.len() {
                fields.push(Default::default());
            }
            if let Some(field) = fields.get_mut(index) {
                field.file = true;
                field.value = file.display().to_string();
            }
            self.touched();
        }
    }

    fn save_body(&mut self, id: i64) {
        let Some(file) = (self.host.save_file)("response") else { return };
        let copied = fs::copy(self.service.history.body_file(id), &file).map_err(at(&file));
        if self.told(copied).is_some() {
            self.notify(format!("Saved to {}", file.display()), false);
        }
    }

    // Sending

    fn start(&mut self, target: Target, job: impl FnOnce(&Service, Cancel) -> Job) {
        let cancel = Cancel::default();
        let job = job(&self.service, cancel.clone());
        self.next_token += 1;
        let token = self.next_token;
        self.pending.push(Pending { token, target, since: Instant::now(), cancel });
        let (done, ctx) = (self.done.0.clone(), self.ctx.clone());
        thread::spawn(move || {
            let panel = catch_unwind(AssertUnwindSafe(|| Panel::new(job()))).unwrap_or_else(|_| {
                Panel::new(Outcome::Failure(Failure {
                    history_id: None,
                    at: 0,
                    stage: Stage::Prepare,
                    code: "INTERNAL".into(),
                    message: "Tern failed while sending this request. This is a bug in Tern.".into(),
                    host: String::new(),
                    missing: vec![],
                    sent: None,
                }))
            });
            let _ = done.send((token, panel));
            ctx.request_repaint();
        });
    }

    fn send(&mut self, confirmed: bool) {
        let View::Request(view) = &self.view else { return };
        let target = Target::Request(view.id.clone());
        if view.definition.url.trim().is_empty() || self.pending.iter().any(|p| p.target == target) {
            return;
        }
        let active = self.active();
        let method = view.definition.method.clone();
        if let Some(environment) = self.environments.find(&active).filter(|e| e.protected)
            && !confirmed
            && !SAFE_METHODS.contains(&method.as_str())
        {
            let name = &environment.name;
            let text = format!("{name} is protected, and this {method} may change something there.");
            self.overlay = Some(Overlay::confirm(&format!("Send to {name}?"), &text, &format!("Send {method}"), |app| app.send(true)));
            return;
        }
        if !self.flush() {
            return;
        }
        if let View::Request(view) = &self.view {
            let (id, definition) = (view.id.clone(), view.definition.clone());
            self.start(target, move |service, cancel| service.sending(Some(&id), &definition, &active, cancel));
        }
    }

    fn cancel(&mut self) {
        if let View::Request(view) = &self.view {
            for pending in self.pending.iter().filter(|p| matches!(&p.target, Target::Request(id) if *id == view.id)) {
                pending.cancel.cancel();
            }
        }
    }

    fn resend(&mut self) {
        let View::History(view) = &self.view else { return self.send(true) };
        let Some(entry) = &view.entry else { return };
        let (id, definition, active) = (entry.request_id.clone(), entry.definition.clone(), self.active());
        self.start(Target::Entry(entry.id), move |service, cancel| service.sending(id.as_deref(), &definition, &active, cancel));
    }

    fn arrived(&mut self) {
        while let Ok((token, mut panel)) = self.done.1.try_recv() {
            // A request that belonged to a workspace since closed is no longer waited for.
            let Some(index) = self.pending.iter().position(|p| p.token == token) else { continue };
            let pending = self.pending.swap_remove(index);
            if matches!(&panel.outcome, Outcome::Failure(f) if f.code == "CANCELLED") {
                continue;
            }
            match pending.target {
                Target::Request(id) => {
                    if let Some(old) = self.panels.get(&id) {
                        panel.keep_view_of(old);
                    }
                    self.panels.insert(id, panel);
                }
                Target::Entry(id) => {
                    if let View::History(view) = &mut self.view
                        && let Some(entry) = view.entry.as_mut().filter(|e| e.id == id)
                    {
                        entry.id = panel.outcome.history_id().unwrap_or(id);
                        panel.keep_view_of(&entry.panel);
                        entry.panel = panel;
                    }
                }
            }
            self.read_history();
        }
    }

    // History

    fn read_history(&mut self) {
        let View::History(view) = &mut self.view else { return };
        match self.service.history.list(&view.search) {
            Ok(rows) => view.rows = Some(rows),
            Err(error) => self.notify(error, true),
        }
    }

    fn open_entry(&mut self, id: i64) {
        let read = self.service.history_entry(id);
        let Some(Some(found)) = self.told(read) else { return };
        if let View::History(view) = &mut self.view {
            let mut panel = Panel::new(found.outcome);
            if let Some(old) = &view.entry {
                panel.keep_view_of(&old.panel);
            }
            view.entry = Some(OpenEntry { id, definition: found.definition, request_id: found.request_id, panel });
        }
    }

    fn clear_history(&mut self) {
        let cleared = self.service.history.clear();
        self.told(cleared);
        if let View::History(view) = &mut self.view {
            view.entry = None;
        }
        self.read_history();
    }

    fn commands(&self) -> Vec<(String, String, Action)> {
        let mut all: Vec<(String, String, Action)> = vec![];
        for row in &self.tree.requests {
            let id = row.id.clone();
            let hint = format!("{} {}", row.method, row.folder.replace('/', " / "));
            all.push((row.label(), hint, Box::new(move |app| app.go_to(&id))));
        }
        let mut add = |title: &str, hint: &str, run: Action| all.push((title.into(), hint.into(), run));
        add("New request", "Ctrl+N", Box::new(|app| app.create("", RequestDefinition::default())));
        add("New folder", "", Box::new(|app| app.ask_new_folder(String::new())));
        add("Import cURL or OpenAPI", "", Box::new(|app| app.overlay = Some(Overlay::import())));
        if let View::Request(view) = &self.view {
            let id = view.id.clone();
            add("Copy this request as cURL", "", Box::new(move |app| app.copy_curl(&id)));
        }
        add("Variables and environments", "Ctrl+E", Box::new(Self::show_environments));
        add("History", "Ctrl+H", Box::new(Self::show_history));
        add("Settings", "Ctrl+,", Box::new(Self::show_settings));
        add("Use no environment", "Environment", Box::new(|app| app.activate("")));
        for environment in &self.environments.list {
            let id = environment.id.clone();
            add(&format!("Use {}", environment.name), "Environment", Box::new(move |app| app.activate(&id)));
        }
        add("Open or create a workspace", "", Box::new(Self::pick_workspace));
        if self.service.settings.current.workspace.is_some() {
            add("Go to My requests", "Built-in collection", Box::new(|app| app.open_workspace(None)));
        }
        all
    }

    // Drawing

    fn shortcuts(&mut self, ctx: &Context) {
        if self.overlay.is_some() || Popup::is_any_open(ctx) {
            return;
        }
        let pressed = |key| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, key));
        if pressed(Key::Enter) {
            self.send(false);
        } else if pressed(Key::N) {
            self.create("", RequestDefinition::default());
        } else if pressed(Key::K) {
            self.overlay = Some(Overlay::palette());
        } else if pressed(Key::L) {
            self.focus_url = true;
        } else if pressed(Key::E) {
            self.show_environments();
        } else if pressed(Key::H) {
            self.show_history();
        } else if pressed(Key::Comma) {
            self.show_settings();
        } else if pressed(Key::F) {
            match &mut self.view {
                View::Request(view) => self.panels.get_mut(&view.id).into_iter().for_each(Panel::open_find),
                View::History(view) => view.entry.iter_mut().for_each(|entry| entry.panel.open_find()),
                _ => {}
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.cancel();
        }
        // With no request open, pasting a URL or a cURL command starts one.
        if matches!(self.view, View::Home) && ctx.memory(|m| m.focused().is_none()) {
            let pasted =
                ctx.input(|i| i.events.iter().find_map(|e| if let Event::Paste(text) = e { Some(text.trim().to_owned()) } else { None }));
            let Some(text) = pasted else { return };
            if curl::looks_like(&text) {
                self.paste_curl(&text);
            } else if !text.contains(char::is_whitespace) && text.trim_matches(['.', ':', '/']).contains(['.', ':', '/']) {
                self.create("", RequestDefinition { url: text, ..Default::default() });
            }
        }
    }

    fn header(&mut self, ui: &mut Ui, acts: &mut Acts) {
        let look = look(ui);
        let frame = Frame::new().fill(look.cap).inner_margin(Margin::symmetric(12, 8));
        SidePanel::top("header").frame(frame).show_separator_line(false).show(ui, |ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
                state.weak_bg_fill = theme::CAP_HOVER;
                state.bg_stroke = Stroke::NONE;
            }
            widgets.active.bg_stroke = Stroke::new(2.0, Color32::WHITE);
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                ui.label(RichText::new("Tern").font(theme::strong(18.0)).color(Color32::WHITE));
                self.workspace_menu(ui, acts);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.environment_menu(ui, acts);
                    if pages::header_button(ui, "Settings", "Ctrl+,", matches!(self.view, View::Settings(_))) {
                        acts.run(Self::show_settings);
                    }
                    if pages::header_button(ui, "Variables", "Ctrl+E", matches!(self.view, View::Environments(_))) {
                        acts.run(Self::show_environments);
                    }
                    if pages::header_button(ui, "History", "Ctrl+H", matches!(self.view, View::History(_))) {
                        acts.run(Self::show_history);
                    }
                    if pages::header_button(ui, "Go to…", "Ctrl+K", false) {
                        acts.run(|app| app.overlay = Some(Overlay::palette()));
                    }
                });
            });
        });
    }

    fn workspace_menu(&self, ui: &mut Ui, acts: &mut Acts) {
        let name = self.service.name();
        let label = RichText::new(format!("{name}     ")).color(Color32::WHITE);
        let button = ui.scope(|ui| {
            ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            ui.button(label)
        });
        let response = button.inner.accessible_name(name);
        widgets::arrow(ui, response.rect.right_center() - vec2(16.0, 0.0), true, Color32::WHITE);
        Popup::menu(&response).show(|ui| {
            // The header's own colours must not reach the menu.
            ui.reset_style();
            if menu_item(ui, "My requests", self.service.settings.current.workspace.is_none(), false) {
                acts.run(|app| app.open_workspace(None));
            }
            for folder in &self.service.settings.current.recent_workspaces {
                let selected = self.service.settings.current.workspace.as_ref() == Some(folder);
                if menu_item(ui, folder, selected, false) {
                    let folder = folder.clone();
                    acts.run(move |app| app.open_workspace(Some(&folder)));
                }
            }
            if menu_item(ui, "Open or create a workspace…", false, false) {
                acts.run(Self::pick_workspace);
            }
        });
    }

    fn environment_menu(&self, ui: &mut Ui, acts: &mut Acts) {
        let active = self.active();
        let current = self.environments.find(&active);
        let guarded = current.is_some_and(|e| e.protected);
        let title = |name: &str, protected: bool| if protected { format!("{name} (protected)") } else { name.to_owned() };
        let words = current.map_or("No environment".into(), |e| title(&e.name, e.protected));
        let (fill, ink) = if guarded { (theme::ALARM, Color32::WHITE) } else { (Color32::WHITE, theme::of(false).ink) };
        ui.scope(|ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
                state.weak_bg_fill = fill;
                state.fg_stroke.color = ink;
            }
            let shown = egui::ComboBox::from_id_salt("environment").width(170.0).truncate().selected_text(RichText::new(&words).color(ink));
            let shown = shown.show_ui(ui, |ui| {
                ui.reset_style();
                if menu_item(ui, "No environment", active.is_empty(), false) {
                    acts.run(|app| app.activate(""));
                }
                for environment in &self.environments.list {
                    if menu_item(ui, &title(&environment.name, environment.protected), environment.id == active, false) {
                        let id = environment.id.clone();
                        acts.run(move |app| app.activate(&id));
                    }
                }
            });
            shown.response.accessible_name("Environment");
        });
    }

    fn request_page(&mut self, ui: &mut Ui, acts: &mut Acts) {
        let active = self.active();
        let View::Request(view) = &mut self.view else { return };
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(4.0);
        let mut changed = request::title(ui, view);
        let whole = ui.available_rect_before_wrap();
        let wide = ui.ctx().content_rect().width() >= 1080.0;
        let (left, right) =
            if wide { whole.split_left_right_at_fraction(self.split.clamp(0.25, 0.75)) } else { whole.split_top_bottom_at_fraction(0.5) };
        let since = self.pending.iter().find(|p| matches!(&p.target, Target::Request(id) if *id == view.id)).map(|p| p.since);
        let id = view.id.clone();
        let editor =
            Editor { view, environments: &self.environments, active: &active, sending: since.is_some(), focus_url: &mut self.focus_url };
        changed |= pane(ui, "request pane", left, |ui| editor.show(ui, acts));
        pane(ui, "response pane", right, |ui| {
            if let Some(since) = since {
                response::waiting(ui, since);
            } else if let Some(panel) = self.panels.get_mut(&id) {
                ui.push_id(&id, |ui| panel.show(ui, &self.service.settings.current, |app| app.send(true), acts));
            } else {
                widgets::empty(ui, "No response yet", "Press Ctrl+Enter to send.");
            }
        });
        let look = look(ui);
        if wide {
            let bar = ui.interact(
                Rect::from_x_y_ranges(right.left() - 5.0..=right.left() + 5.0, whole.y_range()),
                Id::unique("splitter"),
                Sense::click_and_drag(),
            );
            let bar = bar.on_hover_cursor(CursorIcon::ResizeHorizontal);
            if let Some(pointer) = bar.interact_pointer_pos().filter(|_| bar.dragged()) {
                self.split = ((pointer.x - whole.left()) / whole.width()).clamp(0.25, 0.75);
            }
            if bar.double_clicked() {
                self.split = 0.5;
            }
            if bar.drag_stopped() || bar.double_clicked() {
                acts.run(|app| {
                    let split = app.split;
                    app.change(|s| s.split = split);
                });
            }
            let active = bar.hovered() || bar.dragged();
            let stroke = if active { Stroke::new(3.0, look.bill) } else { Stroke::new(1.0, look.line) };
            ui.painter().vline(right.left(), whole.y_range(), stroke);
        } else {
            ui.painter().hline(whole.x_range(), right.top(), Stroke::new(1.0, look.line));
        }
        if changed {
            self.touched();
        }
    }

    fn toast(&mut self, ctx: &Context) {
        let Some(notice) = &self.notice else { return };
        let Some(left) = notice.until.checked_duration_since(Instant::now()) else {
            self.notice = None;
            return;
        };
        ctx.request_repaint_after(left);
        let fill = if notice.bad { theme::ALARM } else { theme::of(ctx.global_style().visuals.dark_mode).cap };
        let mut dismissed = false;
        Area::new(Id::unique("toast")).order(Order::Tooltip).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -18.0)).show(ctx, |ui| {
            let frame = Frame::new().fill(fill).corner_radius(8).inner_margin(Margin::symmetric(16, 9)).shadow(ui.visuals().popup_shadow);
            frame.show(ui, |ui| {
                ui.set_max_width(ctx.content_rect().width() * 0.8);
                ui.horizontal(|ui| {
                    ui.add(Label::new(RichText::new(&notice.text).color(Color32::WHITE)).wrap());
                    if notice.bad {
                        dismissed = icon_button(ui, Icon::Cross, "Dismiss", true, true).clicked();
                    }
                });
            });
        });
        if dismissed {
            self.notice = None;
        }
    }
}

impl eframe::App for App {
    /// Windows asks for no drawing while the screen is locked or the window is covered, and then only this runs.
    /// Anything that must happen without drawing belongs here.
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.arrived();
        self.keep_safe(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.events.contains(&Event::WindowFocused(true))) {
            self.returned();
        }
        self.shortcuts(&ctx);

        let mut acts = Acts::default();
        self.header(ui, &mut acts);
        let width = if ctx.content_rect().width() >= 1080.0 { 270.0 } else { 240.0 };
        let frame = Frame::new().fill(look(ui).wing).inner_margin(Margin::symmetric(8, 10));
        SidePanel::left("sidebar").frame(frame).resizable(false).exact_size(width).show_separator_line(false).show(ui, |ui| {
            sidebar::Sidebar {
                tree: &self.tree,
                selected: if let View::Request(view) = &self.view { Some(&view.id) } else { None },
                busy: self
                    .pending
                    .iter()
                    .filter_map(|p| if let Target::Request(id) = &p.target { Some(id.as_str()) } else { None })
                    .collect(),
                closed: &self.service.settings.current.closed_folders,
                filter: &mut self.filter,
            }
            .show(ui, &mut acts);
        });
        CentralPanel::no_frame().show(ui, |ui| {
            ui.painter().rect_filled(ui.max_rect(), 0.0, look(ui).bg);
            let active = self.active();
            let settings = &self.service.settings.current;
            let changed = match &mut self.view {
                View::Request(_) => {
                    self.request_page(ui, &mut acts);
                    false
                }
                View::Home => {
                    pages::home(ui, &mut acts);
                    false
                }
                View::Folder(id, value) => pages::folder(ui, id, value),
                View::Environments(draft) => pages::environments(ui, draft, &mut self.environments, &active, &mut acts),
                View::History(view) => {
                    let id = view.entry.as_ref().map(|e| e.id);
                    let resending = self.pending.iter().find(|p| matches!(p.target, Target::Entry(e) if Some(e) == id)).map(|p| p.since);
                    let exists = |id: &str| self.tree.requests.iter().any(|r| r.id == id);
                    pages::history(ui, view, exists, resending, settings, &mut acts);
                    false
                }
                View::Settings(draft) => {
                    pages::settings(ui, draft, settings, &mut acts);
                    false
                }
            };
            if changed {
                self.touched();
            }
        });
        self.show_overlay(&ctx);
        self.toast(&ctx);
        if !acts.0.is_empty() {
            for act in acts.0 {
                act(self);
            }
            ctx.request_repaint();
        }
        self.keep_safe(&ctx);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.flush();
        for pending in &self.pending {
            pending.cancel.cancel();
        }
    }
}
