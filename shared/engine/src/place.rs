//! Where the files are that the file and search tools work on: this computer, unless the host says otherwise.
//!
//! A host that works on another machine (bla's `ssh` plugin) supplies a [Place] of its own, and the tools stay the same:
//! the model reads, edits and searches as it always does. Paths are the place's own.

use crate::util;
use std::io::Result;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    pub is_dir: bool,
    pub is_file: bool,
    pub len: u64,
}

pub trait Place: Send + Sync {
    /// What this path is. An error when there is nothing there.
    fn stat(&self, path: &Path) -> Result<Stat>;
    fn read(&self, path: &Path) -> Result<Vec<u8>>;
    /// The names in a folder, and whether each is a folder itself.
    fn list(&self, path: &Path) -> Result<Vec<(String, bool)>>;
    /// Replaces a file in one step, keeping its permissions, or creates it with the folders it needs. `root` is the project:
    /// a path inside it must not lead out of it through a link.
    fn write(&self, root: &Path, path: &Path, contents: &[u8]) -> Result<()>;
    /// The files under a folder the way git sees them, with when each last changed; optionally only those matching `globs`.
    fn walk(&self, root: &Path, globs: &[&str]) -> std::result::Result<Vec<(PathBuf, SystemTime)>, String>;
    /// Those of the files that may match a regular expression, where asking first saves reading them all.
    fn narrow(&self, files: Vec<PathBuf>, _pattern: &str, _ignore_case: bool) -> Vec<PathBuf> {
        files
    }
    /// The contents of several files, in order: None for one that cannot be read or is longer than `most`.
    fn read_some(&self, files: &[PathBuf], most: u64) -> Result<Vec<Option<Vec<u8>>>> {
        Ok(files.iter().map(|f| self.stat(f).ok().filter(|s| s.len <= most).and_then(|_| self.read(f).ok())).collect())
    }
    /// How many files to ask [Place::read_some] for at once.
    fn together(&self) -> usize {
        1
    }
    /// A path the model gave, from the working directory, with `~` as this place's home.
    fn resolve(&self, cwd: &Path, path: &str) -> PathBuf {
        util::resolve(cwd, path)
    }

    /// What the shell on this computer has to run so that a command runs at this place. None: the command itself. `left`: a
    /// file here that gets the folder a command that succeeded ended in.
    fn command_line(&self, _command: &str, _cwd: &Path, _left: Option<&Path>) -> Option<String> {
        None
    }

    fn exists(&self, path: &Path) -> bool {
        self.stat(path).is_ok()
    }
    fn is_dir(&self, path: &Path) -> bool {
        self.stat(path).is_ok_and(|s| s.is_dir)
    }
}

/// The globs as the walk takes them: a file one of them names is wanted even where git ignores it.
pub fn overrides(root: &Path, globs: &[&str]) -> std::result::Result<Option<ignore::overrides::Override>, String> {
    if globs.is_empty() {
        return Ok(None);
    }
    let mut o = ignore::overrides::OverrideBuilder::new(root);
    for g in globs {
        o.add(g).map_err(|e| format!("bad glob {g}: {e}"))?;
    }
    o.build().map(Some).map_err(|e| e.to_string())
}

/// This computer.
pub struct Here;

impl Place for Here {
    fn stat(&self, path: &Path) -> Result<Stat> {
        std::fs::metadata(path).map(|m| Stat { is_dir: m.is_dir(), is_file: m.is_file(), len: m.len() })
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn list(&self, path: &Path) -> Result<Vec<(String, bool)>> {
        Ok(std::fs::read_dir(path)?.flatten().map(|e| (e.file_name().to_string_lossy().to_string(), e.path().is_dir())).collect())
    }

    /// Links were already followed when the path was judged ([util::inside]), so `root` says nothing new here.
    fn write(&self, _root: &Path, path: &Path, contents: &[u8]) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let tmp = path.with_file_name(format!(".{name}.bla-{}", util::random_hex(6)));
        std::fs::write(&tmp, contents)?;
        if let Ok(meta) = std::fs::metadata(path) {
            let _ = std::fs::set_permissions(&tmp, meta.permissions());
        }
        std::fs::rename(&tmp, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    fn walk(&self, root: &Path, globs: &[&str]) -> std::result::Result<Vec<(PathBuf, SystemTime)>, String> {
        let mut builder = ignore::WalkBuilder::new(root);
        builder.hidden(true).git_ignore(true).git_global(true).git_exclude(true).ignore(true).parents(true).require_git(false);
        if let Some(wanted) = overrides(root, globs)? {
            builder.overrides(wanted);
        }
        let files = builder.build().flatten().filter(|e| e.file_type().is_some_and(|t| t.is_file())).map(|e| e.into_path());
        Ok(files.map(|f| (f.clone(), std::fs::metadata(&f).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH))).collect())
    }
}
