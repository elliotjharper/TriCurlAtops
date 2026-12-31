use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    curl,
    history::{History, HistoryRecord, HistoryRow, MAX_BODY_BYTES},
    http::{self, Cancel, Options, view_body},
    model::{Environments, Failure, ImportPlan, Outcome, RequestDefinition, Res, Response, Stage, Tree},
    prepare::{Prepared, prepare},
    settings::SettingsFile,
    store::{Store, Trash, at, folder_name, join},
};

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn content_type(headers: &[(String, String)]) -> &str {
    headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("content-type")).map_or("", |(_, value)| value)
}

pub struct HistoryEntry {
    pub definition: RequestDefinition,
    pub request_id: Option<String>,
    pub outcome: Outcome,
}

/// The work of sending one request. It is safe to run on another thread.
pub type Job = Box<dyn FnOnce() -> Outcome + Send>;

/// Everything the app does that needs no window.
pub struct Service {
    data_dir: PathBuf,
    trash: Trash,
    pub settings: SettingsFile,
    pub history: Arc<History>,
    pub store: Store,
    /// Explains why the last workspace could not be opened. Empty when it could.
    pub notice: String,
}

impl Service {
    pub fn open(data_dir: &Path, trash: Trash) -> Res<Self> {
        fs::create_dir_all(data_dir).map_err(at(data_dir))?;
        let mut settings = SettingsFile::open(data_dir.join("settings.json"));
        let history = History::open(&data_dir.join("history"))?;
        history.prune(settings.current.history_days, now(), MAX_BODY_BYTES)?;
        let mut notice = String::new();
        let workspace = settings.current.workspace.clone();
        let store = match open_store(data_dir, workspace.as_deref(), &trash) {
            Err(error) if workspace.is_some() => {
                notice = format!("{} could not be opened. {error}", workspace.unwrap_or_default());
                settings.update(|s| s.workspace = None)?;
                open_store(data_dir, None, &trash)?
            }
            store => store?,
        };
        Ok(Self { data_dir: data_dir.into(), trash, settings, history: Arc::new(history), store, notice })
    }

    pub fn open_workspace(&mut self, workspace: Option<&str>) -> Res<()> {
        self.store = open_store(&self.data_dir, workspace, &self.trash)?;
        self.settings.update(|s| {
            s.workspace = workspace.map(str::to_owned);
            if let Some(workspace) = workspace {
                s.recent_workspaces.retain(|other| other != workspace);
                s.recent_workspaces.insert(0, workspace.into());
                s.recent_workspaces.truncate(10);
            }
        })
    }

    /// The path of the open collection, which settings use as its key.
    pub fn key(&self) -> String {
        self.store.root.display().to_string()
    }

    pub fn name(&self) -> String {
        match &self.settings.current.workspace {
            Some(path) => Path::new(path).file_name().map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned()),
            None => "My requests".into(),
        }
    }

    pub fn tree(&mut self) -> Res<Tree> {
        self.store.tree()
    }

    fn prepared(
        &self,
        request_id: Option<&str>,
        definition: &RequestDefinition,
        environments: &Environments,
        environment: &str,
    ) -> Result<Prepared, (Vec<String>, String)> {
        let inherited = self.store.inherited(request_id).map_err(|message| (vec![], message))?;
        prepare(definition, &inherited, &environments.merged(environment)).map_err(|e| (e.missing, e.message))
    }

    /// Gets a request ready with today's variables and settings, and returns the work that sends it.
    pub fn sending(&self, request_id: Option<&str>, definition: &RequestDefinition, environment: &str, cancel: Cancel) -> Job {
        let started = now();
        let not_ready = |(missing, message): (Vec<String>, String)| -> Job {
            let (stage, code) = if missing.is_empty() { (Stage::Prepare, "NOT_READY") } else { (Stage::Variables, "UNSET_VARIABLE") };
            let failure =
                Failure { history_id: None, at: started, stage, code: code.into(), message, host: String::new(), missing, sent: None };
            Box::new(move || Outcome::Failure(failure))
        };
        let environments = match self.store.environments() {
            Ok(environments) => environments,
            Err(message) => return not_ready((vec![], message)),
        };
        let prepared = match self.prepared(request_id, definition, &environments, environment) {
            Ok(prepared) => prepared,
            Err(reason) => return not_ready(reason),
        };
        let settings = &self.settings.current;
        let history = self.history.clone();
        let options = Options {
            timeout_seconds: settings.timeout_seconds,
            follow_redirects: settings.follow_redirects,
            proxy: settings.proxy.clone(),
            no_proxy: settings.no_proxy.clone(),
            ca_file: settings.ca_file.clone(),
            insecure_hosts: settings.insecure_hosts.clone(),
            cancel,
            body_file: history.temporary(),
        };
        let definition = definition.clone();
        let request_id = request_id.map(str::to_owned);
        let environment = environments.find(environment).map(|e| e.name.clone()).unwrap_or_default();
        Box::new(move || {
            let url = prepared.url.to_string();
            let mut outcome = match http::send(prepared, &options) {
                Ok(r) => {
                    let body = view_body(&options.body_file, r.body_bytes, content_type(&r.headers)).unwrap_or_default();
                    Outcome::Response(Response {
                        history_id: 0,
                        at: started,
                        status: r.status,
                        status_text: r.status_text,
                        headers: r.headers,
                        redirects: r.redirects,
                        timing: r.timing,
                        body_bytes: r.body_bytes,
                        body,
                        sent: r.sent,
                    })
                }
                Err(f) => Outcome::Failure(Failure {
                    history_id: None,
                    at: started,
                    stage: f.stage,
                    code: f.code,
                    message: f.message,
                    host: f.host,
                    missing: vec![],
                    sent: Some(f.sent),
                }),
            };
            if !matches!(&outcome, Outcome::Failure(f) if f.code == "CANCELLED") {
                let (status, ms, body_bytes) = match &outcome {
                    Outcome::Response(r) => (Some(r.status), Some(r.timing.total.round() as i64), r.body_bytes),
                    Outcome::Failure(_) => (None, None, 0),
                };
                let row = HistoryRow { id: 0, at: started, method: definition.method.clone(), url, environment, status, ms };
                let kept = serde_json::to_string(&definition).map_err(|e| e.to_string()).and_then(|definition| {
                    let record = HistoryRecord { row, request_id, definition, result: outcome.to_json()?, body_bytes };
                    history.add(&record, &options.body_file)
                });
                // A response is still worth showing when history cannot be written.
                if let Ok(id) = kept {
                    match &mut outcome {
                        Outcome::Response(r) => r.history_id = id,
                        Outcome::Failure(f) => f.history_id = Some(id),
                    }
                }
            }
            let _ = fs::remove_file(&options.body_file);
            outcome
        })
    }

    /// Builds a cURL command and lists the variables that have no value. Those become names such as `__token__`.
    pub fn curl(&self, request_id: Option<&str>, definition: &RequestDefinition, environment: &str) -> Res<(String, Vec<String>)> {
        let mut environments = self.store.environments()?;
        let mut unset = vec![];
        let ready = match self.prepared(request_id, definition, &environments, environment) {
            Err((missing, _)) if !missing.is_empty() => {
                environments.shared.extend(missing.iter().map(|name| (name.clone(), format!("__{name}__"))));
                unset = missing;
                self.prepared(request_id, definition, &environments, environment)
            }
            ready => ready,
        };
        let p = ready.map_err(|(_, message)| message)?;
        Ok((curl::write(&p.method, p.url.as_str(), &p.headers, &p.body), unset))
    }

    pub fn history_entry(&self, id: i64) -> Res<Option<HistoryEntry>> {
        let Some(record) = self.history.get(id)? else { return Ok(None) };
        let mut outcome = Outcome::from_json(&record.result)?;
        match &mut outcome {
            Outcome::Response(r) => {
                r.history_id = id;
                r.body = view_body(&self.history.body_file(id), r.body_bytes, content_type(&r.headers))?;
            }
            Outcome::Failure(f) => f.history_id = Some(id),
        }
        let definition = serde_json::from_str(&record.definition).map_err(|e| e.to_string())?;
        Ok(Some(HistoryEntry { definition, request_id: record.request_id, outcome }))
    }

    /// Adds the requests in a folder named after the document. Variables that already have a value keep it.
    pub fn apply_import(&mut self, plan: &ImportPlan) -> Res<()> {
        let short = |text: &str| folder_name(&text.chars().take(60).collect::<String>());
        let taken: Vec<String> = self.tree()?.folders.iter().map(|f| f.to_lowercase()).collect();
        let base = short(&plan.title)?;
        let mut root = base.clone();
        let mut n = 2;
        while taken.contains(&root.to_lowercase()) {
            root = format!("{base} {n}");
            n += 1;
        }
        for (folder, definition) in &plan.requests {
            let folder = if folder.is_empty() { root.clone() } else { join(&root, &short(folder)?) };
            self.store.create(&folder, definition)?;
        }
        let mut environments = self.store.environments()?;
        for (name, value) in &plan.variables {
            environments.shared.entry(name.clone()).or_insert_with(|| value.clone());
        }
        self.store.save_environments(&environments).map(|_| ())
    }
}

fn open_store(data_dir: &Path, workspace: Option<&str>, trash: &Trash) -> Res<Store> {
    let root = workspace.map_or_else(|| data_dir.join("collection"), PathBuf::from);
    if workspace.is_some() && !root.exists() {
        return Err("The folder has moved or been deleted.".into());
    }
    Store::open(&root, trash.clone())
}
