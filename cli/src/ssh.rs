//! Working on another machine over SSH: `bla --ssh HOST:PATH`.
//!
//! bla, the conversation and the API key stay here. Files are read, written and searched there, and commands run there,
//! with nothing installed on the other machine but a POSIX shell. The user's own `ssh` program makes the connection, so
//! their `~/.ssh/config`, keys, jump hosts and one-time codes work as they do in a terminal: bla never sees a password.
//! The first connection is made before the chat opens, where ssh can ask; what follows shares it (ControlMaster).
//!
//! - [`Remote`] is the connection, and a [`Place`] for the file and search tools.
//! - A command runs through a small process of bla's own ([`run`]). The far side holds on to the connection while it
//!   works: when that goes (the job is stopped, bla ends, the network drops), it stops the command and all it started.
//! - A command and what is written to a file go over the connection, never on a command line there, where others on a
//!   shared machine could read them. Names of files do show there for a moment.

use crate::util;
use blablador_engine::place::{overrides, Place, Stat};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

/// Tells a helper agent which machine its conversation works on: `HOST:PATH`.
pub const ENV: &str = "BLA_SSH";
/// Extra options for ssh, separated by spaces, for what `~/.ssh/config` cannot say (tests give a config of their own).
const ENV_OPTIONS: &str = "BLA_SSH_OPTIONS";
/// The argument that makes bla the process a command runs through.
pub const PROCESS_ARG: &str = "__ssh";

/// How long one file operation may take.
const PATIENCE: Duration = Duration::from_secs(60);
/// The most files a search looks at on the other side.
const MOST_FILES: usize = 100_000;

pub struct Remote {
    /// As ssh takes it: `user@host`, or a name from `~/.ssh/config`.
    pub host: String,
    /// The project folder there.
    pub root: PathBuf,
    home: PathBuf,
    /// What `uname -sm` says there.
    pub system: String,
}

static ACTIVE: OnceLock<Arc<Remote>> = OnceLock::new();

/// The machine this bla works on, when it is another one.
pub fn active() -> Option<Arc<Remote>> {
    ACTIVE.get().cloned()
}

/// The folder on this computer that something started here gets: the project's own, unless that is on another machine.
pub fn here(project: &Path) -> PathBuf {
    match active() {
        Some(_) => std::env::current_dir().unwrap_or_else(|_| util::home()),
        None => project.to_path_buf(),
    }
}

/// `HOST:PATH` or `HOST` (its home folder).
fn parse(target: &str) -> std::result::Result<(String, String), String> {
    let (host, path) = match target.strip_prefix("ssh://") {
        Some(rest) => rest.split_once('/').map_or((rest, String::new()), |(h, p)| (h, format!("/{p}"))),
        None => target.split_once(':').map_or((target, String::new()), |(h, p)| (h, p.to_string())),
    };
    // A name that starts with a dash would be read as an option, and some options run programs.
    let sound = |c: char| c.is_alphanumeric() || "@._-%+".contains(c);
    if host.is_empty() || host.starts_with('-') || !host.chars().all(sound) {
        return Err(format!("{target}: give a host as ssh takes it, and a folder there: user@host:path"));
    }
    Ok((host.to_string(), path))
}

/// One shell word, whatever is in it.
pub(crate) fn word(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn path_word(path: &Path) -> String {
    word(&path.to_string_lossy())
}

/// Where the shared connection's socket is. Its path must be short, and only this user may reach it.
fn socket(host: &str) -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    use sha2::{Digest, Sha256};
    let name: String = Sha256::digest(host.as_bytes()).iter().take(6).map(|b| format!("{b:02x}")).collect();
    let mut dir = util::bla_home().join("ssh");
    if dir.as_os_str().len() > 70 {
        // A long BLA_HOME: a folder of this user's in the temporary one, named after it.
        let of: String = Sha256::digest(dir.to_string_lossy().as_bytes()).iter().take(6).map(|b| format!("{b:02x}")).collect();
        dir = PathBuf::from("/tmp").join(format!("bla-ssh-{of}"));
    }
    let made = std::fs::create_dir_all(&dir).is_ok();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Somebody else's folder of that name cannot be narrowed, and is not used.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).ok()?;
        if std::fs::symlink_metadata(&dir).ok()?.file_type().is_symlink() {
            return None;
        }
    }
    made.then(|| dir.join(name))
}

/// `ssh` to this host, sharing one connection. `ask`: it may ask the user for a password or a code.
fn ssh(host: &str, ask: bool) -> Command {
    let mut c = Command::new("ssh");
    for name in util::SECRET_ENV {
        c.env_remove(name);
    }
    if let Ok(options) = std::env::var(ENV_OPTIONS) {
        c.args(options.split_whitespace());
    }
    if let Some(socket) = socket(host) {
        c.args(["-o", "ControlMaster=auto", "-o", "ControlPersist=600", "-o"]).arg(format!("ControlPath={}", socket.display()));
    }
    if !ask {
        c.args(["-o", "BatchMode=yes"]);
    }
    // Neither the user's agent nor their screen is lent to the other machine by this.
    c.args(["-T", "-a", "-x", "-o", "ConnectTimeout=20", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=4", "--", host]);
    c
}

impl Remote {
    /// Connects, asking the user in the terminal if ssh needs to, and finds the folder there.
    pub fn connect(target: &str, ask: bool) -> std::result::Result<Arc<Remote>, String> {
        let (host, path) = parse(target)?;
        // `~` is that machine's; a path from its home folder is what ssh and scp take as well.
        let dir = match path.strip_prefix("~/").or((path == "~").then_some("")).unwrap_or(&path) {
            "" => "\"$HOME\"".to_string(),
            p => word(p),
        };
        let script = format!("cd && cd {dir} && pwd -P && (cd && pwd -P) && uname -sm");
        let mut c = ssh(&host, ask);
        c.arg(script).stdout(Stdio::piped());
        if ask {
            c.stdin(Stdio::inherit()).stderr(Stdio::inherit());
        } else {
            c.stdin(Stdio::null()).stderr(Stdio::piped());
        }
        let out = c.output().map_err(|e| format!("could not start ssh: {e}"))?;
        let said = String::from_utf8_lossy(&out.stdout).to_string();
        let lines: Vec<&str> = said.lines().rev().take(3).collect();
        let ([system, home, root], true) = (lines.as_slice(), out.status.success()) else {
            let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(format!("could not open {target} over ssh{}", if why.is_empty() { ".".into() } else { format!(": {why}") }));
        };
        Ok(Arc::new(Remote { host, root: PathBuf::from(root), home: PathBuf::from(home), system: system.to_string() }))
    }

    /// Makes this the machine bla works on, for the rest of the process and the agents it starts.
    pub fn activate(self: &Arc<Remote>) {
        std::env::set_var(ENV, self.target());
        let _ = ACTIVE.set(self.clone());
    }

    /// As `--ssh` takes it.
    pub fn target(&self) -> String {
        format!("{}:{}", self.host, self.root.display())
    }

    /// Runs a script of bla's there and gives what it wrote. `input` goes to its stdin.
    pub fn script(&self, script: &str, input: &[u8]) -> Result<Vec<u8>> {
        let mut c = ssh(&self.host, false);
        c.arg(format!("exec sh -c {}", word(script)));
        let done = util::run(c, input, PATIENCE, &std::sync::atomic::AtomicBool::new(false))?;
        if done.timed_out {
            return Err(Error::new(ErrorKind::TimedOut, format!("{} did not answer in {} s", self.host, PATIENCE.as_secs())));
        }
        match done.code {
            Some(0) => Ok(done.stdout),
            // ssh's own failure, not the script's.
            Some(255) => Err(Error::new(
                ErrorKind::NotConnected,
                format!("no connection to {}: {}. /ssh connects again.", self.host, String::from_utf8_lossy(&done.stderr).trim()),
            )),
            _ => Err(Error::other(String::from_utf8_lossy(&done.stderr).trim().to_string())),
        }
    }
}

fn missing(path: &Path) -> Error {
    Error::new(ErrorKind::NotFound, format!("No such file or directory: {}", path.display()))
}

impl Place for Remote {
    fn stat(&self, path: &Path) -> Result<Stat> {
        let p = path_word(path);
        let out = self.script(&format!("if [ -d {p} ]; then echo d 0; elif [ -f {p} ]; then echo f $(wc -c < {p}); elif [ -e {p} ]; then echo o 0; else echo n 0; fi"), b"")?;
        let out = String::from_utf8_lossy(&out);
        let (kind, len) = out.trim().split_once(' ').unwrap_or(("n", ""));
        if kind == "n" {
            return Err(missing(path));
        }
        Ok(Stat { is_dir: kind == "d", is_file: kind == "f", len: len.trim().parse().unwrap_or(0) })
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>> {
        self.script(&format!("exec cat < {}", path_word(path)), b"")
    }

    fn list(&self, path: &Path) -> Result<Vec<(String, bool)>> {
        // `-L`: a link to a folder is a folder, as it is here. A missing folder is an error, not the home folder's list.
        let out = self.script(&format!("cd {} || exit 1; ls -1ApL 2>/dev/null || ls -1Ap", path_word(path)), b"")?;
        Ok(String::from_utf8_lossy(&out).lines().map(|l| l.strip_suffix('/').map_or((l.to_string(), false), |d| (d.to_string(), true))).collect())
    }

    fn write(&self, root: &Path, path: &Path, contents: &[u8]) -> Result<()> {
        let dir = path.parent().unwrap_or(root);
        let tmp = path.with_file_name(format!(".bla-{}", util::random_hex(8)));
        // The permission check here saw only the name. Only there can it be seen that a folder on the way is a link, and a
        // path that says it is in the project must be. The deepest existing folder is checked before anything is made.
        let inside = if path.starts_with(root) {
            format!(
                "r=$(cd {} && pwd -P) || exit 1; [ -n \"$r\" ] || exit 1; a={}; while [ ! -d \"$a\" ] && [ \"$a\" != / ]; do a=$(dirname \"$a\"); done; d=$(cd \"$a\" && pwd -P) || exit 1; case \"$d/\" in \"$r\"/*) ;; *) echo \"it leads out of the project, to $d\" >&2; exit 1;; esac; ",
                path_word(root),
                path_word(dir)
            )
        } else {
            String::new()
        };
        let (p, t) = (path_word(path), path_word(&tmp));
        // The copy first, for the permissions; then the contents into it, and in one step to its place. Counted, since a
        // connection that breaks looks like the end of the file.
        self.script(
            &format!(
                "{inside}mkdir -p {d} && cd {d} || exit 1; if [ -f {p} ]; then cp -p {p} {t} || exit 1; fi; cat > {t} && [ $(wc -c < {t}) -eq {len} ] && mv -f {t} {p} || {{ rm -f {t}; exit 1; }}",
                d = path_word(dir),
                len = contents.len()
            ),
            contents,
        )
        .map(|_| ())
    }

    fn walk(&self, root: &Path, globs: &[&str]) -> std::result::Result<Vec<(PathBuf, SystemTime)>, String> {
        let wanted = overrides(root, globs)?;
        // As git sees them where it can say; elsewhere everything but hidden folders and files.
        let script = format!(
            "cd {} || exit 1; {{ git ls-files -co --exclude-standard -z 2>/dev/null | grep -qz . 2>/dev/null && git ls-files -co --exclude-standard -z \
             || find . -name '.?*' -prune -o -type f -print0; }} | if stat -c %Y . >/dev/null 2>&1; then xargs -0 stat -c '%Y %n' 2>/dev/null; else xargs -0 stat -f '%m %N' 2>/dev/null; fi | head -n {MOST_FILES}",
            path_word(root)
        );
        let out = self.script(&script, b"").map_err(|e| e.to_string())?;
        let hidden = |name: &str| name.split('/').any(|part| part.starts_with('.'));
        Ok(String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(at, name)| (at, name.trim_start_matches("./")))
            .filter(|(_, name)| !hidden(name) || wanted.is_some())
            .map(|(at, name)| (root.join(name), SystemTime::UNIX_EPOCH + Duration::from_secs(at.parse().unwrap_or(0))))
            .filter(|(path, _)| wanted.as_ref().is_none_or(|o| o.matched(path, false).is_whitelist()))
            .collect())
    }

    /// grep there says which files are worth sending over. It reads the pattern as Perl does, close to Rust; where it cannot,
    /// every file is looked at here.
    fn narrow(&self, files: Vec<PathBuf>, pattern: &str, ignore_case: bool) -> Vec<PathBuf> {
        // A pattern across lines, or one whose meaning grep (PCRE, ASCII by default) reads differently from the Rust
        // regex that filters afterwards, would lose files: look at all of them here instead.
        let unicode = ["\\w", "\\W", "\\d", "\\D", "\\s", "\\S", "\\b", "\\B", "\\p", "\\P"];
        if files.len() < 2 || pattern.contains("\\n") || pattern.contains("(?") || unicode.iter().any(|c| pattern.contains(c)) {
            return files;
        }
        let mut input = Vec::new();
        for f in &files {
            input.extend_from_slice(f.to_string_lossy().as_bytes());
            input.push(0);
        }
        // A grep error (exit 2) must not look like "no file matched": say so with a sentinel, and look at all files here.
        let mark = format!("bla-narrow-{}", util::random_hex(8));
        let script = format!(
            "echo a | grep -qP a 2>/dev/null || exit 9; xargs -0 sh -c 'p=$1; shift; grep -lZP{} -e \"$p\" -- /dev/null \"$@\" || {{ [ $? -eq 1 ] || printf \"\\000%s\\000\" {}; }}' _ {}; exit 0",
            if ignore_case { "i" } else { "" },
            word(&mark),
            word(pattern)
        );
        let Ok(out) = self.script(&script, &input) else { return files };
        let bad = format!("\0{mark}\0");
        if out.windows(bad.len()).any(|w| w == bad.as_bytes()) {
            return files;
        }
        let found: std::collections::HashSet<PathBuf> = out.split(|b| *b == 0).filter(|n| !n.is_empty()).map(|n| PathBuf::from(String::from_utf8_lossy(n).to_string())).collect();
        files.into_iter().filter(|f| found.contains(f)).collect()
    }

    fn read_some(&self, files: &[PathBuf], most: u64) -> Result<Vec<Option<Vec<u8>>>> {
        let list: Vec<String> = files.iter().map(|f| path_word(f)).collect();
        // Each file's length on a line, then its bytes; a dash for one that is left out.
        let script = format!(
            "for f in {}; do n=$(wc -c < \"$f\" 2>/dev/null) && [ \"$n\" -le {most} ] && n=$((n)) && echo \"$n\" && head -c \"$n\" < \"$f\" || echo -; done",
            list.join(" ")
        );
        let out = self.script(&script, b"")?;
        let mut rest = out.as_slice();
        Ok(files
            .iter()
            .map(|_| {
                let end = rest.iter().position(|b| *b == b'\n')?;
                let length = std::str::from_utf8(&rest[..end]).ok()?.trim().parse::<usize>().ok();
                rest = &rest[end + 1..];
                let length = length?;
                let (one, after) = rest.split_at(length.min(rest.len()));
                rest = after;
                Some(one.to_vec())
            })
            .collect())
    }

    fn together(&self) -> usize {
        50
    }

    /// bla itself, which reads the command from its input and runs it there.
    fn command_line(&self, command: &str, cwd: &Path, left: Option<&Path>) -> Option<String> {
        let exe = util::own_exe()?;
        if cfg!(windows) {
            // cmd.exe has no here-document: the command goes into a file of this user's that bla reads on stdin.
            let dir = util::bla_home().join("ssh");
            let _ = std::fs::create_dir_all(&dir);
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for e in entries.flatten() {
                    let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|m| SystemTime::now().duration_since(m).ok());
                    if e.file_name().to_string_lossy().starts_with("cmd-") && old.is_some_and(|age| age > Duration::from_secs(3600)) {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
            let file = dir.join(format!("cmd-{}.txt", util::random_hex(12)));
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            use std::io::Write as _;
            options.open(&file).ok()?.write_all(command.as_bytes()).ok()?;
            let q = |text: &str| format!("\"{}\"", text.replace('"', ""));
            let left = left.map(|p| format!(" {}", q(&p.to_string_lossy()))).unwrap_or_default();
            return Some(format!(
                "set \"BLA_SSH_CMD_FILE={}\" && {} {PROCESS_ARG} {} {}{left} < \"{}\"",
                file.display(),
                q(&exe.to_string_lossy()),
                q(&self.host),
                q(&cwd.to_string_lossy()),
                file.display()
            ));
        }
        let end = format!("BLA_{}", util::random_hex(16));
        let left = left.map(|p| format!(" {}", path_word(p))).unwrap_or_default();
        Some(format!("exec {} {PROCESS_ARG} {} {}{left} <<'{end}'\n{command}\n{end}\n", path_word(&exe), word(&self.host), path_word(cwd)))
    }

    fn resolve(&self, cwd: &Path, path: &str) -> PathBuf {
        let path = path.trim();
        let from_home = path.strip_prefix("~/").or((path == "~").then_some(""));
        util::resolve(if from_home.is_some() { &self.home } else { cwd }, from_home.unwrap_or(path))
    }
}

/// What runs on the other side for a command. It gets the command on its stdin, `$1` bytes of it, and then holds on to
/// that stdin: its end means nobody is there any more. `$2`: the folder. `$3`: what marks the line with the last folder.
///
/// The command runs in a login shell, as in a terminal there (a cluster's `module` comes from it), in a session of its own
/// so that all it starts can be stopped with it. Its errors go with its output, in the order they were written.
const FAR: &str = r#"
exec 3<&0
c=$(head -c "$1" <&3; echo x); c=${c%x}
t=$(mktemp) || exit 125
if command -v bash >/dev/null 2>&1; then set -- "$1" "$2" "$3" bash -l; else set -- "$1" "$2" "$3" sh; fi
n=$1; d=$2; m=$3; shift 3
if command -v setsid >/dev/null 2>&1; then set -- setsid "$@"; elif command -v perl >/dev/null 2>&1; then set -- perl -e 'use POSIX; setsid(); exec @ARGV' "$@"; fi
q=$(printf %s "$d" | sed "s/'/'\\\\''/g")
printf 'echo $$ > %s\ncd '\''%s'\'' || exit 126\n%s\n__bla=$?; [ $__bla -eq 0 ] && printf '\''\\036%%s %%s\\n'\'' %s "$(pwd -P)"; exit $__bla\n' "$t" "$q" "$c" "$m" | "$@" -s 3<&- 2>&1 &
w=$!
{ while read -r x <&3; do :; done; p=$(cat "$t" 2>/dev/null); [ -n "$p" ] && { kill -TERM -"$p" 2>/dev/null || kill -TERM "$p"; sleep 2; kill -KILL -"$p" 2>/dev/null; }; } >/dev/null 2>&1 &
k=$!
wait $w; r=$?
exec 2>/dev/null
kill $k
rm -f "$t"
exit $r
"#;

/// `bla __ssh HOST DIR [FILE]`: runs the command on its stdin over there, and ends as it ends.
pub fn run(args: &[String]) -> ! {
    let code = (|| -> std::result::Result<i32, String> {
        let [host, dir, left @ ..] = args else { return Err("not for typing".into()) };
        let mut command = Vec::new();
        std::io::stdin().read_to_end(&mut command).map_err(|e| e.to_string())?;
        // The here-document's own last line break.
        command.pop();
        let mark = util::random_hex(16);
        let mut c = ssh(host, false);
        c.arg(format!("exec sh -c {} bla {} {} {}", word(FAR), command.len(), word(dir), mark));
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("could not start ssh: {e}"))?;
        let mut stdin = child.stdin.take().expect("piped");
        stdin.write_all(&command).and_then(|()| stdin.flush()).map_err(|e| format!("the connection broke: {e}"))?;
        let last = forward(child.stdout.take().expect("piped"), &mut std::io::stdout(), &mark);
        let status = child.wait().map_err(|e| e.to_string())?;
        // Held open until now: closing it is what stops the command there.
        drop(stdin);
        if let (Some(file), Some(folder)) = (left.first(), last) {
            let _ = std::fs::write(file, folder);
        }
        Ok(status.code().unwrap_or(1))
    })();
    std::process::exit(code.unwrap_or_else(|e| {
        eprintln!("{e}");
        255
    }))
}

/// Passes a command's output on as it comes, but for the line with the folder it ended in, which it gives back.
fn forward(mut from: impl Read, to: &mut impl Write, mark: &str) -> Option<String> {
    let start = format!("\u{1e}{mark} ").into_bytes();
    let (mut held, mut chunk) = (Vec::new(), [0u8; 8192]);
    loop {
        let n = match from.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        held.extend_from_slice(&chunk[..n]);
        // Kept back from where the line may have begun; everything before it goes on.
        let keep = held.iter().position(|b| *b == start[0]).filter(|&i| {
            let seen = &held[i..];
            seen.starts_with(&start) || start.starts_with(seen)
        });
        let ready = keep.unwrap_or(held.len());
        let _ = to.write_all(&held[..ready]).and_then(|()| to.flush());
        held.drain(..ready);
    }
    match held.strip_prefix(start.as_slice()) {
        Some(folder) => Some(String::from_utf8_lossy(folder).trim_end_matches('\n').to_string()),
        None => {
            let _ = to.write_all(&held).and_then(|()| to.flush());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_is_a_host_and_never_an_option() {
        assert_eq!(parse("me@login.example.org:work/x"), Ok(("me@login.example.org".into(), "work/x".into())));
        assert_eq!(parse("cluster"), Ok(("cluster".into(), String::new())));
        assert_eq!(parse("ssh://me@h/srv/x"), Ok(("me@h".into(), "/srv/x".into())));
        for bad in ["", ":x", "-oProxyCommand=touch x:y", "a b:c", "h;id:x", "$(id):x"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn output_goes_on_as_it_comes_without_the_line_that_is_not_part_of_it() {
        struct Pieces(Vec<Vec<u8>>);
        impl Read for Pieces {
            fn read(&mut self, to: &mut [u8]) -> Result<usize> {
                if self.0.is_empty() {
                    return Ok(0);
                }
                let piece = self.0.remove(0);
                to[..piece.len()].copy_from_slice(&piece);
                Ok(piece.len())
            }
        }
        let pass = |pieces: &[&str]| {
            let mut out = Vec::new();
            let last = forward(Pieces(pieces.iter().map(|p| p.as_bytes().to_vec()).collect()), &mut out, "abc");
            (String::from_utf8(out).unwrap(), last)
        };
        assert_eq!(pass(&["one\n", "two\n\u{1e}a", "bc /srv/x", " y\n"]), ("one\ntwo\n".into(), Some("/srv/x y".into())));
        assert_eq!(pass(&["no newline\u{1e}abc /srv\n"]), ("no newline".into(), Some("/srv".into())));
        assert_eq!(pass(&["a \u{1e}other", " mark\n"]), ("a \u{1e}other mark\n".into(), None), "someone else's control character stays");
        assert_eq!(pass(&["ends in one\u{1e}"]), ("ends in one\u{1e}".into(), None));
    }

    #[cfg(unix)]
    #[test]
    fn a_word_is_one_word_to_a_shell() {
        for text in ["plain", "it's", "a b\nc", "$(id) `id` \\", "'\\''"] {
            let out = Command::new("sh").arg("-c").arg(format!("printf %s {}", word(text))).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), text);
        }
    }

    /// Everything the tools do, on a real connection: `BLA_SSH_TEST=host:folder cargo test live_ssh -- --ignored`. The
    /// folder is made and removed.
    #[test]
    #[ignore = "needs a machine to reach over ssh"]
    fn live_ssh() {
        let target = std::env::var("BLA_SSH_TEST").expect("BLA_SSH_TEST=host:folder");
        let (host, folder) = parse(&target).unwrap();
        let home = Remote::connect(&host, false).unwrap();
        home.script(&format!("mkdir -p {f}/sub/.hid {f}/away && cd {f}/sub && git init -q . && printf 'ign\\n' > .gitignore && printf 'one two\\n' > 'a b.txt' && echo x > ign && ln -s ../away link", f = word(&folder)), b"").unwrap();
        let far = Remote::connect(&format!("{host}:{folder}/sub"), false).unwrap();
        let at = |name: &str| far.resolve(&far.root, name);

        assert!(far.is_dir(&far.root) && !far.exists(&at("none")));
        assert_eq!(far.read(&at("a b.txt")).unwrap(), b"one two\n");
        assert_eq!(far.read(&at("none")).unwrap_err().kind(), ErrorKind::Other);
        assert_eq!(far.stat(&at("a b.txt")).unwrap(), Stat { is_dir: false, is_file: true, len: 8 });
        let odd: Vec<u8> = (0..=255u8).cycle().take(300_000).collect();
        far.write(&far.root, &at("new/it's.bin"), &odd).unwrap();
        assert_eq!(far.read(&at("new/it's.bin")).unwrap(), odd, "every byte, whatever its name");
        far.script(&format!("chmod 750 {}", path_word(&at("a b.txt"))), b"").unwrap();
        far.write(&far.root, &at("a b.txt"), "fn main() {}\nüber\n".as_bytes()).unwrap();
        assert!(String::from_utf8_lossy(&far.script(&format!("ls -l {}", path_word(&at("a b.txt"))), b"").unwrap()).starts_with("-rwxr-x---"), "it stays a program");
        let out = far.write(&far.root, &at("link/x"), b"no").unwrap_err();
        assert!(out.to_string().contains("leads out of the project"), "{out}");
        assert!(!far.exists(&at("../away/x")));

        let names = |globs: &[&str]| {
            let mut n: Vec<String> = far.walk(&far.root, globs).unwrap().iter().map(|(p, _)| p.strip_prefix(&far.root).unwrap().display().to_string()).collect();
            n.sort();
            n
        };
        assert_eq!(names(&[]), ["a b.txt", "link", "new/it's.bin"], "as git sees them");
        assert_eq!(names(&["**/*.txt"]), ["a b.txt"]);
        let all: Vec<PathBuf> = ["a b.txt", "none", "new/it's.bin"].iter().map(|n| at(n)).collect();
        assert!(far.narrow(all.clone(), r"fn \w+", false).contains(&at("a b.txt")));
        let some = far.read_some(&all, 1000).unwrap();
        assert_eq!(some, [Some("fn main() {}\nüber\n".as_bytes().to_vec()), None, None], "too long and missing are left out, in order");
        assert_eq!(far.list(&far.root).unwrap().iter().find(|(n, _)| n == "new"), Some(&("new".into(), true)));
        assert_eq!(far.resolve(&far.root, "~/x"), home.root.join("x"), "its home, not this computer's");
        home.script(&format!("rm -rf {}", word(&folder)), b"").unwrap();
    }
}
