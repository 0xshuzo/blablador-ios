//! One chat history for bla and the Mac app. Every conversation had in bla's chat is handed to the app
//! (`Blablador --chats put`, since only the app can open its key in the Keychain) and shows up in its history;
//! `bla sessions` lists the app's chats as `app:<id>` and `bla -r app:<id>` carries one on in the terminal.
//! Only the interactive chat shares: the sessions bla runs by itself (audits, agents, swarms, `--json` jobs) never
//! reach the history. Nothing happens where there is no Mac app.

use crate::llm::Message;
use crate::session::Session;
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

/// The Mac app's binary, when there is one (macOS only).
fn app() -> Option<std::path::PathBuf> {
    if cfg!(target_os = "macos") {
        crate::plugins::memory::mac_app()
    } else {
        None
    }
}

/// What the app keeps of a session: the questions and the answers, not the tool calls in between.
pub fn chat_json(session: &Session, model: &str) -> Option<Value> {
    let messages: Vec<Value> = session
        .messages
        .iter()
        .filter(|m| (m.role == "user" || m.role == "assistant") && !m.content.trim().is_empty())
        .map(|m| json!({"role": m.role, "content": m.content}))
        .collect();
    if !messages.iter().any(|m| m["role"] == "assistant") {
        return None;
    }
    let title: String = session
        .messages
        .iter()
        .find(|m| m.role == "user")
        .map(|m| m.content.lines().next().unwrap_or_default().chars().take(60).collect())
        .unwrap_or_else(|| "bla".into());
    let mut chat = json!({"cliSession": session.id, "title": title, "model": model, "cwd": session.cwd, "messages": messages});
    if let Some(id) = &session.app_chat {
        chat["id"] = json!(id);
    }
    Some(chat)
}

/// Hands the conversation to the app, in the background so the chat never waits for it.
pub fn share(session: &Session, model: &str) {
    let (Some(app), Some(chat)) = (app(), chat_json(session, model)) else { return };
    std::thread::spawn(move || {
        let child = Command::new(app)
            .arg("--chats")
            .arg("put")
            .env_remove("BLABLADOR_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(chat.to_string().as_bytes());
            }
            let _ = child.wait();
        }
    });
}

fn run(args: &[&str]) -> Option<Value> {
    let out = Command::new(app()?).arg("--chats").args(args).env_remove("BLABLADOR_API_KEY").output().ok()?;
    out.status.success().then(|| serde_json::from_slice(&out.stdout).ok()).flatten()
}

/// The app's chats that didn't start in bla (those are bla sessions already): (`app:<id>`, title, seconds since 1970).
pub fn list() -> Vec<(String, String, f64)> {
    let Some(Value::Array(chats)) = run(&["list"]) else { return Vec::new() };
    chats
        .iter()
        .filter(|c| c["cli"].as_str().unwrap_or_default().is_empty())
        .map(|c| (format!("app:{}", c["id"].as_str().unwrap_or_default()), c["title"].as_str().unwrap_or_default().to_string(), c["updated"].as_f64().unwrap_or(0.0)))
        .collect()
}

/// The same with text for search and preview (`Blablador --chats list full`).
pub fn list_full() -> Vec<(String, String, f64, String)> {
    let Some(Value::Array(chats)) = run(&["list", "full"]) else { return Vec::new() };
    chats
        .iter()
        .filter(|c| c["cli"].as_str().unwrap_or_default().is_empty())
        .map(|c| {
            (
                format!("app:{}", c["id"].as_str().unwrap_or_default()),
                c["title"].as_str().unwrap_or_default().to_string(),
                c["updated"].as_f64().unwrap_or(0.0),
                c["text"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// An app chat as a new bla session in `cwd`, linked to it so what follows goes back into the same chat.
pub fn open(id: &str, cwd: &std::path::Path, model: &str) -> Result<Session, String> {
    let uuid = id.trim_start_matches("app:");
    let chat = run(&["get", uuid]).ok_or_else(|| format!("No chat {id} in the Blablador app."))?;
    let mut session = Session::new(cwd, chat["model"].as_str().filter(|m| !m.is_empty()).unwrap_or(model));
    session.app_title = chat["title"].as_str().filter(|t| !t.trim().is_empty()).map(String::from);
    session.app_chat = chat["id"].as_str().map(String::from);
    for m in chat["messages"].as_array().into_iter().flatten() {
        let content = m["content"].as_str().unwrap_or_default();
        match m["role"].as_str() {
            Some("user") => session.push(Message::user(content)),
            Some("assistant") => session.push(Message::assistant_text(content)),
            _ => {}
        }
    }
    Ok(session)
}
