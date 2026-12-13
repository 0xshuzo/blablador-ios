# Blablador for Android

Native Android client for [Helmholtz Blablador](https://helmholtz-blablador.fz-juelich.de), the OpenAI-compatible
LLM service of Forschungszentrum Jülich (`https://api.blablador.fz-juelich.de/v1`). Kotlin, Jetpack Compose and Material 3.
It is the Android counterpart of [blablador-ios](https://github.com/surak/blablador-ios) (Mac, iPhone and iPad).

[Build](#building) · [Contribute](../CONTRIBUTING.md) · [Architecture](../docs/architecture/README.md) · [Release history](../docs/history.md)

## Features

- **Chat** with every Blablador chat model, streaming replies; default `deepseek-v4.1-flash-at-hzdr`. Markdown with code blocks and tables
- **Thinking**: the thinking trace of reasoning models shows in a collapsible panel above the reply
- **Wait for a reply** (Settings): how long to wait for slow models, up to no limit
- **Web search** through search.blablador.fz-juelich.de, with cited sources and pictures next to the answer; reads web pages and online PDFs in full
- **Photos, camera and files** for vision-capable models (+ → File picks images or PDFs; + → Paste image attaches a copied image)
- **PDFs** (+ → PDF): text extracted on the device with PdfBox; scanned pages read with OCR
- **Text from photo** (+ → Text from photo): OCR of documents, receipts or slides
- **OCR engine** in Settings → Documents: on device (ML Kit) or Blablador's LightOnOCR (`alias-ocr`), which keeps tables; falls back to on-device
- **Create and edit images** with FLUX.2-dev or Qwen-Image 2.1; tap **Edit** on any image in the chat
- **Dictation** (system speech recognizer) and **read-aloud** (system text-to-speech)
- **Memory**: facts about you saved across chats, editable in Settings; searches earlier chats when you refer to them
- **Python**: the assistant runs Python on the device (Pyodide: numpy, pandas, matplotlib) for calculations, data and plots shown in the reply
- **Share to Blablador**: links, text, photos, PDFs and data files from any app's share menu, "Open with" Blablador, blablador:// links, and app-icon shortcuts (Ask Blablador, Add to memory)
- **Skills**: instructions for tasks you repeat, loaded when a task matches; import and share as Markdown
- **Connected tools (MCP)**: add MCP servers over HTTPS and the assistant uses their tools, each call approved by you
- **Long chats** are summarised with alias-fast once they get long, so they keep working
- **Maths, diagrams and previews**: LaTeX with KaTeX, Mermaid diagrams, live HTML/SVG previews; save code blocks as files
- **History** with search; personalised greeting; API key stored encrypted with the Android Keystore
- **Knowledge bases** (+ → Knowledge): collections of PDFs and text files indexed with `alias-qwen3-4b-embeddings` and re-ranked with
  `alias-qwen3-4b-reranker`; the index stays on the device and replies cite excerpts as [K1], [K2]
- **Speech with Drama 3** (+ → Speak): built-in voices, feelings, pace, whisper and an Expressions menu for pauses, laughs and tags;
  the assistant can also speak with the `generate_speech` tool
- **Voice cloning**: record a sample, pick an audio or video file, or fetch a link; Whisper transcribes it for Drama 3
- **Decide** (+ → Decide): the Clef decision model (`alias-clef`); write your own decisions and questions (yes/no, choice, score) and save them, or start from 73 examples; answers with probabilities
- **Proteins** (+ → Proteins…): the five molecular models (ESMFold2, BioEmu2, RFdiffusion3, BindCraft, Proteina-Complexa).
  They are job APIs, not chats: a job queues on a GPU for minutes to hours, the result archive is downloaded and kept
  on the phone (the service deletes its copy after 48 hours), and the backbone of the returned structure is measured
  before you trust it. Each job also leaves a chat in the history
- **Telegram** in Settings or `/telegram` explains how to set up the bot on a computer and opens it on your phone.
- **Update notice**: when GitHub has a newer release, a banner above the chat links to the new APK

Workspace file editing and the desktop `bla` subprocess integrations are unavailable on Android.

## Using the app

### Knowledge bases
1. **+ → Knowledge → New knowledge base…** (or Settings → Knowledge and decisions → Knowledge bases) and name it.
2. Open it and **Add documents**: PDFs and text files. Each is split into ~1200-character passages (200 overlap),
   embedded in batches with `alias-qwen3-4b-embeddings` (falls back to `alias-embeddings`) and stored on the device
   under `files/knowledge/<id>/` as `chunks.json` and `vectors.bin` (normalized little-endian floats).
3. Switch a base on for a chat in **+ → Knowledge**; active bases show above the message field.
4. Each question finds the 24 closest passages, `alias-qwen3-4b-reranker` keeps the best 6, and they go into the
   system prompt as [K1]…[K6]. Tap a citation under the reply to read the passage.

### Speech and voices (Drama 3)
- **+ → Speak (Drama 3)** turns the next messages into speech with `alias-voice-drama3` (`/audio/speech`); the clip plays
  in the chat and can be shared. The **Expressions** menu inserts pauses, laughs, whispers and other tags.
- Settings → Voice: voice (Adrian, Delia, Sheila or your own), feeling, pace, whisper, and whether the assistant may
  speak by itself with the `generate_speech` tool.
- **Clone a voice…**: record with the microphone, pick an audio/video file or give a direct link (YouTube pages are not
  supported). The sample is converted to 16 kHz mono WAV, transcribed with `faster-whisper-large-v3` (you can correct
  the text) and sent as `references[].audio_path` plus the transcript.
- Keep samples short (about 5 s). The server's time grows with the sample length, and samples longer than about 10 s
  currently exceed the gateway timeout and fail with 502. Samples at 44.1 kHz also fail, which is why the app converts
  everything to 16 kHz.

### Proteins
**+ → Proteins…** lists the five models. Pick one, fill in its form (each field's range is the service's own) and
submit. The job then queues on a GPU: the screen shows its stage, message and queue order — never a percentage or an
estimate, because the service publishes neither — and the result archive is fetched as soon as the job finishes,
because the service deletes it 48 hours later. Opening a result unpacks the archive, finds the structure, draws the
backbone and says whether the chain is physically possible at all: a finished job is **not** a sound result, and too
few sampling steps returns a well-formed file that is not a folded protein. Cancelling asks the job to stop; it may
still finish. Every job also appears in the chat history under the model's name.

### Decisions (Clef)
**+ → Decide (Clef)** opens the decision screen. Tap the decision name and choose **New decision**, a saved one
under **My decisions**, or one of 73 examples in 12 categories. Describe the situation (plain text or JSON), then
**Add question**: yes/no, a choice between options, or a score on levels from lowest to highest. Tap a question to edit
it. **Save as my decision** keeps it on the phone. It calls `POST /v1/systemone` with `alias-clef` and shows each answer with
probabilities.

## Permissions

Network access connects to the configured endpoint. Recording uses the microphone. The app can request notification, calendar, contacts and approximate location permissions when those features are used. See the [manifest](app/src/main/AndroidManifest.xml).

## Installing the APK
Download `Blablador-<version>-android.apk` from the
[releases](https://github.com/surak/blablador-ios/releases), open it on the phone and allow installing from that
source. It is signed with a development key, so installing a later build from another source may require
uninstalling first.

## Requirements

- Android 8.0 (API 26) or later
- A Blablador API key from the Blablador Token Generator (https://token.blablador.fz-juelich.de): Settings → Get a Blablador API key opens the approval page in the browser; sign in with your institution (JSC Login), check the code matches, press Approve and the key arrives in the app by itself (or paste a key made there)

## Building

Needs JDK 17 and the Android SDK (platform 35, build tools 35).

```bash
brew install openjdk@17 && brew install --cask android-commandlinetools
export JAVA_HOME=/opt/homebrew/opt/openjdk@17
export ANDROID_HOME=/opt/homebrew/share/android-commandlinetools
sdkmanager "platforms;android-35" "build-tools;35.0.0" "platform-tools"
echo "sdk.dir=$ANDROID_HOME" > local.properties

./gradlew assembleDebug        # app/build/outputs/apk/debug/app-debug.apk
./gradlew installDebug         # onto a connected device or emulator
./gradlew testDebugUnitTest    # unit tests (skills, memory, chat search, web pages, maths, history, MCP, streaming)
./gradlew assembleRelease      # app/build/outputs/apk/release/app-release.apk (signed with the debug key)
```

## Project structure

Start at [MainActivity](app/src/main/java/de/fz_juelich/blablador/MainActivity.kt) and [ChatViewModel](app/src/main/java/de/fz_juelich/blablador/ChatViewModel.kt). The [ui package](app/src/main/java/de/fz_juelich/blablador/ui) contains Compose screens and the [data package](app/src/main/java/de/fz_juelich/blablador/data) contains API, storage and tool implementations.

See the [Android guide](CLAUDE.md) for change-specific checks and the [shared guide](../shared/CLAUDE.md) for generated decision examples and built-in skills.
