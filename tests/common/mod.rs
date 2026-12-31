//! Small servers that do exactly what a test asks, including things a real server should not do.
#![allow(dead_code, reason = "each test file uses only some of these")]

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::Arc,
    thread,
    time::Duration,
};

use serde_json::{Map, Value, json};

pub struct Request {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub raw: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub fn read_request(from: &mut impl Read) -> Option<Request> {
    let mut raw = vec![];
    let mut chunk = [0; 4096];
    loop {
        if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&raw[..end]).into_owned();
            let mut lines = head.split("\r\n");
            let mut first = lines.next()?.split(' ');
            let headers = lines.filter_map(|l| l.split_once(": ")).map(|(n, v)| (n.to_owned(), v.to_owned())).collect();
            let mut request = Request { method: first.next()?.into(), target: first.next()?.into(), headers, body: vec![], raw: vec![] };
            let length: usize = request.header("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
            while raw.len() < end + 4 + length {
                match from.read(&mut chunk).ok()? {
                    0 => return None,
                    count => raw.extend_from_slice(&chunk[..count]),
                }
            }
            request.body = raw[end + 4..].to_vec();
            request.raw = raw;
            return Some(request);
        }
        match from.read(&mut chunk).ok()? {
            0 => return None,
            count => raw.extend_from_slice(&chunk[..count]),
        }
    }
}

/// Accepts connections until the test ends.
pub fn listen(handle: impl Fn(TcpStream) + Send + Sync + 'static) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = Arc::new(handle);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let handle = handle.clone();
            thread::spawn(move || handle(stream));
        }
    });
    address
}

pub fn reply(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n", body.len());
    for (name, value) in headers {
        out += &format!("{name}: {value}\r\n");
    }
    [out.as_bytes(), b"\r\n", body].concat()
}

pub fn gzip(text: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    encoder.write_all(text).unwrap();
    encoder.finish().unwrap()
}

/// Answers the paths that the tests use. Any other path echoes the request as JSON.
pub fn serve(stream: &mut (impl Read + Write), away: &str) {
    let Some(request) = read_request(stream) else { return };
    let to = |status: &str, location: &str| reply(status, &[("Location", location)], b"");
    let out = match request.target.as_str() {
        "/redirect" => to("302 Found", "/echo"),
        "/redirect-307" => to("307 Temporary Redirect", "/echo"),
        "/redirect-away" => to("302 Found", &format!("{away}/echo")),
        "/loop" => to("302 Found", "/loop"),
        "/redirect-file" => to("302 Found", "file:///etc/passwd"),
        "/gzip" => reply("200 OK", &[("Content-Encoding", "gzip")], &gzip(b"squeezed")),
        "/zstd" => reply("200 OK", &[("Content-Encoding", "zstd")], &zstd::encode_all(&b"squeezed"[..], 1).unwrap()),
        "/bad-gzip" => reply("200 OK", &[("Content-Encoding", "gzip")], b"not gzip"),
        "/empty-gzip" => reply("200 OK", &[("Content-Encoding", "gzip")], b""),
        "/empty" => b"HTTP/1.1 204 No Content\r\nContent-Encoding: gzip\r\n\r\n".to_vec(),
        "/large" => reply("200 OK", &[], &vec![b'x'; tricurlatops::http::DISPLAY_LIMIT_BYTES + 10]),
        "/latin" => reply("200 OK", &[("Content-Type", "text/plain; charset=iso-8859-1")], &[0xe9]),
        "/binary" => reply("200 OK", &[], &[1, 0, 2]),
        "/png" => reply("200 OK", &[("Content-Type", "image/png")], &[137, 80, 78, 71, 0]),
        "/continue" => [b"HTTP/1.1 100 Continue\r\n\r\n".to_vec(), reply("200 OK", &[], b"after")].concat(),
        "/broken" => reply("500 Internal Server Error", &[], b"broken"),
        "/drop" => return,
        "/hang" => return thread::sleep(Duration::from_secs(20)),
        "/slow" => {
            thread::sleep(Duration::from_millis(300));
            reply("200 OK", &[], b"slow")
        }
        "/half" => b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npart".to_vec(),
        _ => {
            let headers: Map<String, Value> = request.headers.iter().map(|(n, v)| (n.to_lowercase(), v.as_str().into())).collect();
            let body = String::from_utf8_lossy(&request.body);
            let echo = json!({ "method": request.method, "url": request.target, "headers": headers, "body": body });
            let kind = [("Content-Type", "application/json"), ("Set-Cookie", "a=1"), ("Set-Cookie", "b=2")];
            reply("200 OK", &kind, echo.to_string().as_bytes())
        }
    };
    let _ = stream.write_all(&out);
    let _ = stream.flush();
}

pub struct SecureServer {
    pub address: SocketAddr,
    pub certificate_pem: String,
}

/// Serves the same paths over TLS, with a certificate that nobody trusts.
pub fn serve_tls(handle: impl Fn(&mut dyn ReadWrite) + Send + Sync + 'static) -> SecureServer {
    let made = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(made.signing_key.serialize_der());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], key.into())
        .unwrap();
    let config = Arc::new(config);
    let address = listen(move |stream| {
        let connection = rustls::ServerConnection::new(config.clone()).unwrap();
        let mut stream = rustls::StreamOwned::new(connection, stream);
        handle(&mut stream);
        stream.conn.send_close_notify();
        let _ = stream.flush();
    });
    SecureServer { address, certificate_pem: made.cert.pem() }
}

pub trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}
