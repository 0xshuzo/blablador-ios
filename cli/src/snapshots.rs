//! What bla changed in a project's files, kept so that going back in a conversation can put them back.
//!
//! Before a tool that may change something runs, the project's files are recorded; after it, again. When they differ, the
//! session's log gets a line with the two states, at the point of the conversation where it happened
//! (`Session::files_changed`). Going from one point of the tree to another then means taking back the changes on the way up
//! and making those on the way down again. What the user changed in between is not in any of those lines, so it stays.
//!
//! The states are git trees in a repository of bla's own, `BLA_HOME/snapshots/<project>/`: git is good at storing many
//! versions of many files, and quick to see what changed. The project's own repository is only read: its history, index
//! and stash never notice. In a project under git, every file git does not ignore is recorded, so what a command did is
//! covered too. Elsewhere (a home folder may hold anything) only the files bla's own tools are about to write are.
//!
//! Left out: files over 10 MB, and the usual places for credentials unless bla's own tools change them.

use crate::util;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

const MAX_FILE: u64 = 10 * 1024 * 1024;
/// A git command that takes longer means a project too big to record at every step.
const TIMEOUT: Duration = Duration::from_secs(20);
/// Sessions whose files last changed this long ago are forgotten.
const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);

/// One recorded state: a git tree.
pub type State = String;

pub struct Files {
    root: PathBuf,
    store: PathBuf,
    session: String,
    /// The project is under git, so all of its files are recorded.
    whole: bool,
    /// Files bla's tools wrote that would not be recorded otherwise (ignored by git, or outside any repository).
    watched: BTreeSet<String>,
    /// The paths in our index.
    known: BTreeSet<String>,
    /// The state before the change being made. None until something is about to change in this turn.
    base: Option<State>,
    /// Something ran since `base` that may have changed files.
    dirty: bool,
    /// Recording failed (no git, a project too big): nothing more is recorded, and why.
    off: Option<String>,
}

/// What going to another point would do to the files.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// Each file and the state it is taken from. A file that state does not have is removed.
    files: BTreeMap<String, State>,
    /// Those of them somebody else changed after bla did: going back loses that.
    pub changed_since: Vec<String>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn names(&self) -> Vec<&str> {
        self.files.keys().map(String::as_str).collect()
    }
}

/// A file in a state: its git mode and content.
type Entry = (String, String);

fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            c.env_remove(name);
        }
    }
    // fsmonitor names a program to run, and the project's settings are not to be trusted with that.
    c.current_dir(dir).env("GIT_OPTIONAL_LOCKS", "0").args(["-c", "core.fsmonitor=false", "-c", "core.quotepath=false"]);
    c
}

fn output(c: Command, input: &[u8]) -> Result<Vec<u8>, String> {
    let done = util::run(c, input, TIMEOUT, &AtomicBool::new(false)).map_err(|e| format!("git: {e}"))?;
    if done.timed_out {
        return Err("the project is too big to record its files at every step".into());
    }
    if done.code != Some(0) {
        return Err(format!("git: {}", util::clip(String::from_utf8_lossy(&done.stderr).trim(), 200)));
    }
    Ok(done.stdout)
}

fn words(out: Vec<u8>) -> Vec<String> {
    out.split(|b| *b == 0).filter(|w| !w.is_empty()).filter_map(|w| String::from_utf8(w.to_vec()).ok()).collect()
}

fn line(out: Vec<u8>) -> String {
    String::from_utf8_lossy(&out).trim().to_string()
}

fn stores() -> PathBuf {
    util::bla_home().join("snapshots")
}

impl Files {
    pub fn open(root: &Path, session: &str) -> Files {
        use sha2::{Digest, Sha256};
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let key: String = Sha256::digest(root.to_string_lossy().as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
        Files {
            store: stores().join(key),
            root,
            session: session.to_string(),
            whole: false,
            watched: BTreeSet::new(),
            known: BTreeSet::new(),
            base: None,
            dirty: false,
            off: None,
        }
    }

    /// Why nothing is recorded, when it is not.
    pub fn off(&self) -> Option<&str> {
        self.off.as_deref()
    }

    /// A tool that may change files is about to run; `writes` is the file it names, when it names one.
    pub fn before(&mut self, writes: Option<&Path>) {
        if self.off.is_some() {
            return;
        }
        let done = (|| {
            if self.base.is_none() {
                self.prepare()?;
                self.base = Some(self.record()?);
            }
            if let Some(name) = writes.and_then(|p| self.name(p)).filter(|n| !self.known.contains(n)) {
                // Not among the recorded files: its state now joins the base, so the change is seen.
                let fits = std::fs::symlink_metadata(self.root.join(&name)).map_or(true, |m| m.len() <= MAX_FILE);
                if fits && self.watched.insert(name.clone()) {
                    self.feed(std::iter::once(name.as_str()))?;
                    self.base = Some(self.tree()?);
                    self.known.insert(name);
                }
            }
            Ok::<(), String>(())
        })();
        self.dirty = true;
        self.note(done);
    }

    /// The states before and after what ran since [`Files::before`], when it changed anything.
    pub fn after(&mut self) -> Option<(State, State)> {
        if !std::mem::take(&mut self.dirty) || self.off.is_some() {
            return None;
        }
        let from = self.base.clone()?;
        let to = self.record().and_then(|to| {
            if to != from {
                self.keep(&[&from, &to])?;
            }
            Ok(to)
        });
        match to {
            Ok(to) => {
                self.base = Some(to.clone());
                (to != from).then_some((from, to))
            }
            Err(e) => {
                self.note(Err(e));
                None
            }
        }
    }

    /// The next change starts from the files as they are then: the user may have changed some in the meantime.
    pub fn turn_over(&mut self) {
        self.base = None;
        self.dirty = false;
    }

    fn note(&mut self, done: Result<(), String>) {
        if let Err(e) = done {
            self.off = Some(e);
        }
    }

    /// A path as it is named in the states: from the root, with `/`.
    fn name(&self, path: &Path) -> Option<String> {
        let inside = path.strip_prefix(&self.root).ok().map(Path::to_path_buf).or_else(|| {
            // The folder may be reached through a link (`/tmp` on a Mac), or not be there yet.
            let real = path.parent()?.canonicalize().ok()?.join(path.file_name()?);
            real.strip_prefix(&self.root).ok().map(Path::to_path_buf)
        })?;
        let parts: Option<Vec<&str>> = inside.components().map(|c| if let Component::Normal(n) = c { n.to_str() } else { None }).collect();
        parts.filter(|p| !p.is_empty()).map(|p| p.join("/"))
    }

    fn ours(&self) -> Command {
        let mut c = git(&self.root);
        // The user's settings (line endings, filters, hooks) must not touch what is stored.
        c.env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" });
        c.env("GIT_DIR", &self.store).env("GIT_WORK_TREE", &self.root).env("GIT_INDEX_FILE", self.store.join(format!("index-{}", self.session)));
        for who in ["AUTHOR", "COMMITTER"] {
            c.env(format!("GIT_{who}_NAME"), "bla").env(format!("GIT_{who}_EMAIL"), "bla@localhost");
        }
        c
    }

    fn prepare(&mut self) -> Result<(), String> {
        let mut c = git(&self.root);
        c.args(["rev-parse", "--is-inside-work-tree", "--git-path", "objects"]);
        let here = output(c, b"").map(line).unwrap_or_default();
        self.whole = here.starts_with("true");
        if self.store.join("HEAD").is_file() {
            self.seed_index();
            return Ok(());
        }
        std::fs::create_dir_all(&self.store).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(stores(), std::fs::Permissions::from_mode(0o700));
        }
        let mut c = self.ours();
        c.env_remove("GIT_WORK_TREE").args(["init", "-q", "--bare"]);
        output(c, b"")?;
        // Stored as the bytes they are, whatever the project's attributes say.
        std::fs::create_dir_all(self.store.join("info")).and_then(|()| std::fs::write(self.store.join("info/attributes"), "* -text -filter -ident -working-tree-encoding\n")).map_err(|e| e.to_string())?;
        // What the project's repository already holds need not be stored again.
        if let (true, Some(objects)) = (self.whole, here.lines().nth(1)) {
            if let Ok(objects) = self.root.join(objects).canonicalize() {
                let _ = std::fs::write(self.store.join("objects/info/alternates"), format!("{}\n", objects.display()));
            }
        }
        Ok(())
    }

    /// Takes in what an earlier run of this session left in its index, so files it recorded are still known.
    fn seed_index(&mut self) {
        if !self.store.join(format!("index-{}", self.session)).is_file() {
            return;
        }
        let mut c = self.ours();
        c.args(["ls-files", "-z"]);
        let Ok(out) = output(c, b"") else { return };
        for name in words(out) {
            if !self.whole {
                self.watched.insert(name.clone());
            }
            self.known.insert(name);
        }
    }

    fn feed<'a>(&self, names: impl Iterator<Item = &'a str>) -> Result<(), String> {
        let mut input = Vec::new();
        for name in names {
            input.extend_from_slice(name.as_bytes());
            input.push(0);
        }
        let mut c = self.ours();
        c.args(["update-index", "--add", "--remove", "--replace", "-z", "--stdin"]);
        output(c, &input).map(|_| ())
    }

    fn tree(&self) -> Result<State, String> {
        let mut c = self.ours();
        c.arg("write-tree");
        output(c, b"").map(line)
    }

    /// The files as they are now.
    fn record(&mut self) -> Result<State, String> {
        let mut now: BTreeSet<String> = self.watched.clone();
        if self.whole {
            let mut c = git(&self.root);
            c.args(["ls-files", "-co", "--exclude-standard", "-z"]);
            now.extend(words(output(c, b"")?).into_iter().filter(|n| {
                let path = self.root.join(n);
                std::fs::symlink_metadata(&path).is_ok_and(|m| (m.is_file() && m.len() <= MAX_FILE) || m.file_type().is_symlink())
                    && !blablador_models::shell::secret(&path)
            }));
        }
        // One recorded before and gone since is fed too, so it is taken out. One that is still there but no longer
        // recorded (it grew too big) stays as it was, in every state alike.
        let gone: Vec<String> = self.known.difference(&now).filter(|n| std::fs::symlink_metadata(self.root.join(n)).is_err()).cloned().collect();
        self.feed(now.iter().chain(&gone).map(String::as_str))?;
        self.known.extend(now);
        self.known.retain(|n| !gone.contains(n));
        self.tree()
    }

    fn reference(&self) -> String {
        format!("refs/bla/{}", self.session)
    }

    /// Holds on to states: git removes what nothing refers to.
    fn keep(&self, states: &[&State]) -> Result<(), String> {
        let mut c = self.ours();
        c.args(["rev-parse", "-q", "--verify", &self.reference()]);
        let mut last = output(c, b"").map(line).unwrap_or_default();
        for state in states {
            let mut c = self.ours();
            c.args(["commit-tree", state, "-m", "bla"]);
            if !last.is_empty() {
                c.args(["-p", &last]);
            }
            last = output(c, b"").map(line)?;
        }
        let mut c = self.ours();
        c.args(["update-ref", &self.reference(), &last]);
        output(c, b"").map(|_| ())
    }

    /// Another session holds on to what this one does (a fork).
    pub fn share(&self, session: &str) {
        let mut c = self.ours();
        c.args(["update-ref", &format!("refs/bla/{session}"), &self.reference()]);
        let _ = output(c, b"");
    }

    fn entries(&self, state: &str) -> Result<HashMap<String, Entry>, String> {
        let mut c = self.ours();
        c.args(["ls-tree", "-r", "-z", state]);
        Ok(words(output(c, b"")?)
            .into_iter()
            .filter_map(|l| {
                let (meta, name) = l.split_once('\t')?;
                let mut meta = meta.split(' ');
                Some((name.to_string(), (meta.next()?.to_string(), meta.nth(1)?.to_string())))
            })
            .collect())
    }

    /// What taking back `undo` (newest first) and then making `redo` (oldest first) again does to the files as they are.
    pub fn plan(&mut self, undo: &[(State, State)], redo: &[(State, State)]) -> Result<Plan, String> {
        if undo.is_empty() && redo.is_empty() {
            return Ok(Plan::default());
        }
        self.prepare()?;
        let mut seen: HashMap<String, HashMap<String, Entry>> = HashMap::new();
        for state in undo.iter().chain(redo).flat_map(|(a, b)| [a, b]) {
            if !seen.contains_key(state) {
                let entries = self.entries(state).map_err(|_| "the files from then are no longer kept".to_string())?;
                seen.insert(state.clone(), entries);
            }
        }
        let differ = |a: &State, b: &State| -> Vec<String> {
            let (a, b) = (&seen[a], &seen[b]);
            a.keys().chain(b.keys()).filter(|n| a.get(*n) != b.get(*n)).cloned().collect()
        };
        let mut files: BTreeMap<String, State> = BTreeMap::new();
        // How bla left each file, by the newest change to it.
        let mut left: HashMap<String, State> = HashMap::new();
        for (from, to) in undo {
            for name in differ(from, to) {
                left.entry(name.clone()).or_insert_with(|| to.clone());
                files.insert(name, from.clone());
            }
        }
        for (from, to) in redo {
            for name in differ(from, to) {
                left.entry(name.clone()).or_insert_with(|| from.clone());
                files.insert(name, to.clone());
            }
        }
        // Compare with the files as they are now, without recording them: nothing is stored until the user says yes.
        let now: HashMap<String, Option<Entry>> = files.keys().map(|name| (name.clone(), self.current_entry(name))).collect();
        files.retain(|name, state| now.get(name).and_then(|entry| entry.as_ref()) != seen[state].get(name));
        let changed_since = files
            .keys()
            .filter(|name| now.get(*name).and_then(|entry| entry.as_ref()) != seen[&left[*name]].get(*name))
            .cloned()
            .collect();
        Ok(Plan { files, changed_since })
    }

    /// One file as it is now: its mode and blob id, or None when it is gone, a folder, or too large or secret to hold.
    fn current_entry(&self, name: &str) -> Option<Entry> {
        let path = self.root.join(name);
        let meta = std::fs::symlink_metadata(&path).ok()?;
        let mode = if meta.file_type().is_symlink() {
            "120000"
        } else if meta.is_file() {
            if meta.len() > MAX_FILE || blablador_models::shell::secret(&path) {
                return None;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 != 0 {
                    "100755"
                } else {
                    "100644"
                }
            }
            #[cfg(not(unix))]
            {
                "100644"
            }
        } else {
            return None;
        };
        let bytes = if mode == "120000" {
            let target = std::fs::read_link(&path).ok()?;
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt;
                target.as_os_str().as_bytes().to_vec()
            }
            #[cfg(not(unix))]
            {
                target.to_string_lossy().as_bytes().to_vec()
            }
        } else {
            std::fs::read(&path).ok()?
        };
        let mut c = self.ours();
        c.args(["hash-object", "--no-filters", "--stdin"]);
        let id = output(c, &bytes).ok()?;
        Some((mode.to_string(), line(id)))
    }

    /// Puts the files back. Everything is read before anything is written, so files that cannot all be had change nothing.
    /// Gives the states before and after, for the log.
    pub fn apply(&mut self, plan: &Plan) -> (Option<(State, State)>, Result<(), String>) {
        let prepared = (|| -> Result<Vec<(PathBuf, Option<(String, Vec<u8>)>)>, String> {
            let mut wanted: Vec<(PathBuf, Option<(String, Vec<u8>)>)> = Vec::new();
            let mut states: HashMap<&State, HashMap<String, Entry>> = HashMap::new();
            for (name, state) in &plan.files {
                if !states.contains_key(state) {
                    states.insert(state, self.entries(state)?);
                }
                let path = self.root.join(name);
                // A folder on the way that became a link must not lead a write out of the project.
                if !util::inside(&self.root, path.parent().unwrap_or(&self.root)) {
                    return Err(format!("{name} now leads outside the project; nothing was changed"));
                }
                let content = match states[state].get(name) {
                    Some((mode, blob)) => {
                        let mut c = self.ours();
                        c.args(["cat-file", "blob", blob]);
                        Some((mode.clone(), output(c, b"").map_err(|_| format!("{name} as it was is no longer kept; nothing was changed"))?))
                    }
                    None => None,
                };
                wanted.push((path, content));
            }
            Ok(wanted)
        })();
        let wanted = match prepared {
            Ok(w) => w,
            Err(e) => return (None, Err(e)),
        };
        // These are about to be written, so what they hold now belongs in the record: otherwise the change could not be
        // taken back later.
        for name in plan.files.keys() {
            let path = self.root.join(name);
            let fits = std::fs::symlink_metadata(&path).map_or(true, |m| m.len() <= MAX_FILE)
                && !blablador_models::shell::secret(&path);
            if fits && self.watched.insert(name.clone()) {
                self.known.insert(name.clone());
            }
        }
        let from = match self.record() {
            Ok(state) => state,
            Err(e) => return (None, Err(e)),
        };
        let mut failed = Vec::new();
        for (path, content) in &wanted {
            let done = match content {
                Some((mode, bytes)) => put(path, mode, bytes),
                None => remove(path, &self.root),
            };
            if let Err(e) = done {
                failed.push(format!("{}: {e}", path.display()));
            }
        }
        let to = match self.record() {
            Ok(state) => state,
            Err(e) => return (None, Err(e)),
        };
        let kept = self.keep(&[&from, &to]);
        self.turn_over();
        let changed = (from != to).then_some((from, to));
        if !failed.is_empty() {
            return (changed, Err(format!("not every file could be put back: {}", failed.join("; "))));
        }
        (changed, kept)
    }
}

/// Writes a file as it was, through a temporary one, keeping who may read it.
fn put(path: &Path, mode: &str, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_file_name(format!(".bla-{}", util::random_hex(8)));
    #[cfg(unix)]
    if mode == "120000" {
        use std::os::unix::ffi::OsStrExt;
        std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(bytes), &tmp)?;
        return std::fs::rename(&tmp, path);
    }
    std::fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let was = std::fs::symlink_metadata(path).ok().filter(|m| m.is_file()).map(|m| m.permissions().mode() & 0o777);
        let run = 0o111;
        let bits = match (was, mode == "100755") {
            (Some(was), true) => was | (was & 0o444) >> 2,
            (Some(was), false) => was & !run,
            (None, true) => 0o755,
            (None, false) => 0o644,
        };
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(bits))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Removes a file, and the folders that leaves empty.
fn remove(path: &Path, root: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    for dir in path.ancestors().skip(1).take_while(|d| *d != root) {
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
    }
    Ok(())
}

fn store_command(store: &Path) -> Command {
    let mut c = git(store);
    c.env("GIT_DIR", store);
    c
}

/// Lets go of the files a deleted session changed.
pub fn forget(session: &str) {
    for store in std::fs::read_dir(stores()).into_iter().flatten().flatten().map(|e| e.path()) {
        let _ = std::fs::remove_file(store.join(format!("index-{session}")));
        let mut c = store_command(&store);
        c.args(["update-ref", "-d", &format!("refs/bla/{session}")]);
        let _ = output(c, b"");
    }
}

/// Once a day, in the background: lets go of what has not changed for a month, and has git tidy up.
pub fn tidy() {
    std::thread::spawn(|| {
        for store in std::fs::read_dir(stores()).into_iter().flatten().flatten().map(|e| e.path()) {
            let mark = store.join("tidied");
            let age = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|m| SystemTime::now().duration_since(m).ok());
            if age(&mark).is_some_and(|a| a < Duration::from_secs(24 * 3600)) || !store.join("HEAD").is_file() {
                continue;
            }
            let _ = std::fs::write(&mark, "");
            let mut c = store_command(&store);
            c.args(["for-each-ref", "--format=%(refname) %(committerdate:unix)", "refs/bla"]);
            let now = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            for l in output(c, b"").map(line).unwrap_or_default().lines() {
                let Some((name, at)) = l.rsplit_once(' ') else { continue };
                if at.parse::<u64>().is_ok_and(|at| now.saturating_sub(at) > KEEP.as_secs()) {
                    let mut c = store_command(&store);
                    c.args(["update-ref", "-d", name]);
                    let _ = output(c, b"");
                }
            }
            for index in std::fs::read_dir(&store).into_iter().flatten().flatten().map(|e| e.path()) {
                if index.file_name().is_some_and(|n| n.to_string_lossy().starts_with("index-")) && age(&index).is_some_and(|a| a > KEEP) {
                    let _ = std::fs::remove_file(index);
                }
            }
            // What another bla is recording right now is not referred to yet, so nothing from today is removed.
            let mut c = store_command(&store);
            c.args(["gc", "-q", "--prune=1.day.ago"]);
            let _ = output(c, b"");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(repository: bool) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bla-files-{}", util::random_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        if repository {
            let mut c = git(&dir);
            c.args(["init", "-q"]);
            output(c, b"").unwrap();
        }
        dir
    }

    fn has_git() -> bool {
        Command::new("git").arg("--version").output().is_ok()
    }

    fn read(dir: &Path, name: &str) -> Option<String> {
        std::fs::read_to_string(dir.join(name)).ok()
    }

    #[test]
    fn what_a_command_did_is_taken_back_and_what_the_user_did_stays() {
        if !has_git() {
            return;
        }
        let dir = folder(true);
        std::fs::write(dir.join("a.txt"), "one\r\n").unwrap();
        std::fs::write(dir.join("gone.txt"), "still needed").unwrap();
        std::fs::write(dir.join("mine.txt"), "draft").unwrap();
        std::fs::write(dir.join(".gitignore"), "build/\n").unwrap();
        // Attributes that would change what is stored, were they followed.
        std::fs::write(dir.join(".gitattributes"), "* text=auto\n").unwrap();
        let mut f = Files::open(&dir, &format!("t-{}", util::random_hex(6)));
        // As `bash` would: it changes, removes and makes files without naming them.
        f.before(None);
        std::fs::write(dir.join("a.txt"), "two").unwrap();
        std::fs::remove_file(dir.join("gone.txt")).unwrap();
        std::fs::create_dir_all(dir.join("new/deep")).unwrap();
        std::fs::write(dir.join("new/deep/b.txt"), "made").unwrap();
        std::fs::create_dir_all(dir.join("build")).unwrap();
        std::fs::write(dir.join("build/out"), "ignored").unwrap();
        let first = f.after().expect("it changed something");
        assert!(f.off().is_none(), "{:?}", f.off());
        f.before(None);
        assert_eq!(f.after(), None, "a command that changed nothing leaves nothing");
        f.turn_over();
        // The user, between two answers.
        std::fs::write(dir.join("mine.txt"), "finished").unwrap();
        f.before(Some(&dir.join("a.txt")));
        std::fs::write(dir.join("a.txt"), "three").unwrap();
        let second = f.after().unwrap();
        f.turn_over();

        let plan = f.plan(&[second.clone(), first.clone()], &[]).unwrap();
        assert_eq!(plan.names(), ["a.txt", "gone.txt", "new/deep/b.txt"]);
        assert!(plan.changed_since.is_empty());
        let (_, applied) = f.apply(&plan);
        applied.unwrap();
        assert_eq!(read(&dir, "a.txt").as_deref(), Some("one\r\n"), "byte for byte");
        assert_eq!(read(&dir, "gone.txt").as_deref(), Some("still needed"));
        assert!(!dir.join("new").exists(), "with the folders it made");
        assert_eq!(read(&dir, "mine.txt").as_deref(), Some("finished"), "not bla's to take back");
        assert_eq!(read(&dir, "build/out").as_deref(), Some("ignored"));

        // And there again, to the first change only.
        let plan = f.plan(&[], &[first]).unwrap();
        let (_, applied) = f.apply(&plan);
        applied.unwrap();
        assert_eq!((read(&dir, "a.txt").as_deref(), read(&dir, "gone.txt"), read(&dir, "new/deep/b.txt").as_deref()), (Some("two"), None, Some("made")));
        // The project's own repository saw none of it.
        let mut c = git(&dir);
        c.args(["for-each-ref"]);
        assert_eq!(line(output(c, b"").unwrap()), "");
        assert!(!dir.join(".git/index").exists(), "not even its index");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_changed_again_by_someone_else_is_named_before_it_is_lost() {
        if !has_git() {
            return;
        }
        let dir = folder(true);
        std::fs::write(dir.join("a.txt"), "one").unwrap();
        let mut f = Files::open(&dir, &format!("t-{}", util::random_hex(6)));
        f.before(None);
        std::fs::write(dir.join("a.txt"), "two").unwrap();
        std::fs::write(dir.join("b.txt"), "made").unwrap();
        let change = f.after().unwrap();
        std::fs::write(dir.join("a.txt"), "by hand").unwrap();
        // Already as it would be: nothing to do for it.
        std::fs::remove_file(dir.join("b.txt")).unwrap();
        let plan = f.plan(&[change], &[]).unwrap();
        assert_eq!((plan.names(), plan.changed_since.clone()), (vec!["a.txt"], vec!["a.txt".to_string()]));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A session opened again still knows what its index holds: a file deleted while bla was closed is taken out.
    #[test]
    fn a_reopened_session_knows_what_it_recorded_before() {
        if !has_git() {
            return;
        }
        let dir = folder(true);
        std::fs::write(dir.join("a.txt"), "one").unwrap();
        let id = format!("t-{}", util::random_hex(6));
        {
            let mut f = Files::open(&dir, &id);
            f.before(None);
            std::fs::write(dir.join("a.txt"), "two").unwrap();
            let _ = f.after().unwrap();
            f.turn_over();
        }
        std::fs::remove_file(dir.join("a.txt")).unwrap();
        let mut again = Files::open(&dir, &id);
        again.before(None);
        std::fs::write(dir.join("a.txt"), "again").unwrap();
        let later = again.after().unwrap();
        let plan = again.plan(&[later], &[]).unwrap();
        let (_, applied) = again.apply(&plan);
        applied.unwrap();
        assert_eq!(read(&dir, "a.txt"), None, "it is gone as it was before bla made it");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Merely planning a change does not add its files to what is watched, nor write them into the store.
    #[test]
    fn planning_does_not_record_anything() {
        if !has_git() {
            return;
        }
        let dir = folder(true);
        std::fs::write(dir.join("a.txt"), "one").unwrap();
        let mut f = Files::open(&dir, &format!("t-{}", util::random_hex(6)));
        f.before(Some(&dir.join("a.txt")));
        std::fs::write(dir.join("a.txt"), "two").unwrap();
        let change = f.after().unwrap();
        f.watched.clear();
        let plan = f.plan(&[change], &[]).unwrap();
        assert_eq!(plan.names(), ["a.txt"]);
        assert!(f.watched.is_empty(), "planning added a file to what is watched");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn outside_a_repository_only_what_bla_writes_is_kept() {
        if !has_git() {
            return;
        }
        let dir = folder(false);
        std::fs::write(dir.join("a.txt"), "one").unwrap();
        std::fs::write(dir.join("other.txt"), "x").unwrap();
        let mut f = Files::open(&dir, &format!("t-{}", util::random_hex(6)));
        f.before(Some(&dir.join("a.txt")));
        std::fs::write(dir.join("a.txt"), "two").unwrap();
        std::fs::write(dir.join("other.txt"), "y").unwrap();
        f.before(Some(&dir.join("sub/new.txt")));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/new.txt"), "made").unwrap();
        let change = f.after().unwrap();
        assert!(f.off().is_none(), "{:?}", f.off());
        let plan = f.plan(&[change], &[]).unwrap();
        assert_eq!(plan.names(), ["a.txt", "sub/new.txt"], "a home folder may hold anything");
        let (_, applied) = f.apply(&plan);
        applied.unwrap();
        assert_eq!((read(&dir, "a.txt").as_deref(), read(&dir, "other.txt").as_deref()), (Some("one"), Some("y")));
        assert!(!dir.join("sub").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_stays_one_and_a_link_out_of_the_project_is_not_followed() {
        if !has_git() {
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let dir = folder(true);
        let away = folder(false);
        std::fs::write(dir.join("run.sh"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(dir.join("run.sh"), std::fs::Permissions::from_mode(0o750)).unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/a.txt"), "one").unwrap();
        let mut f = Files::open(&dir, &format!("t-{}", util::random_hex(6)));
        f.before(None);
        std::fs::remove_file(dir.join("run.sh")).unwrap();
        let program = f.after().unwrap();
        f.before(None);
        std::fs::write(dir.join("sub/a.txt"), "two").unwrap();
        let text = f.after().unwrap();
        let plan = f.plan(&[program], &[]).unwrap();
        let (_, applied) = f.apply(&plan);
        applied.unwrap();
        assert!(std::fs::metadata(dir.join("run.sh")).unwrap().permissions().mode() & 0o111 != 0);

        std::fs::remove_dir_all(dir.join("sub")).unwrap();
        std::os::unix::fs::symlink(&away, dir.join("sub")).unwrap();
        let plan = f.plan(&[text], &[]).unwrap();
        let (changed, refused) = f.apply(&plan);
        assert!(refused.is_err(), "{refused:?} {changed:?}");
        assert!(!away.join("a.txt").exists());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(away);
    }
}
