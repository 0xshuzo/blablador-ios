# Blablador apps

Native clients for [Helmholtz Blablador](https://helmholtz-blablador.fz-juelich.de), the OpenAI-compatible LLM
service of Forschungszentrum Jülich (`https://api.blablador.fz-juelich.de/v1`).

[System architecture](docs/architecture/README.md) · [Contributing](CONTRIBUTING.md) ·
[Release history](docs/history.md)

## Choose a client

| Client | Source | Get started |
| --- | --- | --- |
| Native Mac, iPhone and iPad (SwiftUI) | [Blablador](Blablador) | [Homebrew](#mac-with-homebrew), [Mac installer](https://github.com/surak/blablador-ios/releases/latest) or [build from source](#from-source) |
| Android 8.0+ (Kotlin and Compose) | [Android](android/README.md) | [Install the APK](android/README.md#installing-the-apk) |
| Windows, Linux, Raspberry Pi and Mac (Rust and egui) | [Desktop](desktop/README.md) | [Desktop downloads](desktop/README.md#installation) |
| Terminal coding agent (Rust) | [bla](cli/README.md) | [CLI installation](cli/README.md#install) |
| Xbox (Rust and UWP) | [Xbox](xbox) | [Build and packaging](.github/workflows/xbox.yml) |

On Mac, the SwiftUI app and the Rust desktop app are separate programs. Both chat directly with the service
and can start `bla` for proofs, audits and Telegram setup. The [command guide](docs/architecture/agent-engine.md) explains why
their menus and slash commands differ from the terminal.

## Apple app features

### Chat

- Pick a model from the menu. The default is `deepseek-v4.1-flash-at-hzdr`. For supported models, choose
  **Thinking effort** in the menu or Settings → Model. Tap **Thinking…** to expand the trace.
- Write another message while a reply streams. It queues above the composer. Edit or remove it there, or
  choose **Steer** to stop the current reply and send it now. Scroll up to pause automatic scrolling and
  return to the bottom to resume.
- Adjust **Wait for a reply** in Settings → Model for slower models. Search your local chat history or use a
  disappearing chat. The app keeps the API key in Keychain.
- Use web search for sources, dictate a message or have an answer read aloud.

### Files and knowledge

- Attach photos, pictures or PDFs with **+**. On Mac and iPad you can also drag them into chat. On Mac, paste
  a screenshot or files copied in Finder with ⌘V.
- For scans, choose Apple Vision or Blablador's LightOnOCR in Settings → Documents. The local option extracts
  text on the device. Text included with your question goes to the model. See
  [what leaves the device](docs/architecture/storage.md#what-leaves-the-device).
- Create a knowledge base in Settings or **+ → Knowledge**. Add PDFs and text files, then select the base with
  the books button or type `#` and its name. Tap a citation such as [K1] to read the retrieved passage.

### Media and decisions

- Choose **+ → Create or edit image** to draw with FLUX or Qwen-Image. Tap **Edit** on a picture or attach one
  before describing a change.
- Choose **+ → Create video** for a short clip with sound. An attached picture becomes the first frame.
  **Continue** starts the next clip from the last frame.
- Choose **+ → Speak** for Drama 3. Settings → Voice controls pace and delivery. **Clone a voice…** accepts a
  recording, audio or video file, or direct link. Whisper transcribes the sample.
- Use **+ → Decide…** for probability estimates from Clef. Describe a situation, add yes/no, choice or score
  questions, or edit an example. Save reusable questions under **My decisions**.

### Telegram

In **Settings → Telegram** on Mac, pair a bot to run on your computer. On iPhone or iPad, open the bot
after setup. See [Telegram setup](docs/architecture/agent-engine.md#telegram-setup) for the roles of the
app and the background service.

### Working with code on Mac

Choose **+ → Agent: work in a folder…** to let a tool-capable model inspect and edit files or request shell
commands. By default, edits inside the folder apply directly and shell commands ask for approval. Review steps
under the reply and change policy in Settings → Permissions.

For a terminal session, install [`bla`](cli/README.md#install) with Homebrew or from Settings → Command line.
Run `bla login` if needed, then try `bla "explain this project"`. See the [CLI guide](cli/README.md) for
plugins, sessions, audits and Lean proofs.

## Apple system requirements

The app targets iOS and iPadOS 17.0+ and macOS 14.0+. See [build requirements](CONTRIBUTING.md#apple-builds)
for development.

## Installation

[Documentation](https://surak.github.io/blablador-ios/guide.html) ·
[Examples](https://surak.github.io/blablador-ios/guide.html#examples) ·
[Terminal walkthrough](https://surak.github.io/blablador-ios/guide.html#cli)

### Mac with Homebrew

```bash
brew install --cask surak/tap/blablador
```

The [Homebrew cask](https://github.com/surak/homebrew-tap) installs Blablador.app and links `bla`. You can
also download `Blablador-<version>-macOS.dmg` from
[releases](https://github.com/surak/blablador-ios/releases/latest). Use **Blablador → Check for Updates…** to
check for a newer version.

### From source

Clone this repository and run `make run` for the native Mac app, or open `Blablador/Blablador.xcodeproj` in
Xcode. Select the Blablador scheme and **My Mac** or an iPhone simulator. See
[building and testing](CONTRIBUTING.md#building-and-testing) for all clients.

## Configuration

Settings → Get a Blablador API key opens the [Token Generator](https://token.blablador.fz-juelich.de). Check
the displayed code before approving in your browser. You can also paste a key or choose another
OpenAI-compatible endpoint in Settings. Some features require Blablador-specific services.

## Architecture

Start with the [client and dependency diagrams](docs/architecture/README.md). Follow a
[chat turn](docs/architecture/conversations.md), inspect [storage and memory](docs/architecture/storage.md),
or find [document, media and device integrations](docs/architecture/integrations.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for builds, tests and PRs, the [component guides](CLAUDE.md) for coding
agents and the [release checklist](docs/development/releases.md) for packaging.

## License

Copyright (c) 2025 Helmholtz-Zentrum Jülich
