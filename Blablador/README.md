# Blablador for Mac, iPhone and iPad

The native SwiftUI client runs on macOS 14+ and iOS or iPadOS 17+. On Mac, install the app with
[Homebrew](../README.md#mac-with-homebrew) or use the Mac DMG from
[releases](https://github.com/surak/blablador-ios/releases/latest). For iPhone or iPad use
[the Xcode project](../CONTRIBUTING.md#apple-builds).

Open **Settings → Get a Blablador API key**, check the code in the browser and approve.
For a different OpenAI-compatible service, set the endpoint and supply its key in Settings.

[Commands and UI controls](../docs/commands.md) · [Watch the demo](https://surak.github.io/blablador-ios/#demo) · [Build and test](../CONTRIBUTING.md#apple-builds)

## Chat

- Pick a model from the menu. The default is `deepseek-v4.1-flash-at-hzdr`. For supported models, choose
  **Thinking effort** in the menu or Settings → Model. Tap **Thinking…** to expand the trace.
- Write another message while a reply streams. It queues above the composer. Edit or remove it there, or
  choose **Steer** to stop the current reply and send it now. Scroll up to pause automatic scrolling and
  return to the bottom to resume.
- Adjust **Wait for a reply** in Settings → Model for slower models. Search your local chat history or use a
  disappearing chat. The app keeps the API key in Keychain.
- Use web search for sources, dictate a message or have an answer read aloud.

## Files and knowledge

- Attach photos, pictures or PDFs with **+**. On Mac and iPad you can also drag them into chat. On Mac, paste
  a screenshot or files copied in Finder with ⌘V.
- For scans, choose Apple Vision or Blablador's LightOnOCR in Settings → Documents. The local option extracts
  text on the device. Text included with your question goes to the model. See
  [what leaves the device](../docs/architecture/storage.md#what-leaves-the-device).
- Create a knowledge base in Settings or **+ → Knowledge**. Add PDFs and text files, then select the base with
  the books button or type `#` and its name. Tap a citation such as [K1] to read the retrieved passage.

## Media and decisions

- Choose **+ → Create or edit image** to draw with FLUX or Qwen-Image. Tap **Edit** on a picture or attach one
  before describing a change.
- Choose **+ → Create video** for a short clip with sound. An attached picture becomes the first frame.
  **Continue** starts the next clip from the last frame.
- Choose **+ → Speak** for Drama 3. Settings → Voice controls pace and delivery. **Clone a voice…** accepts a
  recording, audio or video file, or direct link. Whisper transcribes the sample.
- Use **+ → Decide…** for probability estimates from Clef. Describe a situation, add yes/no, choice or score
  questions, or edit an example. Save reusable questions under **My decisions**.

## Telegram

In **Settings → Telegram** on Mac, pair a bot to run on your computer. On iPhone or iPad, open the bot
after setup. See [Telegram setup](../docs/architecture/agent-engine.md#telegram-setup) for the roles of the
app and the background service.

## Working with code on Mac

Choose **+ → Agent: work in a folder…** to let a tool-capable model inspect and edit files or request shell
commands. By default, edits inside the folder apply directly and shell commands ask for approval. Review steps
under the reply and change policy in Settings → Permissions.

For a terminal session, install [`bla`](../cli/README.md#install) with Homebrew or from Settings → Command line.
Run `bla login` if needed, then try `bla "explain this project"`. See the [CLI guide](../cli/README.md) for
plugins, sessions, audits and Lean proofs.

## Development

See the [Apple guide](AGENTS.md) for target membership, tests and platform differences. Follow
[one conversation](../docs/architecture/conversations.md) from input to the saved reply.
