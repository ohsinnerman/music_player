# Aura for Windows

A native Windows app for Aura, written in Rust (`desktop/`). It talks to the **same backend** as the
phone app, so search, home, albums, artists, playlists, radio and lyrics are identical. The interface
is drawn with [rust-glass](https://crates.io/crates/rust-glass): real Liquid Glass on the GPU —
refraction, blur and rim light that bend whatever scrolls underneath — with spring animations.

![Home](screenshots/desktop-home.jpg)

## Get it

Run **Actions → Windows app → Run workflow** on GitHub to build `aura-desktop-<version>-<commit>.exe`;
it's attached to the `v<version>` pre-release next to the APK. (It no longer runs on every push —
or [build it yourself](#build-it-yourself).)
It's a single file: download it and run it. Windows SmartScreen may warn the first time because the
file isn't code-signed — choose *More info → Run anyway*.

Needs Windows 10 or 11 with DirectX 12 or Vulkan (any GPU from the last ten years).

## What's in it

- **Home, Search, Album, Artist, Playlist and Genre pages** from the Aura server, with covers, shelves,
  charts and genre tiles. Search as you type; songs from your PC that match show up first.
- **Account (optional):** sign in with the same account as the phone and your likes, playlists and
  recently played are the same on both. Whatever you liked or made before signing in moves into the
  account. Songs on this PC never go to the server. The sign-in is kept in Windows Credential
  Manager; Settings → Account has rename, change password, sign out (here / everywhere) and delete.
- **Library:** Liked Songs, playlists (right-click a song → *Add to …* / *New playlist with this
  song*; right-click a playlist to rename or delete it), Recently played. Without an account it's
  all kept on the PC in `%APPDATA%\Aura\library.json`.
- **On this PC:** add music folders (button, or drop a folder onto the window). FLAC, ALAC, WAV, AIFF,
  MP3, AAC/M4A and Ogg Vorbis, with tags and cover art read from the files. Browse as **Songs,
  Albums or Artists**. Songs without a cover in the file (or a cover.jpg next to it) get their
  album's cover from the web, looked up automatically after each scan and cached; artists get a
  photo. Album and artist pages add details from the web (summary, genres, label). Drop a single file to play it straight away.
- **AI for songs on this PC** (same pipeline as the phone, on your server): lyrics come from a
  `.lrc` next to the file or its LYRICS tag first; otherwise the server identifies the song from its
  tags and file name (Groq AI tidies messy names) and finds lyrics on LRCLIB; if that fails and
  *Listen to identify songs* is on, a 20-second clip is sent for Whisper to hear. What it learns
  fills in missing titles and artists. Now playing offers *Listen to identify it* / *Search again*;
  On this PC has *Find lyrics for all songs*.
- **Player:** queue, shuffle, repeat (all / one), seek, volume, *Play next*, *Add to queue*, *Start
  radio*. Media keys, Bluetooth headset buttons and the Windows media flyout control Aura and show the
  cover.
- **Now playing:** big cover over a blurred wash of it, with three tabs —
  - **Lyrics:** synced lines that follow the song; click a line to jump there.
  - **Queue:** what's next; click to jump, right-click to remove.
  - **Visualizer:** four scenes to swipe between (drag sideways, the arrows or dots, or ← / →):
    **Currents** (the phone's braille-dot scene), **Drift**, **Halo** and **Element** — the ATHS
    design ported exactly from its Python original (`docs/aths/`): your `element.png` drawn as
    tone-matched ASCII on white paper that breathes with the bass, sends shockwaves out on beats and
    bleeds with loudness, while the whole white canvas drains into its core as glyphs that thicken
    and turn into `- \ | /` streaks. It fills the whole view like the other scenes, at the screen's
    own pixels: 213 columns across (9 × 18 px cells at 1920 px wide), glyphs in Consolas like the
    original (the bundled DejaVu Sans Mono if Windows has no Consolas), nothing scaled. It listens
    to the exact samples being played (or PC output). **Choose image** (or drop a PNG/JPG on the
    window) draws another picture; **Default image** goes back to the design's. Switch on **PC output** to visualise anything the PC plays (Spotify, YouTube, Apple Music…) through
    WASAPI loopback — no recognition, nothing recorded.
- **Sound & equalizer:** 10-band EQ (drag the points, double-click to reset a band) with presets
  and the live response curve; **headphone correction** from AutoEq (search your headphones); a
  preamp that keeps boosts from clipping; **ReplayGain** (track / album, preamp, gain for untagged
  songs, clipping protection from the peak tags). Same filters as the phone.
- **Play on TVs & speakers** (the cast button in the player bar): Google Cast devices and DLNA
  receivers/speakers are found automatically. With an Aura TV-screen app id (Settings → Play on TVs
  & speakers) a Chromecast shows lyrics, colours and up next; otherwise Google's standard screen.
  Songs on this PC are served from the PC (Windows asks once to let Aura through the firewall —
  allow *private networks*). Yamaha MusicCast receivers also get power, input, sound program and
  volume controls. Google Cast plays up to 96 kHz; use DLNA for 176/192 kHz files.
- **Audio engine:** decoding by Symphonia, 32-bit float output through WASAPI at the device's mix
  rate (high-quality resampling with rubato when the file's rate differs), 5.1/7.1 folded down to
  stereo. Follows the Windows default output device when you switch it.

![Lyrics](screenshots/desktop-lyrics.jpg)
![AI for songs on this PC](screenshots/desktop-ai-lyrics.jpg)
![On this PC](screenshots/desktop-on-this-pc.jpg)
![Sound & equalizer](screenshots/desktop-sound.jpg)
![Play on TVs & speakers](screenshots/desktop-cast.jpg)
![Visualizer — Currents](screenshots/desktop-visualizer.jpg)
![Visualizer — Drift](screenshots/desktop-visualizer-drift.jpg)
![Visualizer — Halo](screenshots/desktop-visualizer-halo.jpg)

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

On Windows 10/11:

1. Install **Rust** from <https://rustup.rs> (choose the default, *stable-x86_64-pc-windows-msvc*).
2. If rustup asks for them, install **Visual Studio Build Tools** with *Desktop development with C++*
   (the MSVC linker and Windows SDK).
3. Get the code and run it:

```powershell
git clone https://github.com/ohsinnerman/music_player.git   # or: git pull, if you have it
cd music_player\desktop
cargo run --release              # builds and starts Aura (the first build takes a few minutes)
cargo build --release            # just builds: desktop\target\release\aura.exe
```

`cargo test` runs the unit tests (models, palette, decoder helpers, visualizer analyser). On Linux the
same code builds too (`libasound2-dev libdbus-1-dev pkg-config libssl-dev`), which is how the UI is
checked headlessly: `cargo run --features shot -- <folder>` renders screenshots with demo content.

## Layout of the code

| File | |
|---|---|
| `main.rs` | window options and icon |
| `app.rs` | state, navigation, queue, sidebar, player bar, Now playing, shortcuts |
| `app_account.rs` / `account.rs` | sign-in, synced library, account settings, Credential Manager |
| `app_ai.rs` / `ident.rs` / `lrc.rs` | identifying songs on this PC, lyrics cache, the Whisper clip, LRC |
| `app_local.rs` | On this PC: songs / albums / artists, web details |
| `app_sound.rs` / `dsp.rs` | Sound & equalizer page; EQ, AutoEq and ReplayGain maths |
| `app_cast.rs` / `cast/` | casting: discovery, Google Cast (CASTV2), DLNA (UPnP), MusicCast, LAN media server |
| `pages.rs` / `ui.rs` | the pages; song rows, cards, shelves, menus |
| `api.rs` / `model.rs` | the Aura HTTP API (`/v1`) and its JSON types |
| `audio.rs` | decoder thread + WASAPI output (cpal), streaming over HTTP with seeking |
| `viz.rs` | spectrum analyser, loopback capture and the dot-scene renderer |
| `viz2.rs` | the Drift and Halo scenes, the scene list |
| `ascii.rs` / `assets/ascii/` | Element (ATHS, `docs/aths/PORTING.md`): sound analysis, image prep, glyph masks rendered from the font at the screen's cell size, tone matching, ripples, the canvas flow; tests against the Python original's numbers (`tests/aths/`) |
| `library.rs` | likes, playlists, history, folder scanning (lofty tags) |
| `art.rs` / `palette.rs` | cover cache (memory + disk) and colours from covers |
| `media_keys.rs` | Windows System Media Transport Controls |
