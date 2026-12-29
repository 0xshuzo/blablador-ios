# Inside bla: one message, start to finish

[System map](README.md) · [Commands and processes](agent-engine.md) · [CLI user guide](../../cli/README.md)

bla is a small loop with plugins around it. The loop asks the model, runs the tools it calls and repeats until the
model answers without a tool. Everything else, including files, the shell, permissions and compaction, is a plugin
or a tool the loop calls through a trait.

```mermaid
flowchart TB
    you["Your message"] --> agent["Agent::turn<br/>cli/src/agent.rs"]
    agent --> loop["turn::run<br/>shared/engine/src/turn.rs"]
    loop -->|"system prompt, history, tool schemas"| model["Model endpoint"]
    model -->|"text or tool calls"| check["Repair or retry<br/>a broken reply"]
    check --> judge["Every plugin judges<br/>each call"]
    judge --> tools["Run the tools"]
    tools -->|"results join the history"| loop
    check -->|"no tool calls"| done["Turn end: a plugin<br/>may ask for more"]
    done --> you
```

The desktop app runs the same loop with its own tools and screen. A change to
[the loop](../../shared/engine/src/turn.rs) reaches both.

## What one step does

1. **Before the request.** Messages from other agents join the history. Plugins may rewrite it, which is how
   [compaction](#staying-inside-the-context) works.
2. **The request.** The system prompt, the history and the tool schemas go to the
   [provider](../../shared/engine/src/openai.rs). The answer streams to the screen.
3. **The reply is checked.** Open models sometimes write a tool call as text, stop in the middle, repeat themselves or
   send nothing. [The guard](../../shared/engine/src/anomaly.rs) repairs the reply or asks for it again with a hint. A
   discarded reply never enters the history.
4. **Each call is judged.** Every plugin says allow, ask or deny, and the strictest answer wins. A plugin that rewrites
   the arguments makes all of them judge again.
5. **The tools run.** Calls that only read run in parallel. Anything else runs alone, in order, and is judged right
   before it runs, because a `cd` in an earlier call can change what a path means.
6. **Every call gets a result**, also when it was refused or cancelled: the next request is invalid without one.
7. **Steering.** What you typed with `/steer` joins the history between steps.

A turn ends when the model answers without a tool and no plugin wants it to go on. At the step limit (`maxSteps`), one
last request without tools says where things stand.

## What goes out with each request

| Part | Where it comes from | When it changes |
| --- | --- | --- |
| Base instructions | [agent.rs](../../cli/src/agent.rs) and [prompt.rs](../../shared/engine/src/prompt.rs) | A model switch, or voice mode |
| Plugin sections: project instructions, skills, memory, Git state | `system_prompt` of each [plugin](../../cli/src/plugin.rs) | Built once per session, so a server can reuse its cache |
| Tool schemas | Core tools, plus the [tool groups](#tools-and-tool-groups) that are on | When a group is turned on or off |
| History | [The session](#the-session-is-a-tree) | Every step |

All of it is sent again with every step. Text added to the system prompt, a tool schema or a tool's output is paid for
many times, so keep each of them short.

## Plugins

[The `Plugin` trait](../../cli/src/plugin.rs) is the seam. A plugin implements only the hooks it needs:

| Hook | What it can do | Example |
| --- | --- | --- |
| `tools`, `commands`, `providers` | Add tools, slash commands or a model provider | core-tools, web, openai |
| `session_start`, `system_prompt` | Prepare, and add a section to the prompt | skills, memory |
| `user_prompt` | Rewrite or refuse what you typed | context (`@file`), hooks |
| `before_request` | Rewrite the history | compaction, tasks |
| `pre_tool`, `post_tool` | Judge a call, or change its result | permissions, hooks |
| `place` | Say where files and commands are | ssh |
| `turn_end` | Keep a finished turn going | plan (`/goal`) |

[The registry](../../cli/src/plugins/mod.rs) lists the built-in plugins and loads those that are on. Order matters: when
two plugins offer the same tool, the first keeps it and the second gets a warning. A program in another language can be a
plugin through [JSON-RPC](../../cli/PLUGINS.md), in its own process and without the API key.

## Tools and tool groups

A [tool](../../shared/engine/src/tool.rs) has a name, a schema and a **kind**: `Read`, `Write`, `Exec` or `Internal`.
The kind decides whether it may run in parallel and what each permission mode does with it.

The file, search and shell tools work at a [`Place`](../../shared/engine/src/place.rs): this computer, unless a plugin's
`place` hook names another. The [`ssh`](../../cli/src/plugins/ssh.rs) plugin does, so the model uses the same tools on a
remote machine. Its [connection](../../cli/src/ssh.rs) is the user's own `ssh`. A command there goes through a small process
of bla's own (`bla __ssh`), a [job](agent-engine.md#inside-a-terminal-turn) like any other. The far side stops the command
when the connection closes. A tool that opens files itself, instead of through `Place`, works on this computer only.

Core tools are always sent. The rest are in groups such as `images`, `lean` or `timers`
([`TOOL_GROUPS`](../../cli/src/plugin.rs)), and a group is sent only once it is on: from the `toolGroups` setting, with
`/tools on NAME`, by a command that needs it, or when the model calls `enable_tools`. The part of the prompt that explains a
group is held back with it. A plugin can bring groups of its own with `own_groups`: each MCP server is one. A resumed
conversation gets back the groups it was using.

## Staying inside the context

[Compaction](../../shared/engine/src/compaction.rs) runs before a request that would pass the budget. Old tool outputs are
cleared first. If that is not enough, older messages are summarised: your first task is kept word for word (up to 8,000
characters), and the summariser is asked to keep your corrections.
bla has no tokeniser: it takes the endpoint's own count and estimates only what came after it
([tokens.rs](../../cli/src/tokens.rs)). Long command output keeps its start and end in the history, and the whole of it is
in a file the model can read. The list of skills has a budget too: every name, and descriptions as far as `skillList` allows.

## When something goes wrong

- **No network.** The request waits and tries again, for as long as [`waits_offline`](../../shared/engine/src/turn.rs) says.
  A broken connection or a gateway error is tried three more times. Other refusals are not tried again.
- **Over the rate limit.** The request waits as long as the server says and goes out again, as often as the host's
  [`waits_refused`](../../shared/engine/src/turn.rs) allows. Teams and audits turn this off: their
  [job engine](../../cli/src/engine.rs) moves the job to another model.
- **The model cannot answer.** [backup.rs](../../cli/src/backup.rs) has the rules, one set for everyone: the usual order of
  models, what an error says about a model, and which rate limit is worth waiting for. The job engine applies them to a
  team's and an audit's jobs. In a conversation, the [agent](../../cli/src/agent.rs) runs the same turn again on the next
  model, over the history as it stands. The shared turn loop knows nothing of it, so the desktop app has no backup models.
- **A slow command.** One the model set no limit for goes on as a [background job](agent-engine.md#inside-a-terminal-turn)
  after ten minutes, and its result arrives as a message.
- **Nobody answers a question.** [The box](../../cli/src/question.rs) lets the loop go after a while with `Answer::Later`, and
  the model is told to do something else. The box stays, and an answer that comes later joins the history as a message.
- **bla dies.** The log marks where each turn starts and ends. A log that ends inside a turn belongs to a bla that died, and
  opening it offers to carry on. A tool call without a result gets one that says it was interrupted.

## The session is a tree

[A session](../../cli/src/session.rs) is an append-only log. Every message knows its parent, so going back with
[`/tree`](../../cli/src/tree.rs) and typing something else starts a branch, and nothing is deleted. The model is sent the
path from the current point up to the root, or up to the last summary on it.

Changes to files hang on the same tree. [`snapshots`](../../cli/src/snapshots.rs) records the project's files before and after
each step whose tools may have changed them. When they differ, the log notes the two states at that point. Going to another
point takes back the changes on the way up and makes those on the way down again. `/undo` is one step back, and `/fork` copies
the path into a new session.

## Changing the core

- Put a feature in a plugin when a hook allows it. Change the loop only for something every host needs, and give the new
  [`Harness`](../../shared/engine/src/turn.rs) or `Events` method a default so the desktop app keeps working.
- Test the loop with a scripted provider, as the tests in `turn.rs` do, and run the
  [desktop tests](../../CONTRIBUTING.md#building-and-testing) too.
- For prompts, tools or the loop itself, compare [the eval set](../../cli/evals/bench/README.md) before and after.
- Helpers, teams and background jobs are described in [inside a terminal turn](agent-engine.md#inside-a-terminal-turn).
