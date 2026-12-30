//! `/diff`: what changed in the project since the last commit, files git does not know yet included.
//!
//! For the user only: nothing of it goes to the model or into the conversation. It asks git, on the machine the chat works
//! on, and only looks: nothing is staged, and no program the project's own git settings name is run to show a difference.

use crate::llm::Message;
use crate::plugin::{CommandResult, CommandSpec, Ctx, Plugin};
use crate::util;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(30);
/// The most lines of changes shown, the longest line, and the most files listed.
const LINES: usize = 500;
const LINE_BYTES: usize = 500;
const LISTED: usize = 50;
/// How many new files are opened to show what is in them; the rest are only named.
const NEW_FILES: usize = 30;

/// For every git run. A file over 5 MB is said to differ, not shown.
const GIT: &[&str] = &["-c", "core.fsmonitor=false", "-c", "core.quotepath=false", "-c", "core.bigFileThreshold=5m", "-c", "diff.relative=false"];
/// For every difference: the numbers first, then the lines, the same whatever the user's git settings are.
const SHOW: &[&str] = &["diff", "--numstat", "--patch", "--no-color", "--no-ext-diff", "--no-textconv", "--src-prefix=a/", "--dst-prefix=b/"];

pub struct Diff;

impl Plugin for Diff {
    fn name(&self) -> &str {
        "diff"
    }
    fn description(&self) -> &str {
        "/diff: what changed in the project since the last commit, new files included"
    }
    fn commands(&self) -> Vec<CommandSpec> {
        vec![CommandSpec { name: "diff".into(), help: "what changed in the project since the last commit; /diff PATH for one file or folder".into() }]
    }
    fn command(&self, ctx: &Ctx, name: &str, args: &str, _messages: &mut Vec<Message>) -> Option<Result<CommandResult, String>> {
        (name == "diff").then(|| changes(ctx.session.cwd, args.trim(), ctx.cancel).map(CommandResult::Markdown))
    }
}

/// One changed file: its name, the lines added and removed (None: not text), and whether git knows it yet.
struct File {
    name: String,
    lines: Option<(usize, usize)>,
    new: bool,
}

fn changes(dir: &Path, path: &str, cancel: &AtomicBool) -> Result<String, String> {
    let deadline = Instant::now() + TIMEOUT;
    let top = match git(dir, &[args(&["rev-parse", "--show-toplevel"])], deadline, cancel) {
        Ok(said) => said[0].trim_end().to_string(),
        Err(e) if e.contains("not a git repository") => return Err("This folder is not in a git repository, so there is nothing to compare with.".into()),
        Err(e) => return Err(e),
    };
    // Before the first commit everything is new: compared with an empty tree.
    let (since, said) = match git(dir, &[args(&["rev-parse", "--verify", "HEAD"])], deadline, cancel) {
        Ok(head) => (head[0].trim().to_string(), "since the last commit"),
        Err(_) => (git(dir, &[args(&["hash-object", "-t", "tree", "--stdin"])], deadline, cancel)?[0].trim().to_string(), "and nothing committed yet"),
    };
    let mut known = args(SHOW);
    known.extend([since, "--".into()]);
    // `:/` is the whole repository, also from a folder inside it.
    let mut unknown = args(&["ls-files", "--others", "--exclude-standard", "--full-name", "-z", "--"]);
    for list in [&mut known, &mut unknown] {
        list.push(if path.is_empty() { ":/".into() } else { path.to_string() });
    }
    let said_by_git = git(dir, &[known, unknown], deadline, cancel)?;
    let (mut files, mut patch) = numbers(&said_by_git[0]);

    // A name git had to quote, and a repository inside this one (`name/`), are only named.
    let names: Vec<&str> = said_by_git[1].split('\0').filter(|n| !n.is_empty()).collect();
    let (open, only_named): (Vec<&str>, Vec<&str>) = names.iter().partition(|n| !n.ends_with('/') && !n.starts_with('"'));
    let (open, too_many) = open.split_at(open.len().min(NEW_FILES));
    let calls: Vec<Vec<String>> = open
        .iter()
        .map(|name| {
            let mut a = args(SHOW);
            a.extend(args(&["--no-index", "--", "/dev/null", name]));
            a
        })
        .collect();
    let shown = if calls.is_empty() {
        Vec::new()
    } else {
        match git(Path::new(&top), &calls, deadline, cancel) {
            Ok(shown) => shown.into_iter().map(Some).collect(),
            // A stopped /diff stays stopped; a new file that could not be shown is still named.
            Err(e) if e.starts_with("Stopped") => return Err(e),
            Err(_) => vec![None; calls.len()],
        }
    };
    for (name, text) in open.iter().zip(&shown) {
        let Some(text) = text else {
            files.push(File { name: name.to_string(), lines: None, new: true });
            continue;
        };
        let (counted, lines) = numbers(text);
        // An empty file has no difference to nothing.
        files.push(File { name: name.to_string(), lines: counted.first().map_or(Some((0, 0)), |f| f.lines), new: true });
        patch.push_str(&lines);
    }
    files.extend(too_many.iter().chain(&only_named).map(|n| File { name: n.to_string(), lines: None, new: true }));

    if files.is_empty() {
        return Ok(match path {
            "" => "Nothing has changed since the last commit.".into(),
            p => format!("Nothing has changed in {} since the last commit.", code_span(p)),
        });
    }
    Ok(page(&files, &patch, said))
}

/// A file name as a markdown code span, whatever is in it.
fn code_span(text: &str) -> String {
    let text = crate::tui::clean(text);
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') || text.starts_with(' ') || text.ends_with(' ') { " " } else { "" };
    format!("{fence}{pad}{text}{pad}{fence}")
}

fn page(files: &[File], patch: &str, since: &str) -> String {
    let (added, removed) = files.iter().filter_map(|f| f.lines).fold((0, 0), |(a, r), (x, y)| (a + x, r + y));
    let count = if files.len() == 1 { "1 file changed".to_string() } else { format!("{} files changed", files.len()) };
    let mut out = format!("**{count} {since}:** +{added} −{removed}\n\n");
    for f in files.iter().take(LISTED) {
        let lines = f.lines.map(|(a, r)| format!(" +{a} −{r}")).unwrap_or_default();
        out.push_str(&format!("- {}{lines}{}\n", code_span(&f.name), if f.new { " (new, not in git yet)" } else { "" }));
    }
    if files.len() > LISTED {
        out.push_str(&format!("- and {} more\n", files.len() - LISTED));
    }
    let all = patch.lines().count();
    if all == 0 {
        return out;
    }
    // Clean before sizing the fence: that is what the screen draws, so control characters cannot join two runs.
    let lines: Vec<String> = patch
        .lines()
        .take(LINES)
        .map(|l| {
            let clean = crate::tui::clean(l);
            util::clip(&clean, LINE_BYTES).to_string()
        })
        .collect();
    let text = lines.join("\n");
    // A longer fence than any in the files, which would end this one.
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    out.push_str(&format!("\n{fence}diff\n{text}\n{fence}\n"));
    if all > LINES {
        out.push_str(&format!("\nThe first {LINES} of {all} lines. `/diff PATH` shows one file or folder.\n"));
    }
    out
}

/// The files and their numbers, which git gives first, and the changes themselves.
fn numbers(said: &str) -> (Vec<File>, String) {
    let mut files = Vec::new();
    let mut rest = said;
    while let Some((line, after)) = rest.split_once('\n') {
        let mut parts = line.splitn(3, '\t');
        let (Some(a), Some(r), Some(name)) = (parts.next(), parts.next(), parts.next()) else { break };
        files.push(File { name: name.to_string(), lines: a.parse().ok().zip(r.parse().ok()), new: false });
        rest = after;
    }
    (files, rest.trim_start_matches('\n').to_string())
}

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

/// git, with the user's and the system's settings out of the way: no hook, filter or helper from outside runs.
fn git_command(dir: &Path) -> std::process::Command {
    let mut c = std::process::Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            c.env_remove(name);
        }
    }
    c.current_dir(dir)
        .env("LC_ALL", "C")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" });
    c
}

/// Arguments that turn off every clean/smudge filter the repository's own config defines, so `git diff` never runs one.
fn filter_off(dir: &Path) -> Vec<String> {
    let mut c = git_command(dir);
    c.args(["config", "--local", "--name-only", "--get-regexp", "^filter\\."]);
    let Ok(done) = util::run(c, b"", Duration::from_secs(5), &AtomicBool::new(false)) else { return Vec::new() };
    if done.code != Some(0) {
        return Vec::new();
    }
    let mut drivers: Vec<String> = String::from_utf8_lossy(&done.stdout)
        .lines()
        .filter_map(|l| l.strip_prefix("filter.")?.rsplit_once('.').map(|(driver, _)| driver.to_string()))
        .collect();
    drivers.sort();
    drivers.dedup();
    let mut args = Vec::new();
    for driver in drivers {
        for key in ["clean", "smudge", "process"] {
            args.push("-c".into());
            args.push(format!("filter.{driver}.{key}="));
        }
        args.push("-c".into());
        args.push(format!("filter.{driver}.required=false"));
    }
    args
}

/// Runs git in a folder of the machine the chat works on, once for each list of arguments, and gives what each said.
fn git(dir: &Path, calls: &[Vec<String>], deadline: Instant, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("Stopped by the user.".into());
    }
    if let Some(far) = crate::ssh::active() {
        // One trip for all of them.
        let mark = format!("bla-{}", util::random_hex(16));
        let mut script = format!(
            "cd {} || exit 1; export LC_ALL=C GIT_OPTIONAL_LOCKS=0 GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null; set --; for d in $(git config --local --name-only --get-regexp '^filter\\.' 2>/dev/null | sed 's/^filter\\.\\(.*\\)\\.[^.]*$/\\1/' | sort -u); do set -- \"$@\" -c \"filter.$d.clean=\" -c \"filter.$d.process=\" -c \"filter.$d.smudge=\" -c \"filter.$d.required=false\"; done; ",
            crate::ssh::word(&dir.to_string_lossy())
        );
        for call in calls {
            let words: Vec<String> = GIT.iter().map(|w| w.to_string()).chain(call.iter().cloned()).map(|w| crate::ssh::word(&w)).collect();
            script.push_str(&format!("git \"$@\" {} </dev/null; [ $? -le 1 ] || exit 1; echo {mark}; ", words.join(" ")));
        }
        let said = far.script(&script, b"").map_err(|e| e.to_string())?;
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("Stopped by the user.".into());
        }
        if Instant::now() > deadline {
            return Err(format!("git took longer than {} s. /diff PATH looks at one file or folder.", TIMEOUT.as_secs()));
        }
        return Ok(String::from_utf8_lossy(&said).split(&format!("{mark}\n")).take(calls.len()).map(String::from).collect());
    }
    let filters = filter_off(dir);
    calls
        .iter()
        .map(|call| {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!("git took longer than {} s. /diff PATH looks at one file or folder.", TIMEOUT.as_secs()));
            }
            let mut c = git_command(dir);
            c.args(&filters).args(GIT).args(call);
            let done = util::run(c, b"", left, cancel).map_err(|e| format!("git could not be started: {e}"))?;
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("Stopped by the user.".into());
            }
            match done.code {
                // 1: `--no-index` found a difference.
                Some(0 | 1) => Ok(String::from_utf8_lossy(&done.stdout).into_owned()),
                None if done.timed_out => Err(format!("git took longer than {} s. /diff PATH looks at one file or folder.", TIMEOUT.as_secs())),
                _ => Err(format!("git: {}", util::clip(String::from_utf8_lossy(&done.stderr).trim(), 300))),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bla-diff-{}", util::random_hex(6)));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        run(&dir, &["init", "-q"]);
        dir
    }

    fn run(dir: &Path, words: &[&str]) {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
            .args(words)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {words:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn committed() -> PathBuf {
        let dir = repo();
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(dir.join("gone.txt"), "bye\n").unwrap();
        std::fs::write(dir.join(".gitignore"), "ignored.txt\n").unwrap();
        run(&dir, &["add", "-A"]);
        run(&dir, &["commit", "-q", "-m", "first"]);
        dir
    }

    #[test]
    fn staged_unstaged_removed_and_new_files_are_all_there() {
        let dir = committed();
        assert_eq!(changes(&dir, "", &AtomicBool::new(false)).unwrap(), "Nothing has changed since the last commit.");
        std::fs::write(dir.join("a.txt"), "one\nTWO\n").unwrap();
        run(&dir, &["add", "a.txt"]);
        std::fs::write(dir.join("a.txt"), "one\nTWO\nthree\n").unwrap();
        std::fs::remove_file(dir.join("gone.txt")).unwrap();
        std::fs::write(dir.join("sub/new file.md"), "```\ncode\n```\n").unwrap();
        std::fs::write(dir.join("empty"), "").unwrap();
        std::fs::write(dir.join("ignored.txt"), "no").unwrap();
        let before = std::fs::read(dir.join(".git/index")).unwrap();
        // The same from a folder inside it.
        for from in [dir.clone(), dir.join("sub")] {
            let said = changes(&from, "", &AtomicBool::new(false)).unwrap();
            assert!(said.starts_with("**4 files changed since the last commit:** +5 −2\n"), "{said}");
            for part in ["- `a.txt` +2 −1\n", "- `gone.txt` +0 −1\n", "- `sub/new file.md` +3 −0 (new, not in git yet)\n", "- `empty` +0 −0 (new"] {
                assert!(said.contains(part), "{part}: {said}");
            }
            assert!(said.contains("\n-two\n+TWO\n+three\n") && said.contains("\n+code\n"), "{said}");
            assert!(said.contains("\n````diff\n"), "a fence in a file must not end this one: {said}");
            assert!(!said.contains("ignored.txt"), "{said}");
        }
        assert_eq!(before, std::fs::read(dir.join(".git/index")).unwrap(), "nothing is staged");
        // One file, and a folder seen from inside it.
        assert!(changes(&dir, "a.txt", &AtomicBool::new(false)).unwrap().starts_with("**1 file changed"));
        assert!(changes(&dir.join("sub"), ".", &AtomicBool::new(false)).unwrap().contains("- `sub/new file.md`"));
        assert_eq!(changes(&dir, ".gitignore", &AtomicBool::new(false)).unwrap(), "Nothing has changed in `.gitignore` since the last commit.");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn before_the_first_commit_everything_is_new() {
        let dir = repo();
        std::fs::write(dir.join("staged.txt"), "a\n").unwrap();
        run(&dir, &["add", "staged.txt"]);
        std::fs::write(dir.join("not.txt"), "b\n").unwrap();
        let said = changes(&dir, "", &AtomicBool::new(false)).unwrap();
        assert!(said.contains("- `staged.txt` +1 −0\n") && said.contains("- `not.txt` +1 −0 (new"), "{said}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_program_the_project_names_is_not_run_and_a_binary_is_only_named() {
        let dir = committed();
        std::fs::write(dir.join(".gitattributes"), "*.txt diff=bad filter=bad\n").unwrap();
        let ran = dir.join("ran");
        let bad = format!("touch '{}'; cat", ran.display());
        for key in ["diff.external", "diff.bad.command", "diff.bad.textconv", "core.fsmonitor", "filter.bad.clean", "filter.bad.process"] {
            run(&dir, &["config", key, &bad]);
        }
        std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
        std::fs::write(dir.join("b.txt"), "new\n").unwrap();
        std::fs::write(dir.join("data.bin"), [0u8, 1, 2, 0]).unwrap();
        // `run` above may have started them itself.
        let _ = std::fs::remove_file(&ran);
        let said = changes(&dir, "", &AtomicBool::new(false)).unwrap();
        assert!(!ran.exists());
        assert!(said.contains("+changed") && said.contains("+new"), "{said}");
        assert!(said.contains("- `data.bin` (new"), "{said}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_long_change_is_cut_and_says_so() {
        let dir = committed();
        std::fs::write(dir.join("long.txt"), "x\n".repeat(LINES * 2)).unwrap();
        for n in 0..NEW_FILES + LISTED {
            std::fs::write(dir.join(format!("n{n:03}")), "y\n").unwrap();
        }
        let said = changes(&dir, "", &AtomicBool::new(false)).unwrap();
        assert!(said.lines().count() < LINES + LISTED + 20);
        assert!(said.contains(&format!("The first {LINES} of ")) && said.contains("- and 31 more"), "{said}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn names_and_fences_are_safe_markdown() {
        let files = [File { name: "a`b".into(), lines: Some((1, 0)), new: false }];
        let said = page(&files, "+a`\u{1}`b\n", "since the last commit");
        assert!(said.contains("- ``a`b`` +1 −0"), "{said}");
        assert!(said.contains("\n```diff\n"), "the fence covers backticks joined by cleaning: {said}");
    }

    #[test]
    fn outside_a_repository_it_says_so() {
        let dir = std::env::temp_dir().join(format!("bla-diff-{}", util::random_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        // Unless the temporary folder itself is in one.
        if let Err(e) = changes(&dir, "", &AtomicBool::new(false)) {
            assert!(e.contains("not in a git repository"), "{e}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
