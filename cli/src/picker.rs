//! `bla -r` with nothing after it, or with words that aren't a session id: pick a conversation to resume, like
//! Claude Code's /resume. bla's sessions and the Blablador app's chats in one list, newest first; typing filters by
//! everything that was said in them, not only the title ("fixing history" finds the session about it).

use crate::session::Session;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use ratatui::crossterm::{cursor, execute, style, terminal::Clear, terminal::ClearType};
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

/// One conversation that can be resumed.
#[derive(Clone)]
pub struct Entry {
    /// A bla session id, or `app:<uuid>`.
    pub id: String,
    pub title: String,
    /// Where it was had: a folder, or "Blablador app".
    pub place: String,
    /// Seconds since 1970.
    pub when: f64,
    /// Everything said in it, lowercase, for the search.
    pub text: String,
}

/// Up to this much of a conversation is searched.
const TEXT_LIMIT: usize = 40_000;

/// bla's sessions and the app's chats (those that didn't start in bla), newest first.
pub fn entries() -> Vec<Entry> {
    let mut out: Vec<Entry> = Session::list()
        .into_iter()
        .take(400)
        .map(|s| Entry {
            text: session_text(&s.id),
            when: s.modified.duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0),
            place: s.cwd,
            title: if s.title.is_empty() { "(no question)".into() } else { s.title },
            id: s.id,
        })
        .filter(|e| e.title != "(no question)")
        .collect();
    out.extend(crate::app_chats::list_full().into_iter().map(|(id, title, when, text)| Entry { id, title, place: "Blablador app".into(), when, text }));
    out.sort_by(|a, b| b.when.partial_cmp(&a.when).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// The questions and answers of a session, lowercase.
fn session_text(id: &str) -> String {
    let Ok(file) = std::fs::read_to_string(crate::session::dir().join(format!("{id}.jsonl"))) else { return String::new() };
    let mut text = String::new();
    for line in file.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let m = &v["message"];
        if v["type"] == "message" && (m["role"] == "user" || m["role"] == "assistant") {
            text.push_str(&m["content"].as_str().unwrap_or_default().to_lowercase());
            text.push('\n');
            if text.len() > TEXT_LIMIT {
                break;
            }
        }
    }
    text
}

/// The entries whose title, place or conversation has every word of the query; titles first.
pub fn search<'a>(all: &'a [Entry], query: &str) -> Vec<&'a Entry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return all.iter().collect();
    }
    let has = |e: &Entry, w: &str| e.title.to_lowercase().contains(w) || e.place.to_lowercase().contains(w) || e.text.contains(w);
    let mut found: Vec<(bool, &Entry)> =
        all.iter().filter(|e| words.iter().all(|w| has(e, w))).map(|e| (words.iter().all(|w| e.title.to_lowercase().contains(w)), e)).collect();
    // Stable: newest first within titles that match and within the rest.
    found.sort_by_key(|(in_title, _)| !*in_title);
    found.into_iter().map(|(_, e)| e).collect()
}

fn ago(when: f64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    let s = (now - when).max(0.0) as u64;
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => format!("{} days ago", s / 86_400),
    }
}

/// The picker itself. Returns the chosen id, or None when the user pressed Esc.
pub fn pick(query: &str) -> Option<String> {
    let all = entries();
    if all.is_empty() {
        return None;
    }
    let mut query = query.to_string();
    let mut selected = 0usize;
    let mut out = std::io::stdout();
    terminal::enable_raw_mode().ok()?;
    let _ = execute!(out, EnterAlternateScreen, cursor::Hide);
    let chosen = loop {
        let found = search(&all, &query);
        selected = selected.min(found.len().saturating_sub(1));
        let (width, height) = terminal::size().unwrap_or((100, 30));
        let width = width as usize;
        let rows = (height as usize).saturating_sub(4).max(1);
        let top = selected.saturating_sub(rows - 1);
        let _ = execute!(out, cursor::MoveTo(0, 0), Clear(ClearType::All));
        let _ = write!(out, "\x1b[1mResume a conversation\x1b[0m  \x1b[2m↑↓ choose · Enter opens · type to search everything said · Esc\x1b[0m\r\n");
        let _ = write!(out, "Search: {query}\x1b[7m \x1b[0m   \x1b[2m{} of {}\x1b[0m\r\n\r\n", found.len(), all.len());
        for (i, e) in found.iter().enumerate().skip(top).take(rows) {
            let when = ago(e.when);
            let place = if e.place.is_empty() { String::new() } else { format!("  {}", e.place) };
            let line = format!("{when:<12} {}{place}", e.title.replace(['\n', '\r'], " "));
            let line: String = line.chars().take(width.saturating_sub(2)).collect();
            if i == selected {
                let _ = write!(out, "\x1b[7m> {line}\x1b[0m\r\n");
            } else {
                let _ = write!(out, "  {line}\r\n");
            }
        }
        let _ = out.flush();
        let Ok(Event::Key(k)) = event::read() else { continue };
        if k.kind == KeyEventKind::Release {
            continue;
        }
        match k.code {
            KeyCode::Esc => break None,
            KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => break None,
            KeyCode::Enter => break found.get(selected).map(|e| e.id.clone()),
            KeyCode::Up => selected = selected.saturating_sub(1),
            KeyCode::Down => selected += 1,
            KeyCode::PageUp => selected = selected.saturating_sub(rows),
            KeyCode::PageDown => selected += rows,
            KeyCode::Backspace => {
                query.pop();
                selected = 0;
            }
            KeyCode::Char(c) => {
                query.push(c);
                selected = 0;
            }
            _ => {}
        }
    };
    let _ = execute!(out, LeaveAlternateScreen, cursor::Show, style::ResetColor);
    let _ = terminal::disable_raw_mode();
    chosen
}

/// For the search_chats tool: the best matches with a line of what was said around the first word found.
pub fn found_text(query: &str) -> String {
    let all = entries();
    // Every word first; when nothing has them all, any of them.
    let mut found: Vec<&Entry> = search(&all, query);
    if found.is_empty() {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).filter(|w| w.len() > 2).collect();
        found = all.iter().filter(|e| words.iter().any(|w| e.title.to_lowercase().contains(w) || e.text.contains(w))).collect();
    }
    if found.is_empty() {
        return format!("No earlier conversation mentions \"{query}\".");
    }
    let first = query.split_whitespace().next().unwrap_or_default().to_lowercase();
    let mut out = String::new();
    for e in found.iter().take(8) {
        let snippet = e.text.find(&first).map(|at| {
            let start = e.text[..at].char_indices().rev().nth(80).map_or(0, |(i, _)| i);
            e.text[start..].chars().take(220).collect::<String>().replace('\n', " ")
        });
        out += &format!("- {} ({}, {}): {}\n", e.id, ago(e.when), if e.place.is_empty() { "?" } else { &e.place }, e.title);
        if let Some(s) = snippet {
            out += &format!("  …{s}…\n");
        }
    }
    out + "\nThe user can carry one on with /resume <id> here, or bla -r <id> in its folder."
}
