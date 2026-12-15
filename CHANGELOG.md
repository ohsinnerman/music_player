# Changelog

## 1.3.5-beta — 2026-12-16

- **Windows, Element:**
  - **Fills the whole view** like Currents, Drift and Halo (no more letterboxed window).
  - **Drawn at the screen's own pixels:** 213 columns across, whole-pixel cells (9 × 18 at 1920 px
    wide); glyphs rendered at exactly that size, nothing scaled.
  - **The design's own element** (`element.png`) is built in and shown by default; **Choose image**
    still draws another picture, **Default image** goes back.
  - **Glyphs in Consolas**, like the design's reference frames (the bundled DejaVu Sans Mono if
    Windows has no Consolas).
- **Phone:** the Element visualizer is removed; the phone's visualizer is Currents again.

## 1.3.4-beta — 2026-12-15

- **Element is now the ATHS design, exactly** (ported from its Python original and `PORTING.md`,
  both now in `docs/aths/`), on Windows and on the phone:
  - the same frame and grid (Windows: 16:9, 213 × 60 cells; phone: full screen like Currents, a 9:16
    frame of 120 × 106 cells), letterboxed in black;
  - the same sound analysis on the samples actually being played (RMS level, 32 peak bands from a
    2048-sample Hann window), envelopes, beats and shockwaves;
  - the same image handling (paper level, core pivot, area-averaged map, bilinear sampling) and tone
    matching from glyph coverage measured on the masks the app draws with (6 × 12, 9 × 18 or
    12 × 24 px cells, whichever fits the screen);
  - the canvas as particles exactly like `flow.py` (≈ 9k glyphs draining at speed ∝ 1/r, Poisson
    refill at the rim, density ramp and morphing, streaks and trails, dissolving into the core).
  - Checked against the original: the element's per-cell greys match within one grey level, the
    sound analysis to 1e-15.
- Phone: the scene readouts sit on dark pills over the white paper.

## 1.3.3-beta — 2026-12-15

- **New visualizer: Element** (the ATHS design), on the phone and on Windows. A picture drawn as
  tone-matched ASCII on white paper — every cell gets the glyph whose ink matches the picture's
  darkness, deepening to solid black in its core. Bass pulses it, beats send ripples through it,
  highs make the glyphs flicker faster, loudness bleeds the edges. The white canvas around it is a
  field of glyphs streaming into the core, stretching into `| / \ -` streaks as they speed up.
  **Choose image** to use your own picture (a dark shape on a light background works best);
  **Stand-in** goes back to the built-in one.
  - **Phone:** swipe sideways over the visualizer (or tap the dots under it) to switch between
    Currents and Element.
  - **Windows:** the fourth scene after Currents, Drift and Halo; you can also drop an image on the
    window.
- The Windows build no longer runs on every push: run **Actions → Windows app** when you want an
  `.exe`, or build it locally (`cd desktop && cargo run --release`, see docs/DESKTOP.md).

## 1.3.2-beta — 2026-12-14

- **Windows: three visualizers to swipe between** in Now playing → Visualizer: **Currents** (the
  braille-dot scene), **Drift** (a slow, grainy field of colour folding over itself, breathing
  with the bass, rippling on kicks) and **Halo** (the spectrum as a ring of light, shockwaves on
  kicks, sparks in orbit). Drag sideways, use the arrows or dots, or ← / → on the keyboard; the
  choice is remembered. All take their colours from the playing song's cover and work with
  "PC output" too.

## 1.3.1-beta — 2026-12-14

- **Windows: album covers for songs on this PC.** Songs whose files have no cover (and no
  cover.jpg / folder.jpg) get their album's cover from the web through your server
  (`/enrich/album`), like the phone. Looked up automatically after every scan, gently (about one
  album a second), cached for 30 days (albums with nothing found are retried the next day). Artist
  photos for the Artists view too. "Get covers & details" on On this PC asks again on demand; a
  cover inside the file always wins. Covers also go to TVs when casting.
- Covers that fail to download are now written to the log (the first 25), with the reason.

## 1.3.0-beta — 2026-12-14

Aura for Windows catches up with the phone app.

- **Accounts:** sign in or create an account (Credential Manager keeps the sign-in). Likes,
  playlists and recently played sync with the phone; what you liked or made before signing in
  moves into the account; songs on this PC stay on this PC. Rename and delete synced playlists,
  change name / password, sign out (here or everywhere), delete the account.
- **AI for songs on this PC:** lyrics from a `.lrc` file or the file's LYRICS tag first, then the
  server's `/identify` (tags + file name → LRCLIB, Groq AI when names are messy), then — if
  allowed — a 20-second clip to `/identify/audio` (Whisper). Real titles/artists fill in what
  untagged files lack. "Listen to identify it" and "Search again" in Now playing; "Find lyrics for
  all songs" works through the library gently. Results are cached.
- **On this PC:** Songs / Albums / Artists with a filter; album and artist pages with track
  numbers and details from the web (`/enrich`: summary, genres, label, artist photo, fans).
- **Sound & equalizer:** 10-band EQ with draggable bands, the response curve and presets; AutoEq
  headphone correction (search your headphones); ReplayGain track/album with preamp, untagged-song
  gain and clipping protection. The same RBJ filters as the phone, applied live.
- **Play on TVs & speakers:** Google Cast (Aura's TV screen with lyrics and colours, or the
  standard screen) and DLNA renderers, found automatically; Yamaha MusicCast power / input / sound
  program / volume. Songs on this PC are served from the PC with seeking; the queue, seek and
  volume follow the TV.
- Tested against the real backend locally (accounts end to end) and against a pretend Chromecast
  and DLNA renderer.

## 1.2.9-beta — 2026-12-14

Windows app fixes from the first run on a real PC.

- **Server connection:** fixed "native-tls: unable to find any user-specified roots in the final cert
  chain". The app now trusts Windows' own certificate store instead of a bundled list, so home,
  search, streaming and lyrics load (also behind antivirus HTTPS scanning or a company proxy).
- **FLAC playing through to the end, without gaps:** the sound thread now waits a few microseconds for
  the audio buffer instead of outputting a whole buffer of silence when it was busy; 2 s decoded
  ahead instead of 1 s (OneDrive / slow-disk files); the output device is re-opened only on a real
  device change (a failed name lookup used to tear the stream down); a song that is still decoding
  can no longer be marked finished by the previous song's decoder; a damaged frame or a read hiccup
  is skipped instead of stopping the song.
- **Log file** at `%LOCALAPPDATA%\Aura\aura.log` (Settings → About → Open the log): songs started,
  where each ended versus its length, buffer underruns, device changes and errors.
- Tested: FLAC 16/44.1, 24/96, 24/192, 5.1, big embedded covers, ID3-tagged and damaged files all
  decode to the last sample.

## 1.2.8-beta — 2026-12-14

- **Aura for Windows** (`desktop/`, Rust): a native PC app on the same backend, built by GitHub
  Actions into a single `aura-desktop-<version>.exe` on the release. Real **Liquid Glass** UI with
  rust-glass (GPU refraction, blur, springs): glass sidebar, player bar, menus and dialogs over a
  blurred wash of the current cover.
- Home, Search (with matches from your PC first), Album, Artist, Playlist, Genre, Library, Liked
  Songs, Recently played, your playlists, **On this PC** (music folders, drag & drop) and Settings.
- Player: queue, shuffle, repeat, radio, play next / add to queue, seek and volume; Windows media
  keys and the media flyout; Now playing with **synced lyrics** (click to seek), the **queue**, and the
  braille-dot **visualizer** ported from the phone — optionally following everything the PC plays via
  WASAPI loopback.
- Audio: Symphonia decoding (FLAC, ALAC, WAV, AIFF, MP3, AAC, Vorbis), 32-bit float WASAPI
  output, rubato resampling, streaming with seeking; follows the default output device.

## 1.2.7-beta — 2026-12-14

- **Visualizer** in the player (waveform button next to Lyrics): a "currents" scene after the
  ascii.in.motion reels — glossy lines parting around a chrome ball, a hot line in and a warm trail
  out, drawn as braille-style dots on the GPU and driven by the music (bass, kick, mids, highs and
  the spectrum). Colours from the cover.
- **Sound source, no song recognition:** Aura's own output, read at the speaker's playout position so
  it's in sync; or, with **phone** switched on, Android's output-mix visualizer, which follows other
  apps such as Apple Music or Spotify (asks for the microphone-class permission once; nothing is
  recorded).
- **Smoother chrome:** no shadows under floating surfaces in dark mode (invisible on black, but
  Android redrew them on every animation frame — mini player morph, sheets); the living artwork
  pauses while the visualizer covers it; the dock's ember highlight has a lighter edge.

## 1.2.6-beta — 2026-11-12

Liquid glass removed; solid, animated dark chrome instead.

- **Removed all liquid glass:** Haze Material 3 glass, Aura's own GPU lens (`aura-liquid-glass` module),
  Apple's Liquid Glass on iOS (`expo-glass-effect`), the expo-blur backdrop, the Settings → Glass slider
  and the Haze toggle. Saved settings drop the old glass values on update.
- **New `Surface`** for the dock, mini player, sheets, toasts, cast volume overlay, top bar, search field
  and sign-in card: solid layered colours from the theme, hairline edge, a faint top light and a soft
  shadow on floating pieces. Same look on every phone, nothing to blur.
- **Dock:** an ember highlight slides (with a small stretch) between tabs; the active icon cross-fades to
  ember with a pop and its label brightens; search lights up ember while open.
- **Toasts** carry a green / red wash for success / error.
- **Palette:** dark layers re-stepped (`#09090C` → `#0F0F14` → `#16161D` → `#1E1E27`, chrome `#18181F`)
  so floating pieces separate cleanly from the page; light theme gets white chrome with an ink hairline.

## 1.2.5-beta — 2026-11-10

Google Cast, after the first good run of Aura's TV screen on a 2013 Chromecast.

- **Volume buttons control the Chromecast** while casting, in 5 % steps, also while paused, with an
  on-screen level overlay. The phone's own volume is left alone. Aura's slider follows volume changes
  made anywhere (TV remote, Google Home, another phone) and no longer jumps back while you drag it.
- **Song changes:** status from the previous song is ignored (no double skips, no progress-bar jumps
  after skip / seek); play shows as playing straight away; 96 kHz+ songs are stepped over in one go
  with one message; after 3 failed songs in a row Aura stops instead of running through the queue.
- **Aura's screen falls back to Google's** when it can't start on a device, and says so, instead of
  failing the cast.
- **Device list:** tapping a device that dropped off the list (restarted / changed address) searches
  again and retries once. The stray "didn't answer" warnings 20 s after a failed tap are gone.
- **TV screen sheet** shows each device's IP address and model.
- **Diagnostics:** Cast errors in plain words with Cast's own reason next to the code (e.g. "Bedroom TV
  ended the cast — <reason> (code 2160)"); repeats folded into one line with a count; every line says which version
  wrote it; casting milestones (connected, which screen, what's playing); a *Casting* section in the
  shared report (devices, IPs, screens); the preview in Settings shows only problems.

## 1.2.4-beta — 2026-11-10

Google Cast fixes from the first real Chromecast test.

- Fixed: the Google Cast device list was read off the main thread ("Must be called from the main thread"); the list is now cached by the main thread and read from there.
- Fixed: casting failed with "Cannot convert '[object Object]' to a Kotlin type" — the load request (with lyrics / up next that can be null) now goes to the native side as JSON.
- Fixed: setting Aura's TV screen App ID hid every Chromecast that can't run it yet (unpublished app, device not registered or not restarted). Devices now always show up; ones that can't run Aura's screen play with Google's screen, and the picker says so.
- TV screen sheet lists your Cast devices and whether each one shows Aura's screen yet.
- The "Playing on" card says which TV screen the session uses.

## 1.2.3-beta — 2026-11-10

The 1.1.0-beta line so far (from here on every commit bumps the version by one, see CLAUDE.md).

Focus: speed, stability, sound quality, receivers, library.

- Optimization and bug-fix pass
  - JS bundle 27% smaller (6.4 → 4.7 MB): icons are imported one by one instead of the whole set
  - Saving settings / library no longer re-writes everything on every change (writes are batched)
  - Long lists render in smaller batches; folder imports keep the UI responsive and show "Found N songs…"
  - Fixed: songs imported from files or folders were named after the Android document id
    ("primary%3AMusic%2F…" or "audio%3A1234"), which hurt title guessing and identification.
    Real file names are now used, and existing songs are repaired on first launch
  - Crash screen with "Try again" instead of a blank app; Settings → Diagnostics shows recent errors and
    playback failures and can share them
- Sound (Settings → Sound & equalizer, [docs/SOUND.md](docs/SOUND.md))
  - 32-bit float output: 24-bit files are no longer reduced to 16-bit
  - 10-band EQ with presets, plus AutoEq headphone correction (~8 800 measured models), no-clip pre-amp
  - ReplayGain track / album with pre-amp, fallback gain and clipping prevention (FLAC, Ogg, Opus R128, MP3, M4A tags)
  - 5.1 / 7.1 → stereo downmix (ITU coefficients)
  - Bit-perfect USB DAC mode on Android 14+ (falls back to the song's own rate when the DAC can't)
  - The Audio quality sheet shows the float stage, applied processing and bit-perfect state
- Play on (docs/DLNA.md)
  - Google Cast: Chromecast, Google TV, Nest speakers, Cast-enabled TVs / receivers and speaker groups, original file
  - Redesigned Spotify-style picker: device that's playing (with song, volume, controls), This phone, Google Cast, DLNA — with TV / speaker / receiver / group icons
  - Yamaha MusicCast remote: power, volume in dB, mute, zones, input, Pure Direct, sound programs, enhancer, sleep
- Library (docs/LOCAL_MUSIC.md)
  - Albums and Artists shelves and pages for the songs on your phone
  - Covers for albums without art, artist photos, year, label, genres and Wikipedia summaries (Deezer, MusicBrainz / Cover Art Archive, Wikipedia; AI only disambiguates); cached for offline use
  - "Is it really lossless?" check: spots FLACs made from MP3/AAC, upsampled Hi-Res and 24-bit padded from 16-bit
- Aura's own Chromecast / Google TV screen (custom Cast receiver at `/cast/receiver`): cover on its
  colours, quality badge, progress, up next and synced lyrics; light enough for the 1st-gen Chromecast.
  Set up in Settings → TV screen (needs a Cast App ID). Files above 96 kHz now give a clear message on
  Google Cast instead of failing silently.
- Android Liquid Glass now drawn by Haze 2.1 (`haze-glass` + Material 3 Glass Style): refraction,
  depth blur, specular, edge light and chromatic aberration on every glass surface (Android 13+;
  Settings → Haze glass switches back to Aura's own lens). The app now builds with Kotlin 2.3.20.
- iOS ([docs/IOS.md](docs/IOS.md))
  - Apple's Liquid Glass (iOS 26, `UIGlassEffect`) on every glass surface, following the Glass slider; system blur on older iOS
  - Manual *iOS build* workflow: unsigned IPA from Xcode 26 on macOS 26, attached to the pre-release

## 1.0.0-alpha — 2026-11-09

First public alpha: commit `9812ede`, APK `aura-1.0.0-9812ede.apk` (attached to the `latest` release).

- Streaming from Audius / Deezer previews / Jamendo, search, radio, library, playlists, accounts with sync
- Full-screen player with living artwork, synced lyrics (LRCLIB), queue, sleep timer, lock-screen controls
- Light / dark themes; glass material slider (Liquid Glass ↔ Frosted ↔ Opaque) with a GPU refraction lens on Android 13+
- Your own music: FLAC, WAV, MP3, M4A (AAC/ALAC), OGG, Opus, AIFF from files or folders; on-device tag, cover and lyrics reading
- AI song identification and lyrics (tags → file name → Groq LLM → Whisper listening)
- Audio quality badges and a Poweramp-style signal path
- Play on Wi-Fi receivers (DLNA), original file, Android mixer bypassed
- Backend: Express 5 on Vercel, MongoDB, rotating refresh tokens, rate limits
