//! What survives a restart. Records are JSON so they can grow without migrations.

use crate::types::{Event, Idea, Project, Settings, Thread};
use rusqlite::{Connection, params};
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;

pub struct Store(Connection);
type Res<T> = Result<T, String>;
fn err(e: rusqlite::Error) -> String { format!("Couldn't use Orson's database: {e}") }
fn json(v: &impl Serialize) -> String { serde_json::to_string(v).expect("records are plain data") }

impl Store {
    pub fn open(data_dir: &Path) -> Res<Store> {
        let db = Connection::open(data_dir.join("orson.db")).map_err(err)?;
        db.execute_batch("
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS threads (id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE, data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS events (id INTEGER PRIMARY KEY, thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE, data TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS events_thread ON events(thread_id);
            CREATE TABLE IF NOT EXISTS ideas (id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE, data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS settings (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);
        ").map_err(err)?;
        Ok(Store(db))
    }
    fn all<T: DeserializeOwned>(&self, table: &str) -> Res<Vec<T>> {
        let mut q = self.0.prepare(&format!("SELECT data FROM {table}")).map_err(err)?;
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
        rows.map(|r| serde_json::from_str(&r.map_err(err)?).map_err(|e| format!("A saved record in {table} can't be read: {e}"))).collect()
    }
    pub fn projects(&self) -> Res<Vec<Project>> { self.all("projects") }
    pub fn threads(&self) -> Res<Vec<Thread>> { self.all("threads") }
    pub fn ideas(&self) -> Res<Vec<Idea>> { self.all("ideas") }
    pub fn save_idea(&self, i: &Idea) -> Res<()> {
        self.0.execute("INSERT INTO ideas VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET data = excluded.data", params![i.id, i.project_id, json(i)]).map(|_| ()).map_err(err)
    }

    /// Settings that can't be read, say from a newer version, aren't worth refusing to start over.
    pub fn settings(&self) -> Settings { self.all("settings").ok().and_then(|l| l.into_iter().next()).unwrap_or_default() }
    pub fn save_settings(&self, s: &Settings) -> Res<()> {
        self.0.execute("INSERT INTO settings VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET data = excluded.data", [json(s)]).map(|_| ()).map_err(err)
    }

    pub fn save_project(&self, p: &Project) -> Res<()> {
        self.0.execute("INSERT INTO projects VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET data = excluded.data", params![p.id, json(p)]).map(|_| ()).map_err(err)
    }
    pub fn save_thread(&self, t: &Thread) -> Res<()> {
        self.0.execute("INSERT INTO threads VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET data = excluded.data", params![t.id, t.project_id, json(t)]).map(|_| ()).map_err(err)
    }
    pub fn delete(&self, table: &str, id: &str) -> Res<()> { self.0.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id]).map(|_| ()).map_err(err) }

    pub fn add_event(&self, e: &mut Event) -> Res<()> {
        self.0.execute("INSERT INTO events (thread_id, data) VALUES (?1, ?2)", params![e.thread_id, json(e)]).map_err(err)?;
        e.id = self.0.last_insert_rowid();
        Ok(())
    }
    pub fn events(&self, thread: &str) -> Res<Vec<Event>> {
        let mut q = self.0.prepare("SELECT id, data FROM events WHERE thread_id = ?1 ORDER BY id").map_err(err)?;
        let rows = q.query_map([thread], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(err)?;
        rows.map(|r| { let (id, data) = r.map_err(err)?; serde_json::from_str::<Event>(&data).map(|e| Event { id, ..e }).map_err(|e| e.to_string()) }).collect()
    }
}
