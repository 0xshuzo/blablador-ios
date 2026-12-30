# Blablador documentation

[Install a client](https://surak.github.io/blablador-ios/#install) · [Compare commands](commands.md) · [Build from source](../CONTRIBUTING.md#building-and-testing)

## Using Blablador

| I want to… | Start here |
| --- | --- |
| Chat, attach a document or use a knowledge base | [Mac, iPhone and iPad](../Blablador/README.md) · [Android](../android/README.md) |
| Use the Rust GUI | [Windows, Linux, Raspberry Pi and Mac](../desktop/README.md) |
| Use Blablador on a TV | [Xbox](../xbox/README.md) |
| Run a coding agent | [Install bla](../cli/README.md#install) · [Terminal sessions](../cli/docs/terminal.md) · [Permissions](../cli/docs/configuration.md#permissions) |
| Find a CLI command in an app | [Command map and alternative controls](commands.md) |
| Connect a different client | [API documentation](https://surak.github.io/blablador-ios/model-shims.html) |

## Working on the repository

| Question | Reference |
| --- | --- |
| Which client owns this behavior? | [System map](architecture/README.md) · [Command dispatch](architecture/agent-engine.md) |
| How does a reply become a saved conversation? | [Turn lifecycle](architecture/conversations.md) · [Credentials and storage](architecture/storage.md) |
| What runs locally or uses a separate service? | [Integrations](architecture/integrations.md) · [CLI plugins](../cli/docs/plugins.md) |
| What should I build, test and document? | [Contributing](../CONTRIBUTING.md) · [Component guides](../AGENTS.md) |
| How should Blablador look and sound? | [Style guide](style-guide.md) |
| How does a version reach users? | [Release process](development/releases.md) · [Project history](history.md) |
| Review a pull or merge request with Blablador | [CI review](development/ci-review.md) |

## Where to put a change

Keep client usage beside the client, cross-client comparisons here, implementation notes in
[architecture/](architecture/) and maintainer procedures in [development/](development/).
Link to the existing owner of a topic instead of copying instructions into each README.

This directory is also the **GitHub Pages web root**. [index.html](index.html), [privacy.html](privacy.html),
[model-shims.html](model-shims.html) and their artwork and video have public URLs. The shell and
PowerShell installers ([CLI on Unix](install.sh), [CLI on Windows](install.ps1) and
[Windows app](app.ps1)) are invoked directly from outside this repository. Preserve these paths when
organizing Markdown. [View the published site](https://surak.github.io/blablador-ios/).
