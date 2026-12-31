mod common;

use std::{
    fs,
    io::Write,
    net::{TcpListener, TcpStream},
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use common::{listen, read_request, reply, serve, serve_tls};
use serde_json::Value;
use tempfile::TempDir;
use tricurlatops::{
    http::{Cancel, DISPLAY_LIMIT_BYTES},
    model::{Auth, Body, BodyView, Environment, Environments, Failure, KeyPlace, Outcome, Pair, RequestDefinition, Response, Stage},
    service::Service,
};

struct Bench {
    dir: TempDir,
    service: Service,
    base: String,
}

impl Bench {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let trash = Rc::new(|path: &Path| fs::remove_file(path).map_err(|e| e.to_string()));
        let service = Service::open(&dir.path().join("data"), trash).unwrap();
        let away = listen(|mut stream| serve(&mut stream, ""));
        let base = listen(move |mut stream| serve(&mut stream, &format!("http://{away}")));
        Self { dir, service, base: format!("http://{base}") }
    }
    fn send(&self, definition: &RequestDefinition) -> Outcome {
        self.service.sending(None, definition, "", Cancel::default())()
    }
    fn get(&self, path: &str) -> Outcome {
        self.send(&request("GET", &format!("{}{path}", self.base)))
    }
    fn set(&mut self, change: impl FnOnce(&mut tricurlatops::model::Settings)) {
        self.service.settings.update(change).unwrap();
    }
}

fn request(method: &str, url: &str) -> RequestDefinition {
    RequestDefinition { method: method.into(), url: url.into(), ..Default::default() }
}
fn ok(outcome: Outcome) -> Response {
    match outcome {
        Outcome::Response(response) => response,
        Outcome::Failure(failure) => panic!("{failure:?}"),
    }
}
fn failed(outcome: Outcome) -> Failure {
    match outcome {
        Outcome::Failure(failure) => failure,
        Outcome::Response(response) => panic!("got {}", response.status),
    }
}
fn text(outcome: Outcome) -> String {
    match ok(outcome).body {
        BodyView::Text { text, .. } => text,
        other => panic!("{other:?}"),
    }
}
fn echo(outcome: Outcome) -> Value {
    serde_json::from_str(&text(outcome)).unwrap()
}

#[test]
fn writes_exactly_the_bytes_it_reports() {
    let bench = Bench::new();
    let raw = Arc::new(Mutex::new(vec![]));
    let seen = raw.clone();
    let address = listen(move |mut stream| {
        *seen.lock().unwrap() = read_request(&mut stream).unwrap().raw;
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
    });
    let off = Pair { enabled: false, ..Pair::new("Off", "x") };
    let sent = ok(bench.send(&RequestDefinition {
        headers: vec![Pair::new("X-CaSe", "1"), Pair::new("X-CaSe", "2é"), off],
        body: Body::Json { text: "{\"a\":1}".into() },
        ..request("POST", &format!("{address}/a?b=1#c"))
    }))
    .sent;
    let raw = String::from_utf8(raw.lock().unwrap().clone()).unwrap();
    let headers: String = sent.headers.iter().map(|(n, v)| format!("{n}: {v}\r\n")).collect();
    assert_eq!(raw, format!("POST /a?b=1 HTTP/1.1\r\n{headers}\r\n{{\"a\":1}}"));
    assert!(raw.contains("X-CaSe: 1\r\nX-CaSe: 2é\r\n") && raw.contains("Content-Type: application/json") && !raw.contains("Off"));
}

#[test]
fn fills_variables_from_the_environment_over_the_shared_ones() {
    let bench = Bench::new();
    let vars = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let test = Environment { name: "Test".into(), variables: vars(&[("who", "test")]), ..Default::default() };
    let all = Environments { shared: vars(&[("base", &bench.base), ("who", "shared")]), list: vec![test] };
    bench.service.store.save_environments(&all).unwrap();
    let definition = request("GET", "{{base}}/{{who}}");
    assert_eq!(echo(bench.send(&definition))["url"], "/shared");
    assert_eq!(echo(bench.service.sending(None, &definition, "test", Cancel::default())())["url"], "/test");

    let unset = RequestDefinition { headers: vec![Pair::new("A", "{{gone}}")], ..request("GET", "{{nope}}/x") };
    let failure = failed(bench.send(&unset));
    assert_eq!((failure.stage, failure.missing), (Stage::Variables, vec!["gone".to_owned(), "nope".into()]));
    let (command, missing) = bench.service.curl(None, &unset, "").unwrap();
    assert!(command.contains("__nope__/x") && missing.len() == 2, "{command}");
}

#[test]
fn adds_each_kind_of_auth_and_lets_a_written_header_win() {
    let bench = Bench::new();
    let send = |auth: Auth, headers: Vec<Pair>| echo(bench.send(&RequestDefinition { auth, headers, ..request("GET", &bench.base) }));
    let basic = send(Auth::Basic { username: "é".into(), password: "p".into() }, vec![]);
    assert_eq!(basic["headers"]["authorization"], "Basic w6k6cA==");
    let mine = send(Auth::Bearer { token: "t".into() }, vec![Pair::new("authorization", "mine")]);
    assert_eq!(mine["headers"]["authorization"], "mine");
    let key = send(Auth::ApiKey { name: "k".into(), value: "a b".into(), place: KeyPlace::Query }, vec![]);
    assert_eq!(key["url"], "/?k=a%20b");
    let in_url = bench.base.replace("http://", "http://me:p%40w@");
    assert_eq!(echo(bench.send(&request("GET", &in_url)))["headers"]["authorization"], "Basic bWU6cEB3");
}

#[test]
fn sends_forms_and_files() {
    let bench = Bench::new();
    let file = bench.dir.path().join("up.txt");
    fs::write(&file, "file text").unwrap();
    let path = file.display().to_string();
    let send = |method: &str, body: Body| bench.send(&RequestDefinition { body, ..request(method, &bench.base) });
    assert_eq!(echo(send("POST", Body::Form { fields: vec![Pair::new("a", "x&y")] }))["body"], "a=x%26y");
    let fields = vec![Pair::new("n", "1"), Pair { file: true, ..Pair::new("f", &path) }];
    let multi = echo(send("POST", Body::Multipart { fields }));
    let body = multi["body"].as_str().unwrap();
    assert!(multi["headers"]["content-type"].as_str().unwrap().starts_with("multipart/form-data; boundary="));
    assert!(body.contains("name=\"f\"; filename=\"up.txt\"") && body.contains("\r\n\r\nfile text\r\n--"), "{body}");
    assert_eq!(echo(send("PUT", Body::File { path: path.clone() }))["body"], "file text");
    assert_eq!(failed(send("PUT", Body::File { path: format!("{path}.gone") })).stage, Stage::Prepare);
}

#[test]
fn keeps_repeated_headers_and_treats_a_500_as_a_response() {
    let bench = Bench::new();
    let cookies: Vec<_> = ok(bench.get("/echo")).headers.into_iter().filter(|(n, _)| n == "Set-Cookie").map(|(_, v)| v).collect();
    assert_eq!(cookies, ["a=1", "b=2"]);
    let broken = ok(bench.get("/broken"));
    assert_eq!((broken.status, broken.status_text.as_str()), (500, "Internal Server Error"));
    assert_eq!(text(bench.get("/continue")), "after");
}

#[test]
fn decodes_bodies() {
    let bench = Bench::new();
    assert_eq!(text(bench.get("/gzip")), "squeezed");
    assert_eq!(text(bench.get("/zstd")), "squeezed");
    assert_eq!(text(bench.get("/latin")), "é");
    assert_eq!(ok(bench.get("/empty")).body, BodyView::Empty);
    assert_eq!(ok(bench.get("/empty-gzip")).body, BodyView::Empty);
    assert_eq!(ok(bench.get("/binary")).body, BodyView::Binary);
    assert_eq!(ok(bench.get("/png")).body, BodyView::Image(vec![137, 80, 78, 71, 0]));
    assert_eq!(failed(bench.get("/bad-gzip")).stage, Stage::Download);
}

#[test]
fn shows_the_start_of_a_large_body_and_keeps_all_of_it() {
    let bench = Bench::new();
    let response = ok(bench.get("/large"));
    assert!(matches!(&response.body, BodyView::Text { text, truncated: true } if text.len() == DISPLAY_LIMIT_BYTES));
    let kept = fs::metadata(bench.service.history.body_file(response.history_id)).unwrap().len();
    assert_eq!(kept, DISPLAY_LIMIT_BYTES as u64 + 10);
}

#[test]
fn follows_redirects_like_a_browser() {
    let mut bench = Bench::new();
    let post = |bench: &Bench, path: &str| {
        echo(bench.send(&RequestDefinition {
            auth: Auth::Bearer { token: "t".into() },
            body: Body::Text { text: "hi".into() },
            ..request("POST", &format!("{}{path}", bench.base))
        }))
    };
    let found = post(&bench, "/redirect");
    assert_eq!((&found["method"], &found["body"]), (&"GET".into(), &"".into()));
    let repeated = post(&bench, "/redirect-307");
    assert_eq!(
        (&repeated["method"], &repeated["body"], &repeated["headers"]["authorization"]),
        (&"POST".into(), &"hi".into(), &"Bearer t".into())
    );

    let away = echo(bench.send(&RequestDefinition {
        auth: Auth::ApiKey { name: "X-Key".into(), value: "k".into(), place: KeyPlace::Header },
        headers: vec![Pair::new("Cookie", "c=1"), Pair::new("X-Other", "kept")],
        ..request("GET", &format!("{}/redirect-away", bench.base))
    }));
    assert!(away["headers"]["x-key"].is_null() && away["headers"]["cookie"].is_null());
    assert_eq!(away["headers"]["x-other"], "kept");
    assert_eq!(failed(bench.get("/loop")).code, "TOO_MANY_REDIRECTS");
    assert_eq!(failed(bench.get("/redirect-file")).code, "BAD_REDIRECT");
    bench.set(|s| s.follow_redirects = false);
    assert_eq!(ok(bench.get("/redirect")).status, 302);
}

#[test]
fn failures_name_the_stage() {
    let mut bench = Bench::new();
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let start = Instant::now();
    let refused = failed(bench.send(&request("GET", &format!("127.0.0.1:{port}"))));
    assert_eq!((refused.stage, refused.code.as_str()), (Stage::Connect, "ECONNREFUSED"));
    assert!(start.elapsed() < Duration::from_secs(1), "a local refusal took {:?}", start.elapsed());
    assert_eq!(failed(bench.get("/drop")).stage, Stage::Response);
    assert_eq!(failed(bench.get("/half")).stage, Stage::Download);
    assert_eq!(failed(bench.send(&request("GET", "http://does-not-exist.invalid"))).stage, Stage::Dns);
    let bad = RequestDefinition { headers: vec![Pair::new("bad name", "x")], ..request("GET", &bench.base) };
    assert_eq!(failed(bench.send(&bad)).stage, Stage::Prepare);

    bench.set(|s| s.timeout_seconds = 0.1);
    let late = failed(bench.get("/hang"));
    assert_eq!((late.stage, late.code.as_str()), (Stage::Response, "TIMEOUT"));
    bench.set(|s| s.timeout_seconds = 60.0);
    let cancel = Cancel::default();
    let job = bench.service.sending(None, &request("GET", &format!("{}/hang", bench.base)), "", cancel.clone());
    let waiting = thread::spawn(job);
    thread::sleep(Duration::from_millis(50));
    cancel.cancel();
    let cancelled = failed(waiting.join().unwrap());
    assert_eq!((cancelled.code.as_str(), cancelled.history_id), ("CANCELLED", None));
}

#[test]
fn reads_an_answer_that_comes_before_the_upload_ends() {
    let bench = Bench::new();
    let file = bench.dir.path().join("big.bin");
    fs::write(&file, vec![7; 40 * 1024 * 1024]).unwrap();
    let body = Body::File { path: file.display().to_string() };
    let refuse = |stream: &mut dyn common::ReadWrite| {
        let _ = stream.read(&mut [0; 1024]);
        let _ = stream.write_all(&reply("413 Content Too Large", &[], b"too big"));
        let _ = stream.flush();
        thread::sleep(Duration::from_secs(5));
    };
    let plain = listen(move |mut stream| refuse(&mut stream));
    let start = Instant::now();
    let answer = ok(bench.send(&RequestDefinition { body: body.clone(), ..request("PUT", &plain.to_string()) }));
    assert_eq!(answer.status, 413);
    assert!(start.elapsed() < Duration::from_secs(4));
}

#[test]
fn trusts_a_certificate_only_when_told_to() {
    let mut bench = Bench::new();
    let server = serve_tls(|mut stream| serve(&mut stream, ""));
    let secure = request("GET", &format!("https://{}/echo", server.address));
    let failure = failed(bench.send(&secure));
    assert_eq!((failure.stage, failure.host.clone()), (Stage::Tls, server.address.to_string()));
    assert!(failure.code.starts_with("CERT_"), "{failure:?}");
    bench.set(|s| s.insecure_hosts = vec![server.address.to_string()]);
    assert_eq!(echo(bench.send(&secure))["url"], "/echo");
    // A megabyte is more than the socket buffers hold, so the upload has to wait and carry on.
    let large = RequestDefinition { body: Body::Text { text: "é".repeat(1024 * 1024) }, method: "POST".into(), ..secure.clone() };
    assert_eq!(echo(bench.send(&large))["body"].as_str().unwrap().len(), 2 * 1024 * 1024);

    let file = bench.dir.path().join("ca.pem");
    fs::write(&file, &server.certificate_pem).unwrap();
    bench.set(|s| {
        s.insecure_hosts.clear();
        s.ca_file = file.display().to_string();
    });
    assert_eq!(ok(bench.send(&secure)).status, 200);
}

#[test]
fn uses_a_proxy_except_for_hosts_that_skip_it() {
    let mut bench = Bench::new();
    let secure = serve_tls(|mut stream| serve(&mut stream, "")).address;
    let seen = Arc::new(Mutex::new(vec![]));
    let log = seen.clone();
    let proxy = listen(move |mut client| {
        let Some(r) = read_request(&mut client) else { return };
        let login = r.header("proxy-authorization").unwrap_or("none").to_owned();
        log.lock().unwrap().push(format!("{} {} {login}", r.method, r.target));
        if r.method != "CONNECT" {
            let _ = client.write_all(&reply("200 OK", &[], b"from proxy"));
            return;
        }
        let mut server = TcpStream::connect(&r.target).unwrap();
        client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
        let (mut from, mut to) = (client.try_clone().unwrap(), server.try_clone().unwrap());
        thread::spawn(move || std::io::copy(&mut from, &mut to));
        let _ = std::io::copy(&mut server, &mut client);
        let _ = client.shutdown(std::net::Shutdown::Both);
    });
    bench.set(|s| {
        s.proxy = format!("http://me:pw@{proxy}");
        s.no_proxy = String::new();
        s.insecure_hosts = vec![secure.to_string()];
    });
    assert_eq!(text(bench.send(&request("GET", "http://made-up.test/x"))), "from proxy");
    assert_eq!(ok(bench.send(&request("GET", &format!("https://{secure}")))).status, 200);
    let want = ["GET http://made-up.test/x Basic bWU6cHc=".to_owned(), format!("CONNECT {secure} Basic bWU6cHc=")];
    assert_eq!(*seen.lock().unwrap(), want);
    bench.set(|s| s.no_proxy = "127.0.0.1".into());
    assert_eq!(echo(bench.get("/echo"))["url"], "/echo");
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[test]
fn history_finds_reopens_prunes_and_clears() {
    let bench = Bench::new();
    let history = &bench.service.history;
    let first = ok(bench.get("/gzip"));
    bench.get("/drop");
    assert_eq!(history.list("gzip 200").unwrap().iter().map(|r| r.id).collect::<Vec<_>>(), [first.history_id]);
    assert_eq!(history.list("no reply").unwrap().len(), 1);
    assert!(history.list("100%").unwrap().is_empty());
    let entry = bench.service.history_entry(first.history_id).unwrap().unwrap();
    assert_eq!(entry.outcome, Outcome::Response(first.clone()));
    assert_eq!(entry.definition.url, format!("{}/gzip", bench.base));
    let now = jiff::Timestamp::now().as_millisecond();
    history.prune(30, now, 0).unwrap();
    assert!(history.get(first.history_id).unwrap().is_none() && !history.body_file(first.history_id).exists());
    history.prune(1, now + 2 * 86_400_000, 1000).unwrap();
    assert!(history.list("").unwrap().is_empty());
}

#[test]
fn adds_little_time_of_its_own() {
    let bench = Bench::new();
    let mut times: Vec<Duration> = (0..30)
        .map(|_| {
            let start = Instant::now();
            ok(bench.get("/echo"));
            start.elapsed()
        })
        .collect();
    times.sort();
    println!("median {:?}", times[15]);
    assert!(times[15] < Duration::from_millis(20), "{:?}", times[15]);
}
