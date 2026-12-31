use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};

use crate::{model::Res, store::at};

pub const MAX_BODY_BYTES: u64 = 1024 * 1024 * 1024;
const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryRow {
    pub id: i64,
    pub at: i64,
    pub method: String,
    pub url: String,
    pub environment: String,
    /// None when no response arrived.
    pub status: Option<u16>,
    pub ms: Option<i64>,
}

pub struct HistoryRecord {
    pub row: HistoryRow,
    pub request_id: Option<String>,
    pub definition: String,
    /// The outcome as JSON, without its body.
    pub result: String,
    pub body_bytes: u64,
}

fn text(error: rusqlite::Error) -> String {
    format!("History: {error}")
}

fn row(row: &Row) -> rusqlite::Result<HistoryRow> {
    Ok(HistoryRow {
        id: row.get("id")?,
        at: row.get("at")?,
        method: row.get("method")?,
        url: row.get("url")?,
        environment: row.get("environment")?,
        status: row.get("status")?,
        ms: row.get("ms")?,
    })
}

/// Keeps what was sent and received. Details are in SQLite and each response body is a file beside it.
pub struct History {
    db: Mutex<Connection>,
    bodies: PathBuf,
}

impl History {
    pub fn open(folder: &Path) -> Res<Self> {
        let bodies = folder.join("bodies");
        fs::create_dir_all(&bodies).map_err(at(&bodies))?;
        let db = Connection::open(folder.join("history.db")).map_err(text)?;
        db.execute_batch(
            "pragma journal_mode = wal;
             create table if not exists history (
               id integer primary key autoincrement, at integer not null, method text not null, url text not null,
               environment text not null, status integer, ms integer, requestId text,
               definition text not null, result text not null, bodyBytes integer not null)",
        )
        .map_err(text)?;
        Ok(Self { db: Mutex::new(db), bodies })
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn body_file(&self, id: i64) -> PathBuf {
        self.bodies.join(id.to_string())
    }

    /// A new name for a body that is still arriving.
    pub fn temporary(&self) -> PathBuf {
        self.bodies.join(format!("{}.part", uuid::Uuid::new_v4()))
    }

    /// Stores a record and takes over the body from the temporary file, when a response arrived.
    pub fn add(&self, record: &HistoryRecord, temporary: &Path) -> Res<i64> {
        let db = self.db();
        let r = &record.row;
        db.execute(
            "insert into history (at, method, url, environment, status, ms, requestId, definition, result, bodyBytes)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                r.at,
                r.method,
                r.url,
                r.environment,
                r.status,
                r.ms,
                record.request_id,
                record.definition,
                record.result,
                record.body_bytes as i64
            ],
        )
        .map_err(text)?;
        let id = db.last_insert_rowid();
        if r.status.is_some() {
            fs::rename(temporary, self.body_file(id)).map_err(at(temporary))?;
        }
        Ok(id)
    }

    /// Finds entries that contain every word of the search, newest first.
    pub fn list(&self, search: &str) -> Res<Vec<HistoryRow>> {
        let words: Vec<String> = search
            .split_whitespace()
            .map(|word| format!("%{}%", word.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")))
            .collect();
        let test = "(method || ' ' || url || ' ' || environment || ' ' || ifnull(status, 'no reply')) like ? escape '\\'";
        let filter = if words.is_empty() { String::new() } else { format!("where {}", vec![test; words.len()].join(" and ")) };
        let db = self.db();
        let sql = format!("select id, at, method, url, environment, status, ms from history {filter} order by id desc limit 500");
        let mut query = db.prepare(&sql).map_err(text)?;
        let rows = query.query_map(params_from_iter(words), row).map_err(text)?;
        rows.collect::<Result<_, _>>().map_err(text)
    }

    pub fn get(&self, id: i64) -> Res<Option<HistoryRecord>> {
        self.db()
            .query_row("select * from history where id = ?", [id], |r| {
                Ok(HistoryRecord {
                    row: row(r)?,
                    request_id: r.get("requestId")?,
                    definition: r.get("definition")?,
                    result: r.get("result")?,
                    body_bytes: r.get::<_, i64>("bodyBytes")? as u64,
                })
            })
            .optional()
            .map_err(text)
    }

    fn remove_bodies(&self, keep: &std::collections::HashSet<String>) {
        for entry in fs::read_dir(&self.bodies).into_iter().flatten().flatten() {
            if !keep.contains(&*entry.file_name().to_string_lossy()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Removes entries older than the given days, then the oldest ones while bodies take more than `max_bytes`.
    pub fn prune(&self, days: u32, now: i64, max_bytes: u64) -> Res<()> {
        let db = self.db();
        db.execute("delete from history where at < ?", [now - i64::from(days) * DAY_MS]).map_err(text)?;
        db.execute(
            "delete from history where id in (
               select id from (select id, sum(bodyBytes) over (order by id desc) as total from history) where total > ?)",
            [max_bytes as i64],
        )
        .map_err(text)?;
        let mut query = db.prepare("select id from history").map_err(text)?;
        let ids = query.query_map([], |r| Ok(r.get::<_, i64>(0)?.to_string())).map_err(text)?;
        self.remove_bodies(&ids.collect::<Result<_, _>>().map_err(text)?);
        Ok(())
    }

    pub fn clear(&self) -> Res<()> {
        self.db().execute("delete from history", []).map_err(text)?;
        self.remove_bodies(&Default::default());
        Ok(())
    }
}
