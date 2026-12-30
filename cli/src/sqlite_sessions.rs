//! Optional SQLite session backend/index, enabled with `BLA_SESSION_BACKEND=sqlite`.
//!
//! It mirrors sessions into `BLA_HOME/sessions.sqlite3` using the `sqlite3` command-line program (no extra crate),
//! and can load a session back from it when the JSONL log is missing. The JSONL log stays the source of truth;
//! this is a portable index/backup for tools that prefer SQL.
//!
//! EXPOSURE: the SQLite index stores full message JSON UNENCRYPTED (the file is owner-only, mode 0600), while the
//! JSONL log is vault-sealed. Do not copy or back up `sessions.sqlite3` to shared storage; disable the backend
//! (unset BLA_SESSION_BACKEND) if plaintext transcripts must not exist on disk.

use crate::llm::Message;
use crate::util;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::OnceLock;
use std::time::Duration;

/// Whether the SQLite backend is selected.
pub fn enabled() -> bool {
    std::env::var("BLA_SESSION_BACKEND").ok().is_some_and(|v| v.trim().eq_ignore_ascii_case("sqlite"))
}

pub fn db_path() -> PathBuf {
    util::bla_home().join("sessions.sqlite3")
}

/// Whether the `sqlite3` program is usable (probed once per process).
pub fn available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        Command::new("sqlite3").arg("-version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
    })
}

/// One session as stored in SQLite.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub id: String,
    pub cwd: String,
    pub model: String,
    pub title: String,
    pub messages: Vec<Message>,
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn sql(db: &Path, statement: &str) -> Result<String, String> {
    let mut cmd = Command::new("sqlite3");
    cmd.arg("-json").arg(db);
    let cancel = AtomicBool::new(false);
    let done = util::run(cmd, statement.as_bytes(), Duration::from_secs(10), &cancel).map_err(|e| e.to_string())?;
    if done.code != Some(0) {
        return Err(String::from_utf8_lossy(&done.stderr).trim().to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(db, std::fs::Permissions::from_mode(0o600));
    }
    Ok(String::from_utf8_lossy(&done.stdout).to_string())
}

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, cwd TEXT, model TEXT, title TEXT, updated INTEGER);\n\
CREATE TABLE IF NOT EXISTS messages (session_id TEXT NOT NULL, seq INTEGER NOT NULL, role TEXT NOT NULL, data TEXT NOT NULL, PRIMARY KEY (session_id, seq));\n";

/// Writes a whole session (its metadata and current messages) to the SQLite file.
pub fn save_record(db: &Path, record: &Record) -> Result<(), String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut statement = String::from("BEGIN;\n");
    statement.push_str(SCHEMA);
    statement.push_str(&format!(
        "INSERT OR REPLACE INTO sessions (id, cwd, model, title, updated) VALUES ({}, {}, {}, {}, {now});\n",
        quote(&record.id),
        quote(&record.cwd),
        quote(&record.model),
        quote(&record.title)
    ));
    statement.push_str(&format!("DELETE FROM messages WHERE session_id = {};\n", quote(&record.id)));
    for (seq, message) in record.messages.iter().enumerate() {
        let data = serde_json::to_string(message).map_err(|e| e.to_string())?;
        statement.push_str(&format!(
            "INSERT INTO messages (session_id, seq, role, data) VALUES ({}, {seq}, {}, {});\n",
            quote(&record.id),
            quote(&message.role),
            quote(&data)
        ));
    }
    statement.push_str("COMMIT;\n");
    sql(db, &statement).map(|_| ())
}

/// Reads a session back from the SQLite file.
pub fn load_record(db: &Path, id: &str) -> Option<Record> {
    let sessions = sql(db, &format!("SELECT id, cwd, model, title FROM sessions WHERE id = {};", quote(id))).ok()?;
    let rows: Vec<serde_json::Value> = serde_json::from_str(sessions.trim()).ok()?;
    let row = rows.first()?;
    let messages_json = sql(db, &format!("SELECT data FROM messages WHERE session_id = {} ORDER BY seq;", quote(id))).ok()?;
    let message_rows: Vec<serde_json::Value> = if messages_json.trim().is_empty() { Vec::new() } else { serde_json::from_str(messages_json.trim()).ok()? };
    let messages = message_rows
        .iter()
        .filter_map(|r| r["data"].as_str().and_then(|d| serde_json::from_str::<Message>(d).ok()))
        .collect();
    Some(Record {
        id: row["id"].as_str().unwrap_or(id).to_string(),
        cwd: row["cwd"].as_str().unwrap_or(".").to_string(),
        model: row["model"].as_str().unwrap_or("").to_string(),
        title: row["title"].as_str().unwrap_or("").to_string(),
        messages,
    })
}

pub fn exists(db: &Path, id: &str) -> bool {
    sql(db, &format!("SELECT id FROM sessions WHERE id = {};", quote(id))).map(|out| !out.trim().is_empty() && out.trim() != "[]").unwrap_or(false)
}

pub fn save(session: &crate::session::Session, db: &Path) -> Result<(), String> {
    let record = Record {
        id: session.id.clone(),
        cwd: session.cwd.display().to_string(),
        model: session.model().to_string(),
        title: session.title(),
        messages: session.messages.clone(),
    };
    save_record(db, &record)
}

/// Adds one message to an existing session row without rewriting the whole conversation.
pub fn append_message(db: &Path, record: &Record, seq: usize, message: &Message) -> Result<(), String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let data = serde_json::to_string(message).map_err(|e| e.to_string())?;
    let mut statement = String::from("BEGIN;\n");
    statement.push_str(SCHEMA);
    statement.push_str(&format!(
        "INSERT OR REPLACE INTO sessions (id, cwd, model, title, updated) VALUES ({}, {}, {}, {}, {now});\n",
        quote(&record.id),
        quote(&record.cwd),
        quote(&record.model),
        quote(&record.title)
    ));
    statement.push_str(&format!("DELETE FROM messages WHERE session_id = {} AND seq >= {seq};\n", quote(&record.id)));
    statement.push_str(&format!(
        "INSERT OR REPLACE INTO messages (session_id, seq, role, data) VALUES ({}, {seq}, {}, {});\n",
        quote(&record.id),
        quote(&message.role),
        quote(&data)
    ));
    statement.push_str("COMMIT;\n");
    sql(db, &statement).map(|_| ())
}

/// Removes a session and its messages from the SQLite index.
pub fn delete(db: &Path, id: &str) -> Result<(), String> {
    let statement = format!(
        "BEGIN;\nDELETE FROM messages WHERE session_id = {};\nDELETE FROM sessions WHERE id = {};\nCOMMIT;\n",
        quote(id),
        quote(id)
    );
    sql(db, &statement).map(|_| ())
}

/// Session summaries stored only in SQLite (id, cwd, title, updated epoch seconds).
pub fn list_summaries(db: &Path) -> Vec<(String, String, String, u64)> {
    let Ok(out) = sql(db, "SELECT id, cwd, title, updated FROM sessions ORDER BY updated DESC;") else { return Vec::new() };
    let Ok(rows) = serde_json::from_str::<Vec<serde_json::Value>>(out.trim()) else { return Vec::new() };
    rows.iter()
        .filter_map(|r| {
            Some((
                r["id"].as_str()?.to_string(),
                r["cwd"].as_str().unwrap_or("").to_string(),
                r["title"].as_str().unwrap_or("").to_string(),
                r["updated"].as_u64().unwrap_or(0),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_round_trips_through_sqlite() {
        if !available() {
            return; // skipped on machines without sqlite3
        }
        let dir = std::env::temp_dir().join(format!("bla-sqlite-{}", util::random_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("sessions.sqlite3");
        let record = Record {
            id: "s1".into(),
            cwd: "/tmp/work".into(),
            model: "m".into(),
            title: "Fix it".into(),
            messages: vec![Message::user("fix 'the' parser"), Message::assistant_text("done")],
        };
        save_record(&db, &record).unwrap();
        assert!(exists(&db, "s1"));
        let loaded = load_record(&db, "s1").expect("loads back");
        assert_eq!(loaded, record);
        assert!(load_record(&db, "missing").is_none());
        // Saving again replaces the old messages.
        let mut changed = record.clone();
        changed.messages.push(Message::user("again"));
        save_record(&db, &changed).unwrap();
        assert_eq!(load_record(&db, "s1").unwrap().messages.len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
