# Project history

Use [GitHub releases](https://github.com/surak/blablador-ios/releases) for published versions and [commit history](https://github.com/surak/blablador-ios/commits/main/) for the work behind them. The in-app announcements are maintained separately in [Swift](../Blablador/Blablador/WhatsNew.swift) and [Kotlin](../android/app/src/main/java/de/fz_juelich/blablador/data/WhatsNew.kt).

For the detailed agent notes before the split, see the [original guide at 7609ae6](https://github.com/surak/blablador-ios/blob/7609ae6e488579274361947ebd97b484f24f2893/AGENTS.md). Use the [current component guides](../CLAUDE.md) for new changes.

## Why these regression checks exist

These examples preserve the reasons for constraints that previously lived in the agent instructions. Follow the commits for the original changes and the linked guides for current behavior.

| Change | Failure that motivated it | Where to check today |
| --- | --- | --- |
| [`fd201de`](https://github.com/surak/blablador-ios/commit/fd201dee0475b862f483c86e302076726e0914c7) | Workers could no longer start when an upgrade removed the executable at the old path. | [CLI worker launch](../cli/CLAUDE.md) |
| [`c499aaf`](https://github.com/surak/blablador-ios/commit/c499aafd37459e495ab501d54cc98f5319a2d6e4) | Measuring bold headers at regular weight split words such as “PWABuilder” across lines. | [Table layout](../.claude/rules/cross-platform.md) |
| [`725be31`](https://github.com/surak/blablador-ios/commit/725be31441aaf1dac883e8434dc8c5f450ce807e), [`07c89a4`](https://github.com/surak/blablador-ios/commit/07c89a40bba9d4e8421dbab71728095b94f3c4d5) | A transient Keychain failure hid credentials and chats. Deleting a key before a replacement write succeeded could lose data. | [Key storage](architecture/storage.md) |
| [`07c89a4`](https://github.com/surak/blablador-ios/commit/07c89a40bba9d4e8421dbab71728095b94f3c4d5) | Regenerating a picture could send its description as a normal chat question. | [Conversation replay](architecture/conversations.md) |
| [`c3a04b2`](https://github.com/surak/blablador-ios/commit/c3a04b29f79df371951a47d65bc8f568e11d9e16), [`38a858b`](https://github.com/surak/blablador-ios/commit/38a858bcac8baeedb8c58efa6218966a4c8c3f8a), [`30150a5`](https://github.com/surak/blablador-ios/commit/30150a540a82a1b104aa819420d0b067818a493e) | A plot could hang WebKit. Generated decks and workbooks could fail to open in Keynote or Excel. | [Document compatibility](architecture/integrations.md#documents-and-python) |
| [`7609ae6`](https://github.com/surak/blablador-ios/commit/7609ae6e488579274361947ebd97b484f24f2893) | A few transcription errors made a loudspeaker echo interrupt the assistant. | [Voice behavior](../.claude/rules/cross-platform.md#voice-and-timing) |

## Early release notes

Archived from the Android README, covering 2.0.0 through 3.6.1. These notes describe the versions listed, including changes specific to Mac. They are a historical snapshot.

- **3.6.1**: Mac: Homebrew cask, `bla` ships inside the app
- **3.6.0**: thinking effort per model (Off/Low/Medium/High/Max, Medium by default); queue messages while a reply streams, Steer sends one now; faster streaming of long replies; thinking shows its last line; scroll freely while a reply is written; Mac: `bla` command line
- **3.5.0**: talk with Blablador (spoken conversation in your language, Drama 3, cloned or device voices); /goal keeps working until a goal is reached, results are checked before they are shown; # for knowledge bases, @ for tools; zoom into pictures and plots; Mac: file changes shown as diffs with undo, project overview for the agent
- **3.4.0**: Google Docs, Sheets and Slides shared by link are read directly (no Google account); answers copy into Google Docs or Word with formatting and save or open as Word, Excel and PowerPoint; Mac: Google Drive folder (search, read, save); an example for every feature on the empty chat; cleaner answer layout (lists, headings, width)
- **3.3.1**: voice cloning up front (+ panel, empty chat, speech mode, @Voice), answers laid out with paragraphs, headings, quotes and small source marks
- **3.3.0**: plans for bigger tasks, skills drafted after tasks, replies that keep running with notifications, scheduled tasks, calendar/contacts/location, permissions per tool (Allow/Ask/Never), trace with time and tokens, new + panel, @ mentions, What's new, better empty-chat examples, scan text from camera/photos/files
- **3.2.0**: linked memories: facts note the people, projects and tools they are about, and recall brings back connected facts
- **3.1.0**: reads web pages, summarises long chats, MCP servers, maths and diagrams, HTML previews, runs Python (plots, CSV/Excel/JSON data files), edit messages and switch versions, regenerate with another model, recall by meaning, share to Blablador and open files with it, blablador:// links, app shortcuts
- **3.0.1**: memory learns from every chat automatically (decisions, projects, conclusions, not only facts about you; can be turned off); chats get short titles
- **3.0.0**: long-term memory, search of earlier chats, skills (write, import, share; the assistant suggests new ones); everything saved is encrypted; memory can't be changed by text from web pages or documents; HTTPS only
- **2.6.5**: pictures from the web next to answers (people, places, things); searches before saying it doesn't know someone
- **2.6.4**: Mac: ⌘+ / ⌘− now also resize reply text, your messages, the text field and the chat list
- **2.6.3**: Mac: bigger and smaller text with ⌘+ / ⌘− / ⌘0 (View menu); also on iPad with a keyboard
- **2.6.2**: share and copy generated speech as an audio file (for example into Messages); speech replies drop Read aloud and Select text
- **2.6.1**: security fixes: the API key stays out of backups and is never stored unencrypted, only web and email links open, update links limited to this project's releases, the Codebase name lookup only with Blablador keys
- **2.6.0**: continue a video from its last frame, start a video from a picture, save videos
- **2.5.1**: version in step with the Mac and iPhone fix for playing videos
- **2.5.0**: videos with sound (MiniMax-H3), choose another OpenAI-compatible endpoint, API-key link with the read_user scope
- **2.4.0**: thinking trace, configurable reply timeout, paste images
- **2.3.0**: attach images from files; version shown in Settings
- **2.2.1**: version in step with the Mac and iPhone fix for the Decide window
- **2.2.0**: write and save your own decisions; update notice
- **2.1.0**: knowledge bases, Drama 3 speech with voice cloning, Clef decisions
- **2.0.0**: first native Android app: chat, web search, PDFs and OCR, photos, image creation and editing
