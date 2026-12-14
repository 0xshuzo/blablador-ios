# Blablador for Android

Native Android client for [Helmholtz Blablador](https://helmholtz-blablador.fz-juelich.de), the OpenAI-compatible
LLM service of Forschungszentrum Jülich (`https://api.blablador.fz-juelich.de/v1`). Kotlin, Jetpack Compose and Material 3.
It is the Android counterpart of [blablador-ios](https://github.com/surak/blablador-ios) (Mac, iPhone and iPad).

[Commands](../docs/commands.md) · [Build](#building) · [Contribute](../CONTRIBUTING.md) · [Architecture](../docs/architecture/README.md) · [Release history](../docs/history.md)

## Installing the APK
Download `Blablador-<version>-android.apk` from the
[releases](https://github.com/surak/blablador-ios/releases), open it on the phone and allow installing from that
source. It is signed with a development key, so installing a later build from another source may require
uninstalling first.

### Verifying the APK

Every release is signed with the same certificate. Before installing, you can check that an APK came from this
project with [AppVerifier](https://github.com/soupslurpr/AppVerifier) or with `apksigner verify --print-certs`
from the Android SDK build tools. You should see:

<!-- signing-certificate: `make apk-release` checks this against the signed APK -->
```
de.fz_juelich.blablador
5D:1A:A0:C7:A7:9B:10:67:90:1F:BC:9D:1E:58:EA:28:04:6C:66:A3:23:78:56:F0:86:F2:1D:0B:54:08:6C:9E
```

If the fingerprint differs, don't install the APK.

## Requirements

- Android 8.0 (API 26) or later
- A Blablador API key from the Blablador Token Generator (https://token.blablador.fz-juelich.de): Settings → Get a Blablador API key opens the approval page in the browser; sign in with your institution (JSC Login), check the code matches, press Approve and the key arrives in the app by itself (or paste a key made there)

## Everyday use

- Type `/` to see commands. Choose a model and thinking effort, ask a question or dictate it.
  Use **Steer** on a queued message to interrupt the current reply.
- Attach photos, data files and PDFs with **+** or share them from another app. Settings → Documents
  selects local OCR or Blablador OCR. Use `/web` for search and `/python` for calculations and plots.
- Choose `/image`, `/video` or `/speech` for a media mode and `/text` to leave it.
  `/talk` starts a spoken conversation.
- Open `/connect` for MCP tools, `/skills` for reusable instructions or `/tasks` for scheduled work.
  `/telegram` explains how to set up a bot on your computer and opens it on your phone.
- Search earlier chats and review saved facts in Settings. See [storage and memory](../docs/architecture/storage.md).
  The native Mac workspace file tools and desktop `bla` integrations require a computer.

## Feature guides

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
