use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use serde_yaml_ng::Mapping;

pub const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// The result of anything that can go wrong in a way the user is told about.
pub type Res<T> = Result<T, String>;

pub type Variables = BTreeMap<String, String>;

fn yes() -> bool {
    true
}
fn is_true(value: &bool) -> bool {
    *value
}
fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Scalar {
    Text(String),
    Bool(bool),
    Whole(i64),
    Large(u64),
    Real(f64),
    Null(()),
}

impl Scalar {
    fn into_text(self) -> String {
        match self {
            Self::Text(text) => text,
            Self::Bool(value) => value.to_string(),
            Self::Whole(value) => value.to_string(),
            Self::Large(value) => value.to_string(),
            Self::Real(value) => value.to_string(),
            Self::Null(()) => String::new(),
        }
    }
}

/// Reads any plain YAML value as text, because a hand-written file may leave the quotes off a number.
fn text<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    Scalar::deserialize(from).map(Scalar::into_text)
}

fn text_map<'de, D: Deserializer<'de>>(from: D) -> Result<Variables, D::Error> {
    let map = Option::<BTreeMap<String, Scalar>>::deserialize(from)?.unwrap_or_default();
    Ok(map.into_iter().map(|(key, value)| (key, value.into_text())).collect())
}

pub fn is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn method<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    let method = String::deserialize(from)?;
    if is_token(&method) { Ok(method) } else { Err(D::Error::custom("is not a valid HTTP method")) }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pair {
    #[serde(default, deserialize_with = "text")]
    pub name: String,
    #[serde(default, deserialize_with = "text")]
    pub value: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// The value is the path of a file to send. Only multipart fields use this.
    #[serde(default, skip_serializing_if = "is_false")]
    pub file: bool,
}

impl Default for Pair {
    fn default() -> Self {
        Self::new("", "")
    }
}

/// A query parameter that is switched off. The URL holds only the ones that are on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OffParam {
    #[serde(default, deserialize_with = "text")]
    pub name: String,
    #[serde(default, deserialize_with = "text")]
    pub value: String,
    /// The place in the list of all parameters, counted from zero. A parameter without one goes last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<usize>,
}

impl Pair {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self { name: name.into(), value: value.into(), enabled: true, file: false }
    }
    pub fn is_on(&self) -> bool {
        self.enabled && !self.name.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyPlace {
    #[default]
    Header,
    Query,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Auth {
    /// Uses the auth of the nearest folder that has one.
    #[default]
    Inherit,
    None,
    Basic {
        #[serde(default, deserialize_with = "text")]
        username: String,
        #[serde(default, deserialize_with = "text")]
        password: String,
    },
    Bearer {
        #[serde(default, deserialize_with = "text")]
        token: String,
    },
    ApiKey {
        #[serde(default, deserialize_with = "text")]
        name: String,
        #[serde(default, deserialize_with = "text")]
        value: String,
        #[serde(default, rename = "in")]
        place: KeyPlace,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Body {
    #[default]
    None,
    Json {
        #[serde(default, deserialize_with = "text")]
        text: String,
    },
    Text {
        #[serde(default, deserialize_with = "text")]
        text: String,
    },
    Form {
        #[serde(default)]
        fields: Vec<Pair>,
    },
    Multipart {
        #[serde(default)]
        fields: Vec<Pair>,
    },
    File {
        #[serde(default, deserialize_with = "text")]
        path: String,
    },
}

fn get() -> String {
    "GET".into()
}
fn is_inherit(auth: &Auth) -> bool {
    *auth == Auth::Inherit
}
fn is_no_body(body: &Body) -> bool {
    *body == Body::None
}

/// A saved request, as the user wrote it. Variables are not filled in yet.
/// The serde attributes leave out every default value, which keeps the files short.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestDefinition {
    #[serde(default, deserialize_with = "text")]
    pub name: String,
    #[serde(default = "get", deserialize_with = "method")]
    pub method: String,
    #[serde(default, deserialize_with = "text")]
    pub url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_params: Vec<OffParam>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<Pair>,
    #[serde(default, skip_serializing_if = "is_inherit")]
    pub auth: Auth,
    #[serde(default, skip_serializing_if = "is_no_body")]
    pub body: Body,
    /// Keys that TriCurlAtops does not know. They must survive a save.
    #[serde(flatten)]
    pub unknown: Mapping,
}

impl Default for RequestDefinition {
    fn default() -> Self {
        Self {
            name: String::new(),
            method: get(),
            url: String::new(),
            disabled_params: vec![],
            headers: vec![],
            auth: Auth::Inherit,
            body: Body::None,
            unknown: Mapping::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FolderSettings {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<Pair>,
    #[serde(default, skip_serializing_if = "is_inherit")]
    pub auth: Auth,
    #[serde(flatten)]
    pub unknown: Mapping,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    /// The file name without its extension. Empty until the environment is first saved.
    #[serde(skip)]
    pub id: String,
    #[serde(default, deserialize_with = "text")]
    pub name: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub protected: bool,
    #[serde(default, deserialize_with = "text_map")]
    pub variables: Variables,
    #[serde(flatten)]
    pub unknown: Mapping,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Environments {
    pub shared: Variables,
    pub list: Vec<Environment>,
}

impl Environments {
    pub fn find(&self, id: &str) -> Option<&Environment> {
        self.list.iter().find(|e| e.id == id)
    }
    /// The shared variables with those of one environment laid over them.
    pub fn merged(&self, id: &str) -> Variables {
        let mut all = self.shared.clone();
        all.extend(self.find(id).into_iter().flat_map(|e| e.variables.clone()));
        all
    }
}

fn one() -> u32 {
    1
}

/// The contents of `tricurlatops.yaml`, which marks the top of a collection.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Marker {
    #[serde(default = "one")]
    pub version: u32,
    #[serde(default, deserialize_with = "text_map", skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: Variables,
    #[serde(flatten)]
    pub unknown: Mapping,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeChoice {
    System,
    Light,
    CatppuccinLatte,
    GithubLight,
    GruvboxLight,
    SolarizedLight,
    LightPlus,
    Dark,
    CatppuccinMocha,
    #[default]
    Dracula,
    GithubDark,
    GruvboxDark,
    Monokai,
    Nord,
    OneDark,
    SolarizedDark,
    TokyoNight,
    DarkPlus,
    HighContrast,
}

/// Reads a theme. An unknown name must not fail, because that would reset every other setting too.
fn theme<'de, D: Deserializer<'de>>(from: D) -> Result<ThemeChoice, D::Error> {
    let stored = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(stored).unwrap_or_default())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// The open workspace folder. None means the built-in collection.
    pub workspace: Option<String>,
    pub recent_workspaces: Vec<String>,
    /// The active environment id for each collection, keyed by folder path.
    pub active_environment: BTreeMap<String, String>,
    /// Seconds to wait for response headers. Zero means no limit.
    pub timeout_seconds: f64,
    pub follow_redirects: bool,
    pub proxy: String,
    pub no_proxy: String,
    pub ca_file: String,
    pub insecure_hosts: Vec<String>,
    pub history_days: u32,
    #[serde(deserialize_with = "theme")]
    pub theme: ThemeChoice,
    /// The width of the request editor, as a share of the space it divides with the response.
    pub split: f32,
    pub closed_folders: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            workspace: None,
            recent_workspaces: vec![],
            active_environment: BTreeMap::new(),
            timeout_seconds: 60.0,
            follow_redirects: true,
            proxy: String::new(),
            no_proxy: "localhost,127.0.0.1".into(),
            ca_file: String::new(),
            insecure_hosts: vec![],
            history_days: 30,
            theme: ThemeChoice::default(),
            split: 0.5,
            closed_folders: vec![],
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ImportPlan {
    pub title: String,
    /// Each request with the name of the folder it goes in.
    pub requests: Vec<(String, RequestDefinition)>,
    pub variables: Variables,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RequestRow {
    pub id: String,
    pub folder: String,
    pub name: String,
    pub method: String,
    pub url: String,
}

/// Names a request for display. An unnamed one is shown by its path.
pub fn label(name: &str, url: &str) -> String {
    if !name.is_empty() {
        return name.into();
    }
    let rest = match url.find("://") {
        Some(at) if url[..at].bytes().all(|b| b.is_ascii_alphabetic()) => &url[at + 3..],
        _ => url,
    };
    let path = rest.find(['/', '?', '#']).map_or("", |at| &rest[at..]);
    let path = path.split(['?', '#']).next().unwrap_or("");
    match (path, url) {
        ("" | "/", "") => "New request".into(),
        ("" | "/", url) => url.into(),
        (path, _) => path.into(),
    }
}

impl RequestRow {
    pub fn label(&self) -> String {
        label(&self.name, &self.url)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub folders: Vec<String>,
    pub requests: Vec<RequestRow>,
    /// Files that could not be read, with the reason.
    pub problems: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Variables,
    Prepare,
    Dns,
    Connect,
    Tls,
    Response,
    Download,
}

/// How long each step took, in milliseconds. The steps are those of the last address after redirects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Timing {
    pub dns: f64,
    pub connect: f64,
    pub tls: f64,
    pub wait: f64,
    pub download: f64,
    pub total: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sent {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Redirect {
    pub status: u16,
    pub url: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum BodyView {
    #[default]
    Empty,
    Text {
        text: String,
        truncated: bool,
    },
    Image(Vec<u8>),
    Binary,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    #[serde(default)]
    pub history_id: i64,
    pub at: i64,
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub redirects: Vec<Redirect>,
    pub timing: Timing,
    pub body_bytes: u64,
    #[serde(skip)]
    pub body: BodyView,
    pub sent: Sent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    /// None when the failure was not kept in history.
    #[serde(default)]
    pub history_id: Option<i64>,
    pub at: i64,
    pub stage: Stage,
    pub code: String,
    pub message: String,
    pub host: String,
    pub missing: Vec<String>,
    pub sent: Option<Sent>,
}

/// What came of sending a request. A 404 or 500 is still a response.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Response(Response),
    Failure(Failure),
}

impl Outcome {
    pub fn history_id(&self) -> Option<i64> {
        match self {
            Self::Response(response) => Some(response.history_id),
            Self::Failure(failure) => failure.history_id,
        }
    }
    pub fn to_json(&self) -> Res<String> {
        let (ok, value) = match self {
            Self::Response(response) => (true, serde_json::to_value(response)),
            Self::Failure(failure) => (false, serde_json::to_value(failure)),
        };
        let mut value = value.map_err(|e| e.to_string())?;
        value["ok"] = ok.into();
        Ok(value.to_string())
    }
    pub fn from_json(json: &str) -> Res<Self> {
        let value: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if value["ok"] == true {
            serde_json::from_value(value).map(Self::Response)
        } else {
            serde_json::from_value(value).map(Self::Failure)
        }
        .map_err(|e| e.to_string())
    }
}
