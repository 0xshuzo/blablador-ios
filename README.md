<p align="center">
  <img src="docs/logo.svg" width="104" alt="Blablador">
</p>

# Blablador

Chat with [Helmholtz Blablador](https://helmholtz-blablador.fz-juelich.de) from your phone, computer,
terminal or Xbox. Ask a question about a PDF, speak to a model or work on a codebase with `bla`.

**[Download](https://surak.github.io/blablador-ios/#install)** ·
[Watch the demo](https://surak.github.io/blablador-ios/#demo) ·
[Compare commands](docs/commands.md) · [All guides](docs/README.md)

## Choose a client

| Device | Get started |
| --- | --- |
| Mac | [Native SwiftUI app](Blablador/README.md) · [Homebrew](#mac-with-homebrew) · [Rust desktop alternative](desktop/README.md) |
| iPhone or iPad | [Apple guide](Blablador/README.md) · [Build from source](CONTRIBUTING.md#apple-builds) |
| Android | [Install the APK](android/README.md#installing-the-apk) |
| Windows | [x86-64 installer](https://github.com/surak/blablador-ios/releases/latest/download/Blablador-windows-setup.exe) · [ARM64 installer](https://github.com/surak/blablador-ios/releases/latest/download/Blablador-windows-arm64-setup.exe) |
| Linux or Raspberry Pi | [Desktop downloads](desktop/README.md#installation) |
| Terminal | [Install the bla coding agent](cli/README.md#install) |
| Xbox | [Developer Mode guide](xbox/README.md) |

[Documentation](https://surak.github.io/blablador-ios/guide.html) ·
[Examples](https://surak.github.io/blablador-ios/guide.html#examples) ·
[Terminal walkthrough](https://surak.github.io/blablador-ios/guide.html#cli)

### Mac with Homebrew

```sh
brew install --cask surak/tap/blablador
```

The [cask](https://github.com/surak/homebrew-tap) installs the native Mac app and links `bla`.
A [Mac DMG](https://github.com/surak/blablador-ios/releases/latest) is also available.

## First conversation

In the app, choose **Settings → Get a Blablador API key**. In the terminal, run `bla login`.
Check the code in the browser and approve. You can also paste a key from the
[Token Generator](https://token.blablador.fz-juelich.de). On Xbox, enter it on the first screen.

The default endpoint is `https://api.blablador.fz-juelich.de/v1`. The service receives the question
and any included context. See [what leaves the device](docs/architecture/storage.md#what-leaves-the-device).

## Contribute

[Build and test](CONTRIBUTING.md) · [System diagrams](docs/architecture/README.md) ·
[Agent instructions](CLAUDE.md) · [Release history](docs/history.md) · [MIT license](LICENSE)

Copyright (c) 2025 Helmholtz-Zentrum Jülich
