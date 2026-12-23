# Xbox

This crate hosts egui directly on a UWP CoreWindow with Direct3D 11. It has its own
[input and rendering loop](src/main.rs) and [single-conversation client](src/chat.rs). Keep controller pointer
input, system keyboard activation and the TV-safe margins in mind when changing layout.

Only the default model and token generator constants come from [shared](../shared/src/lib.rs). Test edits to
those constants here too. The desktop egui app uses a different host and chat loop.

Use the Windows nightly toolchain and `rust-src` as shown in the
[Xbox workflow](../.github/workflows/xbox.yml). Check the UWP target and package version mapping there when
changing [Cargo.toml](Cargo.toml) or [AppxManifest.xml](AppxManifest.xml). The standard Rust PR job does not
build this target.
