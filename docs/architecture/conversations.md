# From the composer to a saved reply

[System map](README.md) · [Commands and tools](agent-engine.md) · [Storage](storage.md)

Each [ChatWindow](../../Blablador/Blablador/BlabladorApp.swift) owns a `ChatStore`. Windows share the
`ConversationLibrary` history while keeping their own open conversations.

The sequence below follows a **native Apple text chat** after command dispatch. The actors are roles within
the app except for the model service. A proof chat, a media request and a side question have different paths.

```mermaid
sequenceDiagram
    participant UI as ChatView
    participant Store as ChatStore
    participant API as BlabladorAPI
    participant Model as Model service
    participant Tool as Selected tool
    UI->>Store: send text and attachments
    Store->>Store: Build context
    opt Knowledge bases selected
        Store->>Store: Add citations
    end
    loop Model rounds within the turn
        Store->>API: streamChat
        API->>Model: POST chat/completions
        Model-->>API: Stream events
        API-->>Store: StreamEvent values
        Store-->>UI: Update reply
        opt Model requests a tool
            Store->>Store: Check permissions
            alt Allowed
                Store->>Tool: Execute
                Tool-->>Store: Result and step state
            else Denied
                Store->>Store: Record denial
            end
            Store->>Store: Append tool result
        end
    end
    Store->>Store: Finish turn
```

## What the store keeps

[ChatModels.swift](../../Blablador/Blablador/ChatModels.swift) describes a conversation, messages,
attachments, steps and optional metadata. [ChatStore.swift](../../Blablador/Blablador/ChatStore.swift) owns
the following transitions.

| Transition | Behavior to preserve |
| --- | --- |
| `send` → `respond` | Route by chat ID. Build the system prompt from enabled instructions, tools, mentions and relevant memory. In a workspace, add a fresh project overview. `@` selects tools, skills or services and `#` selects knowledge bases. |
| `history` → `compact` | Skip error messages and include any side-chat context. Above about 120,000 estimated characters the helper summarizes older messages, keeping the latest eight. `summaryCount` prevents sending covered messages twice. Original messages remain in the conversation. |
| Retrieval → `runTurn` | Add selected passages to the request and keep citations on the reply. Filter tools by permissions. Mark documents, workspace context and external excerpts as outside content. See [memory and search](storage.md#memory-and-search). |
| `runTurn` → `execute` | Record tool steps and their results. Ordinary turns have eight tool rounds, workspace turns start with `AgentTools.maxRounds`, a plan allows 60 and an active goal uses its configured budget. Voice caps tool rounds separately. The final round disables tools. |
| `start` → completion | Work continues when the user switches chats. iOS requests background time. A message typed during a reply queues above the composer. `sendQueued` starts it after completion. **Steer** stops the current reply and sends it now. |
| Edit or regenerate | Keep old tails in `alternatives` with version numbers. `showVersion` swaps the visible tail. `task` and `request` preserve the original image, edit, speech or video operation. Repeating an edit must retain the source image. Check [ReanswerTests](../../Tests/BlabladorTests/ReanswerTests.swift). |

[ChatView](../../Blablador/Blablador/ChatView.swift) keeps a media mode active after sending until the user
ends it or changes chats. Up in an empty Mac composer restores the last question for editing. Esc or clearing
the input cancels. In the [terminal](../../cli/src/tui.rs), Up can instead withdraw queued input. Ctrl-X
Ctrl-S steers immediately. `State::withdrawn` prevents the queued copy from running twice.

## Longer tasks and interruptions

- [Planning.swift](../../Blablador/Blablador/Planning.swift) provides `update_plan`, `PlanCard`, mentions,
  traces and tool replay through `ChatStore.rerun`. When enabled, `SkillDrafter` can suggest a reusable skill
  after three or more successful tool calls. The user decides whether to save it.
- [Goals.swift](../../Blablador/Blablador/Goals.swift) handles `/goal` and `goal_status`. A goal can finish or
  block with a summary. It defaults to 1,000 rounds and allows up to three nudges for an unsettled goal. The
  banner offers Continue and End. `SelfCheck` can ask for one more verification after a plan, goal or multiple
  real tool calls. `CHECKED` retains the answer, a correction replaces it and `Trace.check` records the
  result.
- [Aside.swift](../../Blablador/Blablador/Aside.swift) handles `/btw` without inserting the question into the
  running chat. One side task per chat uses context from before the unfinished reply and at most four rounds
  of permitted web tools. The main turn gets a resume note. Closing an active card cancels it. A completed
  answer can become a separate chat with `context` and `asideOf`, except in disappearing chats.
- [Tasks.swift](../../Blablador/Blablador/Tasks.swift) checks for due tasks on activation and at 30-second
  intervals while the app runs. `runTask` uses a new chat. Notifications bring the user back to work or
  approvals. Android
  [TaskStore and TaskAlarmReceiver](../../android/app/src/main/java/de/fz_juelich/blablador/data/Tasks.kt) use
  an inexact alarm to notify the user to open the app.

## Rendering and instrumentation

Swift throttles intermediate message updates to roughly one every 80 ms.
[MessageView](../../Blablador/Blablador/MessageView.swift) renders Markdown in equatable blocks. The thinking
preview shows the latest line. On iOS 18 and macOS 15 or later, `FollowsBottom` pauses automatic scrolling
when the user scrolls up and resumes at the end.
[RichContent.swift](../../Blablador/Blablador/RichContent.swift) uses WKWebView for KaTeX, Mermaid and
previews of completed artifacts. The chat itself uses SwiftUI.

First-word time includes the initial queue wait. Generation speed uses tokens and time after the first piece
of each request, with a character estimate when usage is unavailable. The congestion dot compares the latest
first-word wait with the median of up to 20 waits for that model. It appears after three samples, green
through 1.5×, amber through 3× and red above that. Compare
[Android latency](../../android/app/src/main/java/de/fz_juelich/blablador/data/Latency.kt),
[desktop timing](../../desktop/src/timing.rs) and [CLI speed](../../cli/src/speed.rs).

## Equivalent paths

Android implements turn management in
[ChatViewModel](../../android/app/src/main/java/de/fz_juelich/blablador/ChatViewModel.kt) and rendering in
[MessageItem](../../android/app/src/main/java/de/fz_juelich/blablador/ui/MessageItem.kt). Check
`ReanswerTest`, `VersionTest` and `AsideTest`. Desktop uses [chat.rs](../../desktop/src/chat.rs),
[aside.rs](../../desktop/src/aside.rs) and [markdown.rs](../../desktop/src/markdown.rs). Each has its own
limits and supported tools. See the [terminal loop](agent-engine.md#inside-a-terminal-turn) for `bla`.
