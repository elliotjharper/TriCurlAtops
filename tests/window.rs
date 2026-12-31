//! Drives the real interface without a window, by the names that a screen reader would use.
mod common;

use std::{
    cell::RefCell,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

use common::{Request, listen, read_request, reply, serve_tls};
use eframe::egui::{
    Event, Key, Modifiers, OutputCommand, RawInput, Role, Theme, ViewportCommand, ViewportEvent, ViewportId, os::OperatingSystem,
};
use egui_kittest::{
    Harness,
    kittest::{By, NodeT, Queryable},
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tricurlatops::{
    service::Service,
    ui::{App, Host},
};

fn answer(request: &Request) -> Vec<u8> {
    match request.target.as_str() {
        "/hang" => {
            thread::sleep(Duration::from_secs(20));
            vec![]
        }
        "/big" => {
            let items: Vec<Value> = (0..100_000).map(|i| json!({ "id": i, "name": format!("item {i}") })).collect();
            reply("200 OK", &[], Value::from(items).to_string().as_bytes())
        }
        "/text" => reply("200 OK", &[("Content-Type", "text/plain")], b"secure text"),
        "/image" => {
            let mut png = std::io::Cursor::new(vec![]);
            image::RgbImage::from_pixel(60, 40, image::Rgb([179, 38, 15])).write_to(&mut png, image::ImageFormat::Png).unwrap();
            reply("200 OK", &[("Content-Type", "image/png")], png.get_ref())
        }
        target => {
            let body = String::from_utf8_lossy(&request.body);
            let echo = json!({ "method": request.method, "url": target, "auth": request.header("authorization"), "body": body });
            reply("200 OK", &[("Content-Type", "application/json")], echo.to_string().as_bytes())
        }
    }
}

fn handle(stream: &mut (impl Read + Write + ?Sized)) {
    if let Some(request) = read_request(&mut &mut *stream) {
        let _ = stream.write_all(&answer(&request));
        let _ = stream.flush();
    }
}

struct TriCurlAtops {
    dir: TempDir,
    server: String,
    /// What the next file or folder dialog answers.
    dialog: Rc<RefCell<Option<PathBuf>>>,
    clipboard: Rc<RefCell<Option<String>>>,
    window: Harness<'static, App>,
}

fn open(data: &Path, dialog: &Rc<RefCell<Option<PathBuf>>>, clipboard: &Rc<RefCell<Option<String>>>) -> Harness<'static, App> {
    let remove = |path: &Path| if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }.map_err(|e| e.to_string());
    let service = Service::open(data, Rc::new(remove)).unwrap();
    let (a, b, c) = (dialog.clone(), dialog.clone(), dialog.clone());
    let copied = clipboard.clone();
    let host = Host {
        clipboard: Box::new(move || copied.borrow().clone()),
        pick_file: Box::new(move || a.borrow().clone()),
        pick_folder: Box::new(move || b.borrow().clone()),
        save_file: Box::new(move |_| c.borrow().clone()),
    };
    let builder = Harness::builder().with_size([1280.0, 800.0]).with_os(OperatingSystem::Windows).with_theme(Theme::Light);
    let builder = if wants_shots() { builder.wgpu() } else { builder };
    builder.build_eframe(|cc| App::new(&cc.egui_ctx, service, host))
}

/// Pictures are taken only on request, because opening several graphics devices at once crashes some drivers.
fn wants_shots() -> bool {
    std::env::var_os("TRICURLATOPS_SHOTS").is_some()
}

impl TriCurlAtops {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let dialog = Rc::default();
        let clipboard = Rc::default();
        fs::create_dir(dir.path().join("data")).unwrap();
        fs::write(dir.path().join("data/settings.json"), r#"{"theme":"light"}"#).unwrap();
        let window = open(&dir.path().join("data"), &dialog, &clipboard);
        let server = listen(|mut stream| handle(&mut stream)).to_string();
        let mut app = Self { dir, server, dialog, clipboard, window };
        app.settle();
        app
    }

    /// Closes the app and opens it again with the same data.
    fn restart(&mut self) {
        eframe::App::on_exit(self.window.state_mut(), None);
        self.window = open(&self.data(""), &self.dialog, &self.clipboard);
        self.settle();
    }

    /// Does what eframe does when nothing is being drawn. Returns whether the app refused to close.
    fn hidden(&mut self, close: bool) -> bool {
        let ctx = self.window.ctx.clone();
        let mut input = RawInput::default();
        if close {
            input.viewports.entry(ViewportId::ROOT).or_default().events.push(ViewportEvent::Close);
        }
        let app = self.window.state_mut();
        let output = ctx.run_logic(&input, |ctx| eframe::App::logic(app, ctx, &mut eframe::Frame::_new_kittest()));
        output.viewport_commands.get(&ViewportId::ROOT).is_some_and(|c| c.contains(&ViewportCommand::CancelClose))
    }

    fn data(&self, path: &str) -> PathBuf {
        self.dir.path().join("data").join(path)
    }
    fn settle(&mut self) {
        self.window.run_steps(4);
    }
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < Duration::from_secs(8), "waited too long for: {what}");
            self.window.step();
            thread::sleep(Duration::from_millis(5));
        }
        self.settle();
    }
    fn has(&self, words: &str) -> bool {
        self.window.query_all(By::new().label_contains(words)).next().is_some()
    }
    fn sees(&mut self, words: &str) {
        self.until(words, |t| t.has(words));
    }
    /// The viewer reports its rows on screen, so a long line has a break wherever it wraps.
    fn body_has(&mut self, words: &str) {
        self.until(words, |t| {
            let body = t.window.query_by_label("Response body");
            body.and_then(|b| b.value()).is_some_and(|text| text.replace('\n', "").contains(words))
        });
    }
    fn click(&mut self, name: &str) {
        self.until(name, |t| t.window.query_all_by_label(name).next().is_some());
        self.window.query_all_by_label(name).last().unwrap().click();
        self.settle();
    }
    fn field(&self, name: &str) -> String {
        self.window.get_by(|n| n.is_text_input() && n.label().is_some_and(|l| l == name)).value().unwrap_or_default()
    }
    fn fill(&mut self, name: &str, text: &str) {
        self.window.get_by(|n| n.is_text_input() && n.label().is_some_and(|l| l == name)).click();
        self.settle();
        self.key(Modifiers::COMMAND, Key::A);
        if text.is_empty() {
            self.key(Modifiers::NONE, Key::Delete);
        }
        self.type_text(text);
    }
    fn type_text(&mut self, text: &str) {
        self.window.event(Event::Text(text.into()));
        self.settle();
    }
    fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.window.key_press_modifiers(modifiers, key);
        self.settle();
    }
    fn ctrl(&mut self, key: Key) {
        self.key(Modifiers::COMMAND, key);
    }
    fn paste(&mut self, text: &str) {
        self.window.event(Event::Paste(text.into()));
        self.settle();
    }
    fn choose(&mut self, list: &str, option: &str) {
        self.window.get_by(|n| n.role() == Role::ComboBox && n.label().is_some_and(|l| l == list)).click();
        self.settle();
        self.click(option);
    }
    fn new_request(&mut self, url: &str) {
        self.ctrl(Key::N);
        self.type_text(url);
    }
    fn send(&mut self) {
        self.ctrl(Key::Enter);
    }
    fn shot(&mut self, name: &str) {
        self.window.run_steps(12);
        if !wants_shots() {
            return;
        }
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("shots");
        fs::create_dir_all(&folder).unwrap();
        self.window.render().unwrap().save(folder.join(format!("{name}.png"))).unwrap();
    }
}

#[test]
fn sends_a_first_request_with_no_setup_and_remembers_it() {
    let mut t = TriCurlAtops::start();
    t.sees("Send a request");
    t.shot("home");
    let server = t.server.clone();
    t.new_request(&format!("{server}/v1/items?a=1"));
    assert!(!t.has("Sends to"), "the address is only in the URL field");
    t.fill("Parameter 2 name", "q");
    t.fill("Parameter 2 value", "x & y");
    assert_eq!(t.field("URL"), format!("{server}/v1/items?a=1&q=x%20%26%20y"));
    t.send();
    t.sees("200 OK");
    t.body_has("/v1/items?a=1&q=x%20%26%20y");
    t.shot("request");
    let bottom = |name: &str| t.window.query_all_by_label(name).map(|n| n.rect().bottom()).reduce(f32::min).unwrap();
    assert_eq!(bottom("Response"), bottom("Params"), "the lines under both sides meet");
    for tab in ["Timing", "Sent", "Headers"] {
        t.click(tab);
        t.shot(&format!("response-{}", tab.to_lowercase()));
    }
    t.click("Use Parameter 1");
    assert_eq!(t.field("URL"), format!("{server}/v1/items?q=x%20%26%20y"));
    assert_eq!((t.field("Parameter 1 name"), t.field("Parameter 2 name")), ("a".into(), "q".into()));
    t.shot("unticked");
    // Closing straight after typing must not lose the last edit.
    t.fill("Request name", "List items");
    t.restart();
    assert!(t.window.query_by_label("URL").is_none(), "only the user opens a request");
    t.click("List items");
    assert_eq!(t.field("Request name"), "List items");
    assert_eq!((t.field("Parameter 1 name"), t.field("Parameter 2 name")), ("a".into(), "q".into()));
    let file = fs::read_to_string(t.data("collection/requests/request.yaml")).unwrap();
    assert!(file.contains("name: List items"), "{file}");
}

#[test]
fn fills_variables_and_guards_a_protected_environment() {
    let mut t = TriCurlAtops::start();
    t.new_request("{{base}}/v1/{{who}}");
    t.sees("base, who have no value.");
    t.send();
    t.sees("A variable has no value");
    t.shot("missing");
    t.click("Set variables");
    let server = t.server.clone();
    for (name, value) in [("base", server.as_str()), ("who", "shared")] {
        t.fill("New variable name", name);
        t.key(Modifiers::NONE, Key::Enter);
        t.fill(&format!("{name}, shared"), value);
    }
    t.fill("New environment name", "Production");
    t.key(Modifiers::NONE, Key::Enter);
    t.fill("who, Production", "live");
    t.click("Protected");
    t.shot("environments");
    t.click("Back to Requests/History");
    t.click("/v1/{{who}}");
    t.choose("Method", "POST");
    t.click("Send");
    t.sees("Send to Production?");
    t.shot("protected");
    t.click("Send POST");
    t.body_has("\"/v1/live\"");
    t.choose("Environment", "No environment");
    t.send();
    t.body_has("\"/v1/shared\"");
    let saved = fs::read_to_string(t.data("collection/environments/production.yaml")).unwrap();
    assert_eq!(saved, "name: Production\nprotected: true\nvariables:\n  who: live\n");
}

#[test]
fn tidies_a_pasted_bearer_token() {
    let mut t = TriCurlAtops::start();
    let server = t.server.clone();
    t.new_request(&format!("{server}/x"));
    t.click("Auth");
    t.choose("Auth type", "Bearer token");
    t.fill("Token", "old");
    t.shot("token");
    t.key(Modifiers::COMMAND, Key::A);
    t.paste("bearer first");
    assert_eq!(t.field("Token"), "first");

    t.window.get_by_label("Paste").click();
    let asked = (0..6).any(|_| {
        t.window.step();
        t.window.output().viewport_output[&ViewportId::ROOT].commands.contains(&ViewportCommand::RequestPaste)
    });
    assert!(asked, "the button did not ask for the clipboard");
    t.paste("Bearer second");
    assert_eq!(t.field("Token"), "second");
    t.send();
    t.body_has("\"Bearer second\"");

    t.fill("URL", "Bearer stays");
    t.ctrl(Key::A);
    t.paste("Bearer stays here");
    assert_eq!(t.field("URL"), "Bearer stays here");
}

#[test]
fn keeps_edits_safe_while_nothing_is_drawn() {
    let mut t = TriCurlAtops::start();
    t.new_request("one.test");
    let file = t.data("collection/requests/request.yaml");
    let disk = || fs::read_to_string(&file).unwrap();
    t.until("the first save", |_| disk().contains("one.test"));

    t.fill("URL", "two.test");
    let start = Instant::now();
    while !disk().contains("two.test") {
        assert!(start.elapsed() < Duration::from_secs(5), "the edit was not saved");
        assert!(!t.hidden(false));
        thread::sleep(Duration::from_millis(20));
    }

    fs::write(&file, "url: theirs.test\n").unwrap();
    t.fill("URL", "mine.test");
    assert!(t.hidden(true), "closing would lose the edit");
    assert!(t.hidden(true), "closing a second time would lose the edit");
    assert_eq!(disk(), "url: theirs.test\n");
    t.click("Keep mine");
    assert!(disk().contains("mine.test"));
    assert!(!t.hidden(true));
}

#[test]
fn uses_a_workspace_only_when_asked_and_notices_edits_made_elsewhere() {
    let mut t = TriCurlAtops::start();
    let folder = t.dir.path().join("my-api");
    fs::create_dir(&folder).unwrap();
    *t.dialog.borrow_mut() = Some(folder.clone());
    t.click("My requests");
    t.click("Open or create a workspace…");
    t.sees("my-api");
    t.new_request("one.test");
    let file = folder.join("requests/request.yaml");
    let disk = |t: &mut TriCurlAtops, words: &'static str| {
        let file = file.clone();
        t.until(words, move |_| fs::read_to_string(&file).unwrap().contains(words));
    };
    disk(&mut t, "url: one.test");

    fs::write(&file, "url: disk.test\n").unwrap();
    t.window.event(Event::WindowFocused(true));
    t.sees("so it was read again");
    assert_eq!(t.field("URL"), "disk.test");

    fs::write(&file, "url: theirs.test\n").unwrap();
    t.fill("URL", "mine.test");
    t.sees("This request also changed on disk");
    t.shot("conflict");
    assert_eq!(fs::read_to_string(&file).unwrap(), "url: theirs.test\n");
    t.click("Keep mine");
    disk(&mut t, "mine.test");

    fs::write(&file, "url: again.test\n").unwrap();
    t.fill("URL", "mine2.test");
    t.click("Use the version on disk");
    assert_eq!(t.field("URL"), "again.test");

    assert!(!t.has("my-api"), "a request does not show the workspace");
    t.click("Back to Requests/History");
    t.shot("workspace");
    t.click("my-api");
    t.shot("workspace-menu");
    t.click("My requests");
    t.sees("Send a request");
    t.click("My requests");
    t.window.get_by(|n| n.label().is_some_and(|l| l.ends_with("\\my-api"))).click();
    t.sees("again.test");
    assert!(t.window.query_by_label("URL").is_none(), "choosing a workspace must not open a request");
}

#[test]
fn makes_a_new_request_from_a_copied_curl_command() {
    let mut t = TriCurlAtops::start();
    let server = t.server.clone();
    t.click("Paste cURL");
    t.sees("There is no cURL command on the clipboard.");
    *t.clipboard.borrow_mut() = Some("just some words".into());
    t.click("Paste cURL");
    t.sees("There is no cURL command on the clipboard.");
    assert!(t.window.query_by_label("URL").is_none());

    *t.clipboard.borrow_mut() = Some(format!("curl '{server}/first'"));
    t.click("Paste cURL");
    assert_eq!(t.field("URL"), format!("{server}/first"));
    assert!(!t.has("There is no cURL command"), "an old message must not stay after it worked");
    // With a request open, another one is made and the open one is left alone.
    *t.clipboard.borrow_mut() = Some(format!("curl -X POST '{server}/second' -d 'a=1'"));
    t.click("Paste cURL");
    assert_eq!(t.field("URL"), format!("{server}/second"));
    t.shot("pasted");
    t.send();
    t.body_has("\"a=1\"");
    for page in ["Variables", "Settings", "Back to Requests/History"] {
        t.click(page);
        assert!(t.window.query_by_label("Paste cURL").is_some());
    }
    assert!(t.window.query_by_label("/first").is_some() && t.window.query_by_label("/second").is_some());
    t.window.set_size([760.0, 480.0].into());
    t.click("Settings");
    t.shot("header-narrow");
}

#[test]
fn takes_curl_in_and_out_and_organises_requests() {
    let mut t = TriCurlAtops::start();
    let server = t.server.clone();
    t.new_request("");
    t.paste(&format!(
        "curl -X PUT {server}/v1/a -H 'Authorization: Bearer tok' -H 'Content-Type: application/json' -d '{{\"n\":12345678901234567890}}'"
    ));
    assert_eq!(t.field("URL"), format!("{server}/v1/a"));
    t.click("Format");
    assert_eq!(t.field("Body text"), "{\n  \"n\": 12345678901234567890\n}");
    t.send();
    t.body_has("\"Bearer tok\"");
    t.shot("body");

    t.click("Back to Requests/History");
    t.click("Collection options");
    t.click("New folder");
    t.type_text("Things");
    t.key(Modifiers::NONE, Key::Enter);
    t.click("More for /v1/a");
    t.click("Rename or move");
    t.fill("Name", "Put a");
    t.choose("Folder", "Things");
    t.shot("move");
    t.click("Save");
    t.click("Put a");
    assert_eq!(t.field("Request name"), "Put a");
    assert!(t.data("collection/requests/Things/put-a.yaml").exists());
    assert!(t.has("200 OK"), "the response follows the request");
    t.click("Back to Requests/History");

    t.window.get_by_label("Put a").click_secondary();
    t.settle();
    t.window.get_by_label("Copy as cURL").click();
    let mut copied = String::new();
    for _ in 0..6 {
        t.window.step();
        for command in &t.window.output().platform_output.commands {
            if let OutputCommand::CopyText(text) = command {
                copied.clone_from(text);
            }
        }
    }
    assert!(copied.contains(&format!("curl -X PUT http://{server}/v1/a")), "{copied}");

    t.click("More for folder Things");
    t.click("Delete");
    t.click("Delete folder");
    t.sees("Send a request");
    assert!(!t.data("collection/requests/Things").exists());
}

#[test]
fn drags_a_request_into_a_folder_and_closes_the_folder() {
    let mut t = TriCurlAtops::start();
    t.new_request("a.test/one");
    t.click("Back to Requests/History");
    t.click("Collection options");
    t.click("New folder");
    t.type_text("Box");
    t.key(Modifiers::NONE, Key::Enter);
    let from = t.window.get_by_label("/one").rect().center();
    let to = t.window.get_by_label("Box").rect().center();
    t.window.drag_at(from);
    t.settle();
    t.window.hover_at(from.lerp(to, 0.5));
    t.settle();
    t.window.hover_at(to);
    t.settle();
    t.sees("Move /one to Box");
    t.shot("drag");
    t.window.drop_at(to);
    t.settle();
    assert!(t.data("collection/requests/Box/request.yaml").exists());
    t.click("Box");
    assert!(t.window.query_by_label("/one").is_none());
    t.restart();
    assert!(t.window.query_by_label("/one").is_none(), "a closed folder stays closed");
}

#[test]
fn goes_back_to_the_lists_with_one_click_from_anywhere() {
    let mut t = TriCurlAtops::start();
    let server = t.server.clone();
    t.new_request(&format!("{server}/one"));
    assert!(t.window.query_by_label("Filter requests").is_none(), "a request has the whole window");
    t.send();
    t.sees("200 OK");
    t.fill("Request name", "First");
    let lists =
        |t: &TriCurlAtops| t.window.query_by_label("Filter requests").is_some() && t.window.query_by_label("Search history").is_some();
    // Nothing is lost by leaving straight after typing.
    t.click("Back to Requests/History");
    assert!(lists(&t));
    assert!(t.window.query_by_label("Back to Requests/History").is_none(), "it has nowhere to go from here");
    assert!(fs::read_to_string(t.data("collection/requests/request.yaml")).unwrap().contains("name: First"));
    t.shot("lists");
    t.click("First");
    assert_eq!(t.field("Request name"), "First");
    t.click("Back to Requests/History");
    t.click(&format!("GET http://{server}/one 200"));
    t.sees("Copy to a new request");
    assert!(!lists(&t));
    t.click("Back to Requests/History");
    assert!(lists(&t));
    for page in ["Settings", "Variables"] {
        t.click(page);
        assert!(!lists(&t));
        t.click("Back to Requests/History");
        assert!(lists(&t));
    }
    t.window.set_size([760.0, 480.0].into());
    t.settle();
    t.shot("lists-narrow");
    t.click("Empty history");
    t.sees("Empty the history?");
    t.shot("empty-history");
    t.click("Empty history");
    t.sees("Requests you send are listed here.");
    assert!(t.window.query_by_label("First").is_some(), "saved requests are kept");
}

#[test]
fn imports_openapi_then_goes_to_a_request_from_the_keyboard() {
    let mut t = TriCurlAtops::start();
    let file = t.dir.path().join("api.yaml");
    let paths = "  /items: { get: { summary: List items, tags: [Items] }, post: { summary: Add item, tags: [Items] } }";
    fs::write(&file, format!("openapi: 3.0.0\ninfo: {{ title: Shop }}\nservers: [{{ url: 'http://{}' }}]\npaths:\n{paths}\n", t.server))
        .unwrap();
    *t.dialog.borrow_mut() = Some(file);
    t.click("Import");
    t.click("Choose an OpenAPI 3 file");
    t.sees("Creates 2 requests in a new folder.");
    t.shot("import");
    t.click("Import");
    t.sees("Imported 2 requests");
    t.ctrl(Key::K);
    t.type_text("list items");
    t.shot("palette");
    t.key(Modifiers::NONE, Key::Enter);
    assert_eq!(t.field("Request name"), "List items");
    t.send();
    t.sees("200 OK");
}

#[test]
fn explains_a_failure_cancels_and_keeps_history() {
    let mut t = TriCurlAtops::start();
    let server = t.server.clone();
    t.new_request("127.0.0.1:1/x");
    t.send();
    t.sees("The server did not accept a connection");
    t.shot("failure");
    t.fill("URL", &format!("{server}/hang"));
    t.send();
    t.sees("Waiting for a response");
    t.key(Modifiers::NONE, Key::Escape);
    t.until("the cancel", |t| !t.has("Waiting for a response"));
    t.fill("URL", &format!("{server}/ok"));
    t.send();
    t.sees("200 OK");

    let rows = |t: &TriCurlAtops| t.window.query_all(By::new().label_contains("GET http")).count();
    t.ctrl(Key::H);
    assert_eq!(rows(&t), 2);
    t.fill("Search history", "200");
    assert_eq!(rows(&t), 1);
    t.click(&format!("GET http://{server}/ok 200"));
    t.shot("history");
    let saved = t.dir.path().join("saved.json");
    *t.dialog.borrow_mut() = Some(saved.clone());
    t.click("Save to file");
    t.sees("Saved to");
    assert!(fs::read_to_string(&saved).unwrap().contains("\"url\":\"/ok\""));
    t.click("Resend");
    t.until("the reply", |t| !t.has("Sending…"));
    t.click("Back to Requests/History");
    assert_eq!(t.field("Search history"), "200", "the search is kept");
    t.until("a second entry", |t| rows(t) == 2);

    t.ctrl(Key::Comma);
    t.shot("settings");
    t.choose("Theme", "Dark");
    t.shot("settings-dark");
    t.ctrl(Key::H);
    t.click(&format!("GET http://{server}/ok 200"));
    t.shot("history-dark");
    t.click("Back to Requests/History");
    t.shot("lists-dark");
    t.click("/ok");
    t.shot("request-dark");
    t.ctrl(Key::Comma);
    t.choose("Theme", "Dracula");
    t.restart();
    let theme = |t: &TriCurlAtops| {
        let saved: Value = serde_json::from_str(&fs::read_to_string(t.data("settings.json")).unwrap()).unwrap();
        saved["theme"].as_str().unwrap().to_owned()
    };
    assert_eq!(theme(&t), "dracula");
    t.ctrl(Key::Comma);
    t.window.get_by(|n| n.role() == Role::ComboBox && n.label().is_some_and(|l| l == "Theme")).click();
    t.settle();
    t.key(Modifiers::NONE, Key::ArrowDown);
    t.key(Modifiers::NONE, Key::ArrowDown);
    assert_eq!(theme(&t), "gruvbox-dark", "the arrows work while the list is open");
    for _ in 0..20 {
        t.key(Modifiers::NONE, Key::ArrowDown);
    }
    assert_eq!(theme(&t), "high-contrast", "the last theme is the end");
    t.shot("theme-list-end");
    t.key(Modifiers::NONE, Key::Escape);
    assert!(!t.has("Tokyo Night"));
    t.key(Modifiers::NONE, Key::ArrowUp);
    assert_eq!(theme(&t), "dark-plus", "the arrows work while the list is closed");
}

#[test]
fn stays_quick_with_a_large_response_and_finds_text_in_it() {
    let mut t = TriCurlAtops::start();
    let server = t.server.clone();
    t.new_request(&format!("{server}/big"));
    t.send();
    t.body_has("\"item 0\"");
    let start = Instant::now();
    t.window.run_steps(20);
    let frame = start.elapsed() / 20;
    println!("one frame with 400,000 lines: {frame:?}");
    assert!(frame < Duration::from_millis(50), "{frame:?}");
    t.ctrl(Key::F);
    t.type_text("item 99999");
    t.sees("1 of 1");
    t.body_has("\"item 99999\"");
    t.shot("find");
    t.key(Modifiers::NONE, Key::Escape);
    assert!(!t.has("1 of 1"));
}

#[test]
fn starts_from_a_pasted_command_and_handles_an_untrusted_certificate() {
    let mut t = TriCurlAtops::start();
    let server = serve_tls(|stream| handle(stream)).address;
    t.paste(&format!("curl https://{server}/text"));
    assert_eq!(t.field("URL"), format!("https://{server}/text"));
    t.send();
    t.sees("certificate is not trusted");
    t.shot("certificate");
    t.click(&format!("Skip checks for {server}"));
    t.body_has("secure text");
    t.sees("Certificate not checked");
    t.fill("URL", &format!("https://{server}/image"));
    t.send();
    t.until("the image", |t| t.window.query_by_label("Response body").is_some_and(|n| n.accesskit_node().role() == Role::Image));
    t.shot("image");
}

#[test]
fn sets_folder_auth_and_every_kind_of_body() {
    let mut t = TriCurlAtops::start();
    let server = t.server.clone();
    t.click("Collection options");
    t.click("Shared auth and headers");
    t.choose("Auth type", "Bearer token");
    t.fill("Token", "from folder");
    t.fill("Header 1 name", "X-All");
    t.fill("Header 1 value", "yes");
    t.shot("folder");
    t.new_request(&format!("{server}/x"));
    t.choose("Method", "POST");
    t.click("Body");
    t.choose("Body type", "Form");
    t.fill("Field 1 name", "a");
    t.fill("Field 1 value", "1");
    t.send();
    t.body_has("\"a=1\"");
    t.body_has("\"Bearer from folder\"");
    let file = t.dir.path().join("up.txt");
    fs::write(&file, "file text").unwrap();
    *t.dialog.borrow_mut() = Some(file);
    t.choose("Body type", "Multipart form");
    t.window.query_all_by_label("File…").last().unwrap().click();
    t.settle();
    t.fill("Field 2 name", "up");
    t.shot("multipart");
    t.send();
    t.body_has("file text");
    t.click("Headers");
    t.window.set_size([900.0, 700.0].into());
    t.shot("narrow");
}

/// Plays the proxy for every made-up address in the pictures.
fn demo(stream: &mut (impl Read + Write)) {
    let Some(request) = read_request(stream) else { return };
    let order =
        |id: u32, customer: &str, status: &str, total: f64| json!({ "id": id, "customer": customer, "status": status, "total": total });
    let (wait, status, body) = match (request.method.as_str(), request.target.rsplit('/').next().unwrap()) {
        ("POST", _) => (84, "201 Created", order(1043, "Blue Fern Cafe", "open", 64.5)),
        (_, "1999") => (31, "404 Not Found", json!({ "error": "There is no order 1999." })),
        (_, "customers") => (46, "200 OK", json!([{ "id": 7, "name": "Blue Fern Cafe" }])),
        _ => {
            let orders = [order(1042, "Blue Fern Cafe", "open", 128.4), order(1041, "Harbour Books", "open", 37.95)];
            (52, "200 OK", json!({ "orders": orders, "page": 1, "more": false }))
        }
    };
    thread::sleep(Duration::from_millis(wait));
    let _ = stream.write_all(&reply(status, &[("Content-Type", "application/json")], body.to_string().as_bytes()));
}

#[test]
#[ignore = "takes the pictures for the README"]
fn takes_the_readme_pictures() {
    let mut t = TriCurlAtops::start();
    let proxy = listen(|mut stream| demo(&mut stream));
    fs::write(t.data("settings.json"), json!({ "proxy": format!("http://{proxy}") }).to_string()).unwrap();
    let requests = [
        (
            "orders/list",
            "List open orders",
            "GET",
            "orders?status=open&limit=20",
            "disabledParams:\n  - name: customer\n    value: \"7\"\n    position: 1\n",
        ),
        ("orders/create", "Create an order", "POST", "orders", "body:\n  type: json\n  text: '{\"customer\": 7, \"total\": 64.5}'\n"),
        ("orders/find", "Find an order", "GET", "orders/1999", ""),
        ("customers/list", "List customers", "GET", "customers", ""),
        ("customers/remove", "Remove a customer", "DELETE", "customers/7", ""),
    ];
    for (file, name, method, path, more) in requests {
        let file = t.data(&format!("collection/requests/{file}.yaml"));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, format!("name: {name}\nmethod: {method}\nurl: http://api.example.com/v1/{path}\n{more}")).unwrap();
    }
    t.window = open(&t.data(""), &t.dialog, &t.clipboard);
    // The size is in points, so the scale has to be set first.
    t.window.set_pixels_per_point(2.0);
    t.settle();
    t.window.set_size([1120.0, 640.0].into());
    t.settle();
    for (name, status) in
        [("Find an order", "404"), ("List customers", "200 OK"), ("Create an order", "201"), ("List open orders", "200 OK")]
    {
        t.click(name);
        t.send();
        t.sees(status);
        if name != "List open orders" {
            t.click("Back to Requests/History");
        }
    }
    t.window.event(Event::PointerGone);
    t.shot("readme-request");
    t.click("Back to Requests/History");
    t.window.event(Event::PointerGone);
    t.shot("readme-lists");
}
