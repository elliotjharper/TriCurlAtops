use std::{fs, path::Path, rc::Rc, time::Instant};

use tempfile::TempDir;
use tricurlatops::{
    model::{Auth, Body, Environment, Environments, FolderSettings, Pair, RequestDefinition, ThemeChoice},
    settings::SettingsFile,
    store::{Saved, Store, Trash},
};

fn trash() -> Trash {
    Rc::new(|path: &Path| if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }.map_err(|e| e.to_string()))
}
fn open() -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), trash()).unwrap();
    (dir, store)
}
fn request(name: &str, url: &str) -> RequestDefinition {
    RequestDefinition { name: name.into(), url: url.into(), ..Default::default() }
}

#[test]
fn writes_a_short_file_and_reads_it_back() {
    let (dir, store) = open();
    let definition = RequestDefinition {
        method: "POST".into(),
        headers: vec![Pair::new("A", "1"), Pair { enabled: false, ..Pair::new("B", "2") }],
        body: Body::Json { text: "{\n  \"amount\": 1250\n}\n".into() },
        ..request("Create payment", "{{baseUrl}}/v1/payments")
    };
    let id = store.create("payments", &definition).unwrap();
    assert_eq!(id, "payments/create-payment.yaml");
    let text = fs::read_to_string(dir.path().join("requests").join(&id)).unwrap();
    let want = "name: Create payment
method: POST
url: '{{baseUrl}}/v1/payments'
headers:
- name: A
  value: '1'
- name: B
  value: '2'
  enabled: false
body:
  type: json
  text: |
    {
      \"amount\": 1250
    }
";
    assert_eq!(text, want);
    assert_eq!(store.read(&id).unwrap().0, definition);
}

#[test]
fn keeps_awkward_text_exactly() {
    let (_dir, store) = open();
    for text in ["  two\n lines", "tab\there\n", "a: b # c", "yes", "12", "~", "\r\nx\r\n", "é😀\u{0}", "trailing \n\n", "'\"", "- x"] {
        let definition = RequestDefinition { body: Body::Text { text: text.into() }, ..request(text, text) };
        let id = store.create("", &definition).unwrap();
        assert_eq!(store.read(&id).unwrap().0, definition, "{text:?}");
    }
}

#[test]
fn reads_files_from_the_electron_version() {
    let (dir, store) = open();
    let text = "name: Old\nmethod: POST\nurl: \"{{base}}/x\"\nheaders:\n  - name: N\n    value: 12\nauth:\n  type: apikey\n  name: k\n  value: v\n  in: query\nbody:\n  type: multipart\n  fields:\n    - name: f\n      value: C:/a.txt\n      file: true\nnotes: keep me\n";
    fs::write(dir.path().join("requests/old.yaml"), text).unwrap();
    let (mut definition, version) = store.read("old.yaml").unwrap();
    assert_eq!(definition.headers, [Pair::new("N", "12")]);
    assert!(matches!(&definition.auth, Auth::ApiKey { place: tricurlatops::model::KeyPlace::Query, .. }));
    assert!(matches!(&definition.body, Body::Multipart { fields } if fields[0].file));
    definition.url = "y".into();
    assert!(
        matches!(store.save("old.yaml", &definition, Some(&version)).unwrap(), Saved::Written(text) if text.contains("notes: keep me"))
    );
}

#[test]
fn refuses_to_overwrite_a_file_that_changed_on_disk() {
    let (dir, store) = open();
    let id = store.create("", &request("", "one")).unwrap();
    let (_, version) = store.read(&id).unwrap();
    let file = dir.path().join("requests").join(&id);
    fs::write(&file, "url: theirs\n").unwrap();
    let mine = request("", "mine");
    assert!(matches!(store.save(&id, &mine, Some(&version)).unwrap(), Saved::Conflict { disk, .. } if disk.url == "theirs"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "url: theirs\n");
    assert!(matches!(store.save(&id, &mine, None).unwrap(), Saved::Written(_)));
}

#[test]
fn never_reuses_a_file_name_and_moves_with_the_new_name() {
    let (_dir, store) = open();
    let (a, b) = (store.create("", &request("Same", "")).unwrap(), store.create("", &request("Same", "")).unwrap());
    assert_eq!([a.as_str(), b.as_str()], ["same.yaml", "same-2.yaml"]);
    assert_eq!(store.relocate(&b, "other", "Same").unwrap(), "other/same-2.yaml");
    assert_eq!(store.relocate(&a, "", "New name").unwrap(), "new-name.yaml");
    assert_eq!(store.relocate("new-name.yaml", "", "New name").unwrap(), "new-name.yaml");
}

#[test]
fn refuses_paths_outside_the_collection() {
    let (_dir, store) = open();
    for id in ["../x.yaml", "a/../../x.yaml", "/x.yaml", "a\\..\\x.yaml", "C:/x.yaml"] {
        assert!(store.read(id).unwrap_err().contains("not inside"), "{id}");
    }
}

#[test]
fn lists_a_broken_file_as_a_problem() {
    let (dir, mut store) = open();
    store.create("", &request("Good", "")).unwrap();
    fs::write(dir.path().join("requests/bad.yaml"), "method: \"a b\"\n").unwrap();
    fs::write(dir.path().join("requests/empty.yaml"), "# nothing yet\n").unwrap();
    let tree = store.tree().unwrap();
    assert_eq!(tree.requests.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["empty.yaml", "good.yaml"]);
    assert_eq!(tree.problems[0].0, "bad.yaml");
    assert!(tree.problems[0].1.contains("not a valid HTTP method"), "{:?}", tree.problems);
}

#[test]
fn passes_headers_and_auth_down_with_the_inner_folder_winning() {
    let (_dir, store) = open();
    store.create_folder("", "a").unwrap();
    store.create_folder("a", "b").unwrap();
    let bearer = Auth::Bearer { token: "t".into() };
    let outer =
        FolderSettings { headers: vec![Pair::new("X", "root"), Pair::new("Y", "root")], auth: bearer.clone(), ..Default::default() };
    store.write_folder("", &outer).unwrap();
    store.write_folder("a/b", &FolderSettings { headers: vec![Pair::new("x", "inner")], ..Default::default() }).unwrap();
    let (headers, auth) = store.inherited(Some("a/b/r.yaml")).unwrap();
    assert_eq!(headers, [Pair::new("x", "inner"), Pair::new("Y", "root")]);
    assert_eq!(auth, bearer);
}

#[test]
fn changes_only_the_case_of_a_folder_name() {
    let (_dir, mut store) = open();
    store.create_folder("", "api").unwrap();
    assert_eq!(store.rename_folder("api", "API").unwrap(), "API");
    assert_eq!(store.tree().unwrap().folders, ["API"]);
}

#[test]
fn adds_edits_and_removes_environments() {
    let (_dir, store) = open();
    let local = Environment { name: "Local".into(), variables: [("a".into(), "1".into())].into(), ..Default::default() };
    let shared = [("s".to_owned(), "x".to_owned())].into();
    let saved = store.save_environments(&Environments { shared, list: vec![local.clone(), local.clone()] }).unwrap();
    assert_eq!(saved.list.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["local", "local-2"]);
    let live = Environment { name: "Live".into(), protected: true, ..saved.list[1].clone() };
    let want = Environments { shared: Default::default(), list: vec![live] };
    assert_eq!(store.save_environments(&want).unwrap(), want);
}

#[test]
fn refuses_a_workspace_from_a_newer_version() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("tricurlatops.yaml"), "version: 2\n").unwrap();
    assert!(Store::open(dir.path(), trash()).err().unwrap().contains("newer version"));
}

#[test]
fn lists_a_thousand_requests_within_a_second() {
    let (dir, mut store) = open();
    for i in 0..1000 {
        fs::write(dir.path().join(format!("requests/r{i}.yaml")), format!("name: R{i}\nmethod: GET\nurl: https://a.test/{i}\n")).unwrap();
    }
    let start = Instant::now();
    assert_eq!(store.tree().unwrap().requests.len(), 1000);
    assert!(start.elapsed().as_millis() < 1000, "{:?}", start.elapsed());
}

#[test]
fn settings_change_one_at_a_time_and_survive_damage() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    fs::write(&file, r#"{"workspace":"C:/work","timeoutSeconds":5,"activeEnvironment":{"C:/work":"local"}}"#).unwrap();
    SettingsFile::open(file.clone()).update(|s| s.theme = ThemeChoice::Dark).unwrap();
    let again = SettingsFile::open(file.clone()).current;
    assert_eq!((again.workspace.as_deref(), again.timeout_seconds, again.theme), (Some("C:/work"), 5.0, ThemeChoice::Dark));
    assert_eq!(again.active_environment["C:/work"], "local");
    fs::write(&file, r#"{"timeoutSeconds":5,"theme":"from-the-future"}"#).unwrap();
    let odd = SettingsFile::open(file.clone()).current;
    assert_eq!((odd.timeout_seconds, odd.theme), (5.0, ThemeChoice::Dracula), "an unknown theme changes nothing else");
    fs::write(&file, "{ broken").unwrap();
    assert_eq!(SettingsFile::open(file).current, Default::default());
}
