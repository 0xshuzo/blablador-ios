//! Search and resume a CLI session or Mac conversation. The startup picker and the chat share
//! rendering and key handling, but only the startup path takes over the terminal.

use crate::session::Session;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// One conversation that can be resumed.
#[derive(Clone)]
pub struct Entry {
    /// A bla session id, or `app:<uuid>`.
    pub id: String,
    pub title: String,
    pub branch: Option<String>,
    pub local: bool,
    /// Where it was had: a folder, or "Blablador app".
    pub place: String,
    /// Seconds since 1970.
    pub when: f64,
    pub preview: String,
    /// Lowercase text for repeated searches.
    pub text: String,
}

/// Up to this much of a conversation is searched.
const TEXT_LIMIT: usize = 40_000;

/// bla's sessions and the app's chats (those that didn't start in bla), newest first.
fn entries(project: Option<&Path>) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut local_count = 0;
    for (index, s) in Session::list().into_iter().enumerate() {
        let local = project.is_some_and(|p| project_of(Path::new(&s.cwd)) == p);
        // Keep recent project sessions even when other projects fill the global list.
        if index >= 400 && (!local || local_count >= 400) {
            continue;
        }
        local_count += usize::from(local);
        let text = session_text(&s.id);
        out.push(Entry {
            preview: text.chars().take(2000).collect(),
            text: text.to_lowercase(),
            when: s.modified.duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0),
            place: s.cwd,
            title: s.title,
            branch: s.branch,
            local,
            id: s.id,
        });
    }
    let app = crate::app_chats::list_full_with_names();
    // A name chosen in the app for a chat that is also a bla session replaces the local one, so both show the same.
    for e in out.iter_mut() {
        if let Some(name) = app.names.get(&e.id).filter(|n| **n != e.title) {
            if crate::session::rename(&e.id, name).is_ok() {
                e.title = name.clone();
            }
        }
    }
    for (id, title, when, text) in app.unlinked {
        out.push(Entry {
            id, title, place: "Blablador app".into(), when, branch: None, local: false,
            preview: text.chars().take(2000).collect(), text: text.to_lowercase(),
        });
    }
    out.sort_by(|a, b| b.when.total_cmp(&a.when));
    out
}

/// Stream only the start of the log. Opening a session here could repair it and change its timestamp.
fn session_text(id: &str) -> String {
    let Ok(file) = std::fs::File::open(crate::session::dir().join(format!("{id}.jsonl"))) else { return String::new() };
    let mut text = String::new();
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        let m = &v["message"];
        if v["type"] == "message" && (m["role"] == "user" || m["role"] == "assistant") {
            text.push_str(crate::util::clip(m["content"].as_str().unwrap_or_default(), TEXT_LIMIT - text.len()));
            text.push('\n');
            if text.len() >= TEXT_LIMIT - 3 { break; }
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

/// `~/.bla` holds the user's global settings, so it must not make the whole home folder one project.
fn project_of(cwd: &Path) -> std::path::PathBuf {
    let root = crate::config::project_root(cwd);
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    if home.as_deref() == Some(root.as_path()) && !root.join(".git").exists() { cwd.to_path_buf() } else { root }
}

/// One selector for the startup terminal and the existing chat's event loop.
#[derive(Default)]
pub struct Dialog {
    entries: Vec<Entry>,
    project: std::path::PathBuf,
    branch: Option<String>,
    all: bool,
    branch_only: bool,
    query: String,
    selected: usize,
    rows: usize,
    preview: bool,
    editing: Option<String>,
    rename_only: bool,
    notice: String,
    /// The open chat's own session: never deletable from here.
    current: Option<String>,
    confirm_delete: Option<(String, String)>,
    panel: Option<Panel>,
}

/// A read-only page of facts (/status, /context).
pub struct Panel {
    pub title: String,
    pub sections: Vec<(String, Vec<Row>)>,
}

impl Panel {
    /// The same page as plain lines, for output that must not take over the terminal.
    pub fn text(&self) -> String {
        let mut out = format!("{}\n{}", self.title, "─".repeat(46));
        for (heading, rows) in &self.sections {
            out += &format!("\n{heading}");
            for row in rows {
                match row {
                    Row::Pair(label, value) => out += &format!("\n  {label:<13}{value}"),
                    Row::Meter(fraction, text) => {
                        let filled = ((fraction * 24.0).round() as usize).min(24);
                        out += &format!("\n  {}{} {text}", "█".repeat(filled), "░".repeat(24 - filled));
                    }
                    Row::Note(text) => out += &format!("\n  {text}"),
                }
            }
        }
        out
    }
}

pub enum Row {
    Pair(&'static str, String),
    /// Fraction of the window used, and the text beside the bar.
    Meter(f64, String),
    Note(String),
}

pub enum Action {
    Stay,
    Close,
    Open(String),
}

impl Dialog {
    pub fn new(cwd: &Path, query: &str, all: bool) -> Self {
        let project = project_of(cwd);
        Self {
            entries: entries(Some(&project)),
            project,
            branch: crate::plugins::context::git_branch(cwd),
            all: all || !query.is_empty(),
            query: query.into(),
            rows: 1,
            ..Default::default()
        }
    }

    pub fn keeping(mut self, current: &str) -> Self {
        self.current = Some(current.into());
        self
    }

    pub fn panel(panel: Panel) -> Self {
        Self { panel: Some(panel), ..Default::default() }
    }

    pub fn rename(title: String) -> Self {
        Self { editing: Some(title), rename_only: true, ..Default::default() }
    }

    fn matches(&self) -> Vec<&Entry> {
        let mut found = search(&self.entries, &self.query);
        if !self.all {
            found.retain(|e| e.local && (!self.branch_only || e.branch == self.branch));
        } else if !self.query.is_empty() {
            found.sort_by_key(|e| !e.local);
        }
        found
    }

    pub fn draw(&mut self, frame: &mut ratatui::Frame) {
        use ratatui::style::{Color, Modifier, Style};
        use ratatui::text::{Line, Span};
        use ratatui::widgets::Paragraph;
        let area = frame.area();
        let (height, width) = (area.height as usize, area.width as usize);
        let bold = Style::default().add_modifier(Modifier::BOLD);
        let accent = Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD);
        let dim = Style::default().fg(Color::DarkGray);
        let rule = Line::styled("─".repeat(width), dim);
        if let Some(panel) = &self.panel {
            let logo = crate::tui::SMALL_LOGO;
            let logo_width = logo[0].chars().count();
            // The mascot sits top right when there is room, and the first rows give way to it.
            let show_logo = width >= logo_width + 60 && height >= 14;
            let roomy = height >= 26;
            let top_rule = if show_logo { Line::styled("─".repeat(width.saturating_sub(logo_width + 3)), dim) } else { rule.clone() };
            let mut lines = vec![Line::styled(format!(" {}", panel.title), accent), top_rule];
            for (heading, rows) in &panel.sections {
                if roomy {
                    lines.push(Line::default());
                }
                lines.push(Line::styled(format!(" {heading}"), bold));
                for row in rows {
                    let avail = if show_logo && lines.len() < logo.len() { width.saturating_sub(logo_width + 3) } else { width };
                    lines.push(match row {
                        Row::Pair(label, value) => Line::from(vec![Span::styled(format!("   {label:<13}"), dim), Span::raw(clip(&plain(value), avail.saturating_sub(16)))]),
                        Row::Meter(fraction, text) => {
                            let cells = (avail.saturating_sub(20)).clamp(10, 40);
                            let filled = ((fraction * cells as f64).round() as usize).min(cells);
                            let color = if *fraction < 0.6 { Color::Green } else if *fraction < 0.85 { Color::Yellow } else { Color::Red };
                            Line::from(vec![Span::raw("   "), Span::styled("█".repeat(filled), Style::default().fg(color)), Span::styled("░".repeat(cells - filled), dim), Span::raw(format!(" {text}"))])
                        }
                        Row::Note(text) => Line::styled(format!("   {}", clip(&plain(text), avail.saturating_sub(4))), dim),
                    });
                }
            }
            lines.truncate(height.saturating_sub(2));
            lines.resize(height.saturating_sub(2), Line::default());
            lines.push(rule);
            lines.push(hints(&[("Esc", "Close")]));
            frame.render_widget(Paragraph::new(lines), area);
            if show_logo {
                let picture: Vec<Line> = logo.iter().map(|l| Line::styled(*l, Style::default().fg(Color::Cyan))).collect();
                let place = ratatui::layout::Rect { x: area.x + (width - logo_width - 2) as u16, y: area.y, width: logo_width as u16, height: logo.len() as u16 };
                frame.render_widget(Paragraph::new(picture), place);
            }
            return;
        }
        // Title, meta and a blank line per entry; tight terminals drop the blank line, then the meta.
        let per = if height < 12 { 1 } else if height < 22 { 2 } else { 3 };
        let foot = if width < 78 || height < 14 { 1 } else { 2 };
        // Header, search, rule above the list, rule above the footer.
        self.rows = (height.saturating_sub(4 + foot) / per).max(1);
        let found = self.matches();

        if self.rename_only {
            let name = self.editing.clone().unwrap_or_default();
            let lines = vec![
                Line::styled(" Rename session", accent),
                rule.clone(),
                Line::from(vec![Span::styled(" ✎ ", accent), Span::raw(format!("{name}▏"))]),
                Line::default(),
                hints(&[("Enter", "Save"), ("Ctrl+U", "Clear"), ("Esc", "Cancel")]),
            ];
            frame.render_widget(Paragraph::new(lines), area);
            return;
        }

        // Scope as three tabs, so the state of Ctrl+A and Ctrl+B is always visible.
        let tab = |label: String, on: bool| Span::styled(format!(" {label} "), if on { Style::default().fg(Color::Black).bg(Color::Cyan).add_modifier(Modifier::BOLD) } else { dim });
        let name = self.project.file_name().unwrap_or(self.project.as_os_str()).to_string_lossy().into_owned();
        let mut head = vec![Span::styled(" Resume ", bold), Span::raw(" "), tab(plain(&name), !self.all && !self.branch_only)];
        if let Some(b) = self.branch.as_ref().filter(|_| width >= 60) {
            head.push(tab(format!("⎇ {}", plain(b)), self.branch_only));
        }
        head.push(tab("All projects".into(), self.all));
        let count = format!("{} {} ", found.len(), if found.len() == 1 { "conversation" } else { "conversations" });
        let used: usize = head.iter().map(|s| s.content.chars().count()).sum();
        head.push(Span::raw(" ".repeat(width.saturating_sub(used + count.chars().count()))));
        head.push(Span::styled(count, dim));

        let search = match &self.editing {
            Some(name) => Line::from(vec![Span::styled(" ✎ Rename ▸ ", accent), Span::raw(format!("{name}▏"))]),
            None if self.query.is_empty() => Line::from(vec![Span::styled(" ⌕ ", dim), Span::styled("Type to search…", dim)]),
            None => Line::from(vec![Span::styled(" ⌕ ", accent), Span::raw(format!("{}▏", self.query))]),
        };
        let mut lines = vec![Line::from(head), search, rule.clone()];

        let selected = found.get(self.selected);
        if let Some(entry) = selected.filter(|_| self.preview) {
            lines.push(Line::styled(clip(&format!(" {}", plain(&entry.title)), width), accent));
            lines.push(Line::styled(clip(&format!(" {}  ·  {}", entry.id, ago(entry.when)), width), dim));
            lines.push(Line::default());
            for line in entry.preview.lines().filter(|s| !s.trim().is_empty()).take(height.saturating_sub(9)) {
                lines.push(Line::raw(clip(&format!(" {}", plain(line)), width)));
            }
        } else if found.is_empty() {
            lines.push(Line::default());
            lines.push(Line::styled(if self.all { " No matches." } else { " No sessions in this project yet." }, bold));
            lines.push(Line::styled(if self.all { " Edit the search, or press Esc." } else { " Press Ctrl+A to look in all projects." }, dim));
        } else {
            let first = (self.selected + 1).saturating_sub(self.rows);
            for (i, entry) in found.iter().enumerate().skip(first).take(self.rows) {
                let active = i == self.selected;
                let bar = if active { Span::styled(" ▌", Style::default().fg(Color::Cyan)) } else { Span::raw("  ") };
                let title = clip(&format!(" {}", plain(&entry.title)), width.saturating_sub(2));
                let title_style = if active { Style::default().add_modifier(Modifier::BOLD).bg(Color::Indexed(236)) } else { Style::default() };
                lines.push(Line::from(vec![bar.clone(), Span::styled(pad(&title, width.saturating_sub(2)), title_style)]));
                if per > 1 {
                    let mut meta = vec![bar.clone(), Span::styled(format!(" {}", ago(entry.when)), dim)];
                    if let Some(b) = &entry.branch {
                        meta.push(Span::styled(format!("  ⎇ {}", plain(b)), Style::default().fg(Color::Green)));
                    }
                    if self.all {
                        meta.push(Span::styled(format!("  {}", plain(&short_place(&entry.place))), Style::default().fg(Color::Blue)));
                    }
                    lines.push(Line::from(meta));
                }
                if per > 2 {
                    lines.push(Line::default());
                }
            }
        }
        lines.truncate(height.saturating_sub(foot + 1));
        lines.resize(height.saturating_sub(foot + 1), Line::default());
        lines.push(rule);
        if let Some((_, name)) = &self.confirm_delete {
            lines.push(Line::styled(clip(&format!(" Delete “{}”?  Ctrl+D again to confirm, any other key cancels", plain(name)), width), Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)));
        } else if !self.notice.is_empty() {
            lines.push(Line::styled(clip(&format!(" {}", self.notice), width), Style::default().fg(Color::Yellow)));
        } else if self.editing.is_some() {
            lines.push(hints(&[("Enter", "Save"), ("Ctrl+U", "Clear"), ("Esc", "Cancel")]));
        } else if foot == 1 {
            lines.push(hints(&[("↑↓", ""), ("Enter", "Open"), ("^A", "Scope"), ("^D", "Delete"), ("Esc", "")]));
        } else {
            lines.push(hints(&[("↑↓", "Select"), ("Enter", "Resume"), ("^P", "Preview"), ("^R", "Rename"), ("^D", "Delete")]));
        }
        if foot == 2 {
            let position = if found.is_empty() { String::new() } else { format!("{}/{}", self.selected + 1, found.len()) };
            let mut line = hints(&[("^A", "All/Project"), ("^B", "Branch"), ("Esc", "Close")]);
            let used: usize = line.spans.iter().map(|s| s.content.chars().count()).sum();
            line.spans.push(Span::raw(" ".repeat(width.saturating_sub(used + position.chars().count() + 1))));
            line.spans.push(Span::styled(position, dim));
            lines.push(line);
        }
        frame.render_widget(Paragraph::new(lines), area);
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(name) = &mut self.editing {
            name.push_str(&plain(text));
        } else {
            self.query.push_str(&plain(text));
            self.selected = 0;
        }
    }

    pub fn key(&mut self, key: event::KeyEvent) -> Action {
        self.notice.clear();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.panel.is_some() {
            return match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => Action::Close,
                KeyCode::Char('c') if ctrl => Action::Close,
                _ => Action::Stay,
            };
        }
        if let Some((id, _)) = self.confirm_delete.take() {
            if ctrl && key.code == KeyCode::Char('d') {
                match crate::session::delete(&id) {
                    Ok(()) => {
                        self.entries.retain(|e| e.id != id);
                        self.notice = "Deleted.".into();
                    }
                    Err(reason) => self.notice = reason,
                }
                self.selected = self.selected.min(self.matches().len().saturating_sub(1));
            }
            return Action::Stay;
        }
        if let Some(name) = &mut self.editing {
            match key.code {
                KeyCode::Esc if self.rename_only => return Action::Close,
                KeyCode::Char('c') if ctrl && self.rename_only => return Action::Close,
                KeyCode::Esc => self.editing = None,
                KeyCode::Char('c') if ctrl => self.editing = None,
                KeyCode::Char('u') if ctrl => name.clear(),
                KeyCode::Char(c) if !ctrl && !c.is_control() => name.push(c),
                KeyCode::Backspace => { name.pop(); }
                KeyCode::Enter => {
                    let name = self.editing.take().unwrap();
                    if self.rename_only {
                        return Action::Open(name);
                    }
                    if name.trim() == "--reset" {
                        self.notice = "Use /rename --reset inside the session.".into();
                        self.editing = Some(name);
                        return Action::Stay;
                    }
                    if let Some(e) = self.matches().get(self.selected) {
                        let id = e.id.clone();
                        match crate::session::rename(&id, &name) {
                            Ok(()) => {
                                crate::app_chats::rename(&id, name.trim());
                                self.entries.iter_mut().find(|e| e.id == id).unwrap().title = name.trim().into();
                                self.query.clear();
                                self.selected = self.matches().iter().position(|e| e.id == id).unwrap_or(0);
                            }
                            Err(reason) => {
                                self.notice = reason;
                                self.editing = Some(name);
                            }
                        }
                    }
                }
                _ => {}
            }
            return Action::Stay;
        }
        match key.code {
            KeyCode::Esc => return Action::Close,
            KeyCode::Char('c') if ctrl => return Action::Close,
            KeyCode::Char('a') if ctrl => {
                self.all = !self.all;
                self.branch_only = false;
                self.selected = 0;
            }
            KeyCode::Char('b') if ctrl => {
                if self.branch.is_some() {
                    self.branch_only = !self.branch_only;
                    self.all = false;
                    self.selected = 0;
                } else {
                    self.notice = "No current Git branch".into();
                }
            }
            KeyCode::Char(' ') if self.query.is_empty() => self.preview = !self.preview,
            KeyCode::Char('p') if ctrl => self.preview = !self.preview,
            KeyCode::Char('d') if ctrl => {
                if let Some(e) = self.matches().get(self.selected) {
                    if e.id.starts_with("app:") {
                        self.notice = "Delete app chats in the Blablador app.".into();
                    } else if self.current.as_deref() == Some(e.id.as_str()) {
                        self.notice = "This is the open session; /new first.".into();
                    } else {
                        self.confirm_delete = Some((e.id.clone(), e.title.clone()));
                    }
                }
            }
            KeyCode::Char('r') if ctrl => {
                if let Some(e) = self.matches().get(self.selected) {
                    if e.id.starts_with("app:") {
                        self.notice = "Resume this app chat first, then use /rename.".into();
                    } else {
                        self.editing = Some(e.title.clone());
                    }
                }
            }
            KeyCode::Enter => {
                if let Some(e) = self.matches().get(self.selected) {
                    return Action::Open(e.id.clone());
                }
            }
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => self.selected += 1,
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(self.rows),
            KeyCode::PageDown => self.selected += self.rows,
            KeyCode::Backspace => { self.query.pop(); self.selected = 0; }
            KeyCode::Char(c) if !ctrl && !c.is_control() => { self.query.push(c); self.selected = 0; }
            _ => {}
        }
        self.selected = self.selected.min(self.matches().len().saturating_sub(1));
        Action::Stay
    }
}

/// `Key Label · Key Label`: the key in bold, its action dim.
fn hints(items: &[(&str, &str)]) -> ratatui::text::Line<'static> {
    use ratatui::style::{Color, Modifier, Style};
    use ratatui::text::{Line, Span};
    let mut spans = vec![Span::raw(" ")];
    for (i, (key, label)) in items.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled("  ·  ", Style::default().fg(Color::DarkGray)));
        }
        spans.push(Span::styled(key.to_string(), Style::default().add_modifier(Modifier::BOLD)));
        if !label.is_empty() {
            spans.push(Span::styled(format!(" {label}"), Style::default().fg(Color::DarkGray)));
        }
    }
    Line::from(spans)
}

fn pad(text: &str, width: usize) -> String {
    let n = text.chars().count();
    if n >= width { text.into() } else { format!("{text}{}", " ".repeat(width - n)) }
}

fn clip(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.into();
    }
    text.chars().take(width.saturating_sub(1)).chain(['…']).collect()
}

/// `~/code/app` instead of `/Users/me/code/app`.
fn short_place(place: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && place.starts_with(&home) => format!("~{}", &place[home.len()..]),
        _ => place.into(),
    }
}

fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

pub fn pick(cwd: &Path, query: &str, all: bool) -> Option<String> {
    let mut dialog = Dialog::new(cwd, query, all);
    let mut term = ratatui::try_init().ok()?;
    let result = loop {
        if term.draw(|frame| dialog.draw(frame)).is_err() { break None; }
        match event::read() {
            Ok(Event::Key(key)) if key.kind != KeyEventKind::Release => match dialog.key(key) {
                Action::Open(id) => break Some(id),
                Action::Close => break None,
                Action::Stay => {}
            },
            Ok(Event::Paste(text)) => dialog.paste(&text),
            Err(_) => break None,
            _ => {}
        }
    };
    ratatui::restore();
    result
}

/// For the search_chats tool: the best matches with a line of what was said around the first word found.
pub fn found_text(query: &str) -> String {
    let all = entries(None);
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

#[cfg(test)]
mod tests {
    use super::*;
    use event::KeyEvent;

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    #[test]
    fn scopes_search_preview_and_cancel() {
        let entry = |id: &str, local: bool, branch: Option<&str>| Entry {
            id: id.into(), local, branch: branch.map(String::from), title: "Shared title".into(),
            place: String::new(), text: "two words".into(), when: 0.0, preview: "Two Words".into(),
        };
        let mut dialog = Dialog {
            entries: vec![entry("other", false, Some("main")), entry("legacy", true, None), entry("here", true, Some("main"))],
            branch: Some("main".into()),
            ..Default::default()
        };
        assert_eq!(dialog.matches().len(), 2);
        dialog.key(ctrl('b'));
        assert_eq!(dialog.matches().len(), 1);
        assert!(matches!(dialog.key(KeyCode::Enter.into()), Action::Open(id) if id == "here"));
        dialog.key(ctrl('a'));
        assert_eq!(dialog.matches().len(), 3);
        dialog.key(KeyCode::Char(' ').into());
        assert!(dialog.preview);
        dialog.paste("two");
        dialog.key(KeyCode::Char(' ').into());
        dialog.paste("words");
        assert_eq!(dialog.query, "two words");
        assert_eq!(dialog.matches()[0].id, "legacy");
        dialog.key(ctrl('r'));
        dialog.key(ctrl('u'));
        dialog.paste("cancel this");
        dialog.key(KeyCode::Esc.into());
        assert_eq!(dialog.matches()[0].title, "Shared title");
        assert!(matches!(dialog.key(KeyCode::Esc.into()), Action::Close));
    }

    #[test]
    fn rename_in_picker_keeps_the_same_id_selected_after_search() {
        let mut s = Session::new(Path::new("/test"), "m");
        s.push(crate::llm::Message::user("Before"));
        let mut d = Dialog {
            query: "Before".into(),
            entries: vec![Entry {
                id: s.id.clone(), local: true, branch: None, title: s.title(),
                place: String::new(), text: String::new(), when: 0.0, preview: String::new(),
            }],
            ..Default::default()
        };
        d.key(ctrl('r'));
        d.key(ctrl('u'));
        d.paste("After");
        d.key(KeyCode::Enter.into());
        assert_eq!(s.title(), "After");
        assert!(matches!(d.key(KeyCode::Enter.into()), Action::Open(id) if id == s.id));
    }

    #[test]
    fn delete_needs_a_second_ctrl_d_and_spares_the_open_session() {
        let mut keep = Session::new(Path::new("/test"), "m");
        keep.push(crate::llm::Message::user("keep"));
        let mut gone = Session::new(Path::new("/test"), "m");
        gone.push(crate::llm::Message::user("gone"));
        let entry = |s: &Session| Entry {
            id: s.id.clone(), local: true, branch: None, title: s.title(),
            place: String::new(), text: String::new(), when: 0.0, preview: String::new(),
        };
        let mut d = Dialog { entries: vec![entry(&keep), entry(&gone)], all: true, ..Default::default() }.keeping(&keep.id);
        d.key(ctrl('d'));
        assert!(d.confirm_delete.is_none() && Session::exists(&keep.id));
        d.selected = 1;
        d.key(ctrl('d'));
        d.key(KeyCode::Char('n').into());
        assert!(Session::exists(&gone.id));
        d.key(ctrl('d'));
        d.key(ctrl('d'));
        assert!(!Session::exists(&gone.id) && Session::exists(&keep.id));
        assert_eq!(d.matches().len(), 1);
    }

    #[test]
    fn the_home_folder_is_not_a_project_just_because_of_its_global_bla_folder() {
        let home = crate::util::test_home().join(crate::util::random_hex(8));
        for dir in [".bla", "a/b", "repo/.git", "repo/sub"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        let saved = std::env::var_os("HOME");
        std::env::set_var("HOME", &home);
        let (loose, nested, at_home) = (project_of(&home.join("a/b")), project_of(&home.join("repo/sub")), project_of(&home));
        match saved { Some(h) => std::env::set_var("HOME", h), None => std::env::remove_var("HOME") }
        assert_eq!(loose, home.join("a/b"));
        assert_eq!(nested, home.join("repo"));
        assert_eq!(at_home, home);
    }
}
