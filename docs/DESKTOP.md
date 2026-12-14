# Aura for Windows

A native Windows app for Aura, written in Rust (`desktop/`). It talks to the **same backend** as the
phone app, so search, home, albums, artists, playlists, radio and lyrics are identical. The interface
is drawn with [rust-glass](https://crates.io/crates/rust-glass): real Liquid Glass on the GPU —
refraction, blur and rim light that bend whatever scrolls underneath — with spring animations.

![Home](screenshots/desktop-home.jpg)

## Get it

Every push to `main` builds `aura-desktop-<version>-<commit>.exe` with GitHub Actions
(**Actions → Windows app**) and attaches it to the `v<version>` pre-release next to the APK.
It's a single file: download it and run it. Windows SmartScreen may warn the first time because the
file isn't code-signed — choose *More info → Run anyway*.

Needs Windows 10 or 11 with DirectX 12 or Vulkan (any GPU from the last ten years).

## What's in it

- **Home, Search, Album, Artist, Playlist and Genre pages** from the Aura server, with covers, shelves,
  charts and genre tiles. Search as you type; songs from your PC that match show up first.
- **Library:** Liked Songs, your playlists (right-click a song → *Add to …* / *New playlist with this
  song*), Recently played. Stored on the PC in `%APPDATA%\Aura\library.json`.
- **On this PC:** add music folders (button, or drop a folder onto the window). FLAC, ALAC, WAV, AIFF,
  MP3, AAC/M4A and Ogg Vorbis, with tags and cover art read from the files. Drop a single file
  to play it straight away.
- **Player:** queue, shuffle, repeat (all / one), seek, volume, *Play next*, *Add to queue*, *Start
  radio*. Media keys, Bluetooth headset buttons and the Windows media flyout control Aura and show the
  cover.
- **Now playing:** big cover over a blurred wash of it, with three tabs —
  - **Lyrics:** synced lines that follow the song; click a line to jump there.
  - **Queue:** what's next; click to jump, right-click to remove.
  - **Visualizer:** the same braille-dot "currents" scene as the phone app, driven by the music.
    Switch on **PC output** to visualise anything the PC plays (Spotify, YouTube, Apple Music…) through
    WASAPI loopback — no recognition, nothing recorded.
- **Sound:** decoding by Symphonia, 32-bit float output through WASAPI at the device's mix rate
  (high-quality resampling with rubato when the file's rate differs), 5.1/7.1 folded down to stereo.
  Follows the Windows default output device when you switch it.

![Lyrics](screenshots/desktop-lyrics.jpg)
![Visualizer](screenshots/desktop-visualizer.jpg)

## Shortcuts

| Key | |
|---|---|
| Space | Play / pause (not while typing) |
| Ctrl + → / ← | Next / previous |
| Ctrl + L | Like the current song |
| Ctrl + F | Search |
| Alt + ← | Back |
| Esc | Close Now playing |

## Log

`%LOCALAPPDATA%\Aura\aura.log` (Settings → About → *Open the log*) records each song started, where it
ended versus its length, buffer underruns, output-device changes and errors. Send it along when
something misbehaves.

## Settings

*Settings → Server* points the app at another backend (it checks `/health` before saving). Also there:
glass tint, the cover-art backdrop, reduce motion, and your music folders. Settings live in
`%APPDATA%\Aura\settings.json`, cached covers in `%LOCALAPPDATA%\Aura\art`.

## Build it yourself

```powershell
# Rust from https://rustup.rs (stable, MSVC)
cd desktop
cargo run --release
```

`cargo test` runs the unit tests (models, palette, decoder helpers, visualizer analyser). On Linux the
same code builds too (`libasound2-dev libdbus-1-dev pkg-config libssl-dev`), which is how the UI is
checked headlessly: `cargo run --features shot -- <folder>` renders screenshots with demo content.

## Layout of the code

| File | |
|---|---|
| `main.rs` | window options and icon |
| `app.rs` | state, navigation, queue, sidebar, player bar, Now playing, shortcuts |
| `pages.rs` / `ui.rs` | the pages; song rows, cards, shelves, menus |
| `api.rs` / `model.rs` | the Aura HTTP API (`/v1`) and its JSON types |
| `audio.rs` | decoder thread + WASAPI output (cpal), streaming over HTTP with seeking |
| `viz.rs` | spectrum analyser, loopback capture and the dot-scene renderer |
| `library.rs` | likes, playlists, history, folder scanning (lofty tags) |
| `art.rs` / `palette.rs` | cover cache (memory + disk) and colours from covers |
| `media_keys.rs` | Windows System Media Transport Controls |
