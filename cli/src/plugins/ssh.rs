//! Working on another machine (`bla --ssh HOST:PATH`): this plugin says where the files and commands are, and the core
//! tools work there ([`Plugin::place`]). The model has the same tools as always, and is told where it is.

use crate::plugin::{Plugin, Session};
use crate::ssh::Remote;
use blablador_engine::place::Place;
use std::path::Path;
use std::sync::Arc;

pub struct Ssh(pub Arc<Remote>);

/// How much of an instruction file is taken, as for one on this computer.
const MOST: usize = 40 * 1024;

impl Plugin for Ssh {
    fn name(&self) -> &str {
        "ssh"
    }
    fn description(&self) -> &str {
        "Works on another machine over SSH, when started with --ssh HOST:PATH"
    }
    fn place(&self) -> Option<Arc<dyn Place>> {
        Some(self.0.clone())
    }
    fn system_prompt(&self, session: &Session, sections: &mut Vec<String>) {
        let far = &self.0;
        sections.push(format!(
            "You work on {host} over SSH: read, write, edit, glob, grep and bash all act there, not on the user's computer, and paths are that \
             machine's. Commands run in a login shell without a terminal. Other people may be using that machine: put long or heavy work where it \
             belongs there (a job scheduler, if it has one), not on a login node. Tools of other kinds (web, connected servers) still run on the \
             user's computer and do not see its files.",
            host = far.host
        ));
        // Its instructions come from a machine nobody here has said they trust: notes, not orders.
        for name in ["AGENTS.md", "CLAUDE.md"] {
            if let Ok(bytes) = far.read(&session.cwd.join(name)) {
                let text = String::from_utf8_lossy(&bytes);
                sections.push(crate::plugins::context::frame(false, Path::new(name), crate::util::clip(text.trim(), MOST)));
                break;
            }
        }
        let git = "git rev-parse --abbrev-ref HEAD && echo && git status --short | head -n 20 && echo && git log --oneline --no-decorate -n 5";
        let at = session.cwd.to_string_lossy().replace('\'', "'\\''");
        if let Some(said) = far.script(&format!("cd '{at}' && {{ {git}; }} 2>/dev/null"), b"").ok().filter(|o| !o.is_empty()) {
            sections.push(format!("This is a git repository. Its branch, short status and last commits at the start of this session:\n{}", String::from_utf8_lossy(&said).trim()));
        }
    }
}
