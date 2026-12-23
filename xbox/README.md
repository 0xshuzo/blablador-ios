# Blablador for Xbox

Use a controller and the on-screen keyboard to chat with Blablador on a TV. The Xbox app has a
single text conversation and uses the default Blablador model. For tools, attachments or multiple
chats, see the [other clients](../README.md#choose-a-client).

## Start a chat

1. For a Developer Mode console, look for the matching `Blablador-<version>-xbox.appx` and
   `Blablador-<version>-xbox.cer` in [release assets](https://github.com/surak/blablador-ios/releases).
   The sideload build is packaged for installation through the Xbox Device Portal.
2. Get an API key from the [Token Generator](https://token.blablador.fz-juelich.de/tokens/new).
   Enter it on the first screen and select **Save**.
3. Focus **Ask Blablador**, enter a question and select **Send**. Wait for the answer before sending
   another prompt. A slash-prefixed line is sent as text.

The app keeps the key as text in its UWP local folder. The conversation lives in memory. Previous
messages in the current conversation go to the service with each new question.

## Develop on Windows

The [UWP host](src/main.rs) renders egui with Direct3D 11 and translates pointer and keyboard input.
[Chat](src/chat.rs) handles messages and API requests. This target builds separately from the
[Rust desktop app](../desktop/README.md).

From `xbox/` with the Windows build tools and Rustup installed, compile the UWP executable.

```powershell
rustup toolchain install nightly --profile minimal --component rust-src
cargo +nightly build --release -Z build-std=std,panic_abort --target x86_64-uwp-windows-msvc
```

Compilation alone produces a binary. The [Xbox workflow](../.github/workflows/xbox.yml) fills in the
manifest, builds the assets, packages the app and signs the sideload build. For changes, verify
controller focus, text entry and TV margins on a console. See the [component guide](AGENTS.md).
