use std::{
    fs::{self, File},
    io::{Cursor, Read},
    path::Path,
};

use base64::{Engine, prelude::BASE64_STANDARD};
use percent_encoding::percent_decode_str;
use url::Url;

use crate::{
    address::to_http_url,
    curl::WireBody,
    model::{Auth, Body, KeyPlace, Pair, RequestDefinition, Variables},
    query::encode_part,
    variables::resolve,
};

/// Explains why a request cannot be sent yet.
#[derive(Debug)]
pub struct NotReady {
    pub message: String,
    /// The variables that have no value, when that is the reason.
    pub missing: Vec<String>,
}

impl From<String> for NotReady {
    fn from(message: String) -> Self {
        Self { message, missing: vec![] }
    }
}

pub struct Prepared {
    pub method: String,
    pub url: Url,
    pub headers: Vec<(String, String)>,
    pub body: WireBody,
    /// Lower-case names of headers that must not follow a redirect to another origin.
    pub credential_headers: Vec<String>,
}

fn basic(username: &str, password: &str) -> String {
    format!("Basic {}", BASE64_STANDARD.encode(format!("{username}:{password}")))
}

/// The Basic auth header for a login written inside a URL.
pub fn login_of(url: &Url) -> Option<String> {
    let decode = |text: &str| percent_decode_str(text).decode_utf8_lossy().into_owned();
    let has_login = !url.username().is_empty() || url.password().is_some();
    has_login.then(|| basic(&decode(url.username()), &decode(url.password().unwrap_or_default())))
}

/// Works out exactly what to send.
/// Headers on the request win over headers from its folders, and any written header wins over one that TriCurlAtops adds.
pub fn prepare(definition: &RequestDefinition, inherited: &(Vec<Pair>, Auth), variables: &Variables) -> Result<Prepared, NotReady> {
    let mut missing = vec![];
    let mut fill = |text: &str| resolve(text, variables, &mut missing);
    let mut filled = |pairs: &[Pair]| -> Vec<(String, String)> {
        pairs.iter().filter(|p| p.is_on()).map(|h| (fill(&h.name).trim().to_owned(), fill(&h.value).trim().to_owned())).collect()
    };

    let own = filled(&definition.headers);
    let mut headers = filled(&inherited.0);
    headers.retain(|(name, _)| !own.iter().any(|(mine, _)| mine.eq_ignore_ascii_case(name)));
    headers.extend(own);
    let mut add = |name: &str, value: String| {
        if !headers.iter().any(|(existing, _)| existing.eq_ignore_ascii_case(name)) {
            headers.push((name.into(), value));
        }
    };

    let mut url = fill(&definition.url);
    let mut credential_headers: Vec<String> = ["authorization", "cookie", "proxy-authorization"].map(String::from).into();
    let auth = if definition.auth == Auth::Inherit { &inherited.1 } else { &definition.auth };
    match auth {
        Auth::Inherit | Auth::None => {}
        Auth::Basic { username, password } => add("Authorization", basic(&fill(username), &fill(password))),
        Auth::Bearer { token } => add("Authorization", format!("Bearer {}", fill(token).trim())),
        Auth::ApiKey { name, .. } if name.is_empty() => {}
        Auth::ApiKey { name, value, place: KeyPlace::Header } => {
            let name = fill(name).trim().to_owned();
            credential_headers.push(name.to_lowercase());
            add(&name, fill(value).trim().to_owned());
        }
        Auth::ApiKey { name, value, place: KeyPlace::Query } => {
            let at = url.find('#').unwrap_or(url.len());
            let mark = if url[..at].contains('?') { '&' } else { '?' };
            url.insert_str(at, &format!("{mark}{}={}", encode_part(&fill(name)), encode_part(&fill(value))));
        }
    }

    let body = match &definition.body {
        Body::None => WireBody::None,
        Body::Json { text } | Body::Text { text } if text.is_empty() => WireBody::None,
        Body::Json { text } => {
            add("Content-Type", "application/json".into());
            WireBody::Text(fill(text))
        }
        Body::Text { text } => {
            add("Content-Type", "text/plain; charset=utf-8".into());
            WireBody::Text(fill(text))
        }
        Body::Form { fields } => {
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            for field in fields.iter().filter(|f| f.is_on()) {
                form.append_pair(&fill(&field.name), &fill(&field.value));
            }
            add("Content-Type", "application/x-www-form-urlencoded".into());
            WireBody::Text(form.finish())
        }
        Body::Multipart { fields } => WireBody::Multipart(
            fields.iter().filter(|f| f.is_on()).map(|f| Pair { file: f.file, ..Pair::new(fill(&f.name), fill(&f.value)) }).collect(),
        ),
        Body::File { path } if path.is_empty() => return Err("Choose the file to send as the body.".to_owned().into()),
        Body::File { path } => {
            add("Content-Type", "application/octet-stream".into());
            WireBody::File(fill(path))
        }
    };

    if !missing.is_empty() {
        let verb = if missing.len() == 1 { "has" } else { "have" };
        return Err(NotReady { message: format!("{} {verb} no value.", missing.join(", ")), missing });
    }
    if url.trim().is_empty() {
        return Err("Enter a URL to send to.".to_owned().into());
    }
    let mut url = to_http_url(&url)?;
    if let Some(login) = login_of(&url) {
        add("Authorization", login);
        let _ = url.set_username("");
        let _ = url.set_password(None);
    }
    url.set_fragment(None);
    Ok(Prepared { method: definition.method.clone(), url, headers, body, credential_headers })
}

enum Part {
    Bytes(Vec<u8>),
    File(String, u64),
}

/// A body ready to send. It can be opened more than once, because a redirect may send it again.
pub struct Payload {
    parts: Vec<Part>,
    pub length: u64,
    pub content_type: Option<String>,
    pub preview: String,
}

fn file_size(path: &str) -> Result<u64, String> {
    match fs::metadata(path) {
        Ok(details) if details.is_file() => Ok(details.len()),
        _ => Err(format!("The file {path} was not found.")),
    }
}

impl Payload {
    pub fn new(body: &WireBody) -> Result<Option<Self>, String> {
        let mut preview = String::new();
        let mut parts = vec![];
        let mut content_type = None;
        match body {
            WireBody::None => return Ok(None),
            WireBody::Text(text) => {
                preview.clone_from(text);
                parts.push(Part::Bytes(text.clone().into_bytes()));
            }
            WireBody::File(path) => {
                preview = format!("Contents of {path}");
                parts.push(Part::File(path.clone(), file_size(path)?));
            }
            WireBody::Multipart(fields) => {
                let boundary = format!("----tricurlatops{}", uuid::Uuid::new_v4().simple());
                let escape = |text: &str| text.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
                let mut text = |chunk: String, parts: &mut Vec<Part>| {
                    preview += &chunk;
                    parts.push(Part::Bytes(chunk.into_bytes()));
                };
                for field in fields {
                    let head = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"", escape(&field.name));
                    if field.file {
                        let name = Path::new(&field.value).file_name().unwrap_or_default().to_string_lossy();
                        let kind = "Content-Type: application/octet-stream";
                        text(format!("{head}; filename=\"{}\"\r\n{kind}\r\n\r\n", escape(&name)), &mut parts);
                        parts.push(Part::File(field.value.clone(), file_size(&field.value)?));
                        text("\r\n".into(), &mut parts);
                    } else {
                        text(format!("{head}\r\n\r\n{}\r\n", field.value), &mut parts);
                    }
                }
                text(format!("--{boundary}--\r\n"), &mut parts);
                content_type = Some(format!("multipart/form-data; boundary={boundary}"));
            }
        }
        let length = parts
            .iter()
            .map(|part| match part {
                Part::Bytes(bytes) => bytes.len() as u64,
                Part::File(_, size) => *size,
            })
            .sum();
        Ok(Some(Self { parts, length, content_type, preview }))
    }

    /// Reads exactly `length` bytes, even if a file has grown since its size was announced.
    pub fn open(&self) -> std::io::Result<Box<dyn Read + '_>> {
        let mut all: Box<dyn Read> = Box::new(std::io::empty());
        for part in &self.parts {
            all = match part {
                Part::Bytes(bytes) => Box::new(all.chain(Cursor::new(bytes))),
                Part::File(path, size) => Box::new(all.chain(File::open(path)?.take(*size))),
            };
        }
        Ok(all)
    }
}
