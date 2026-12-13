//! Windows System Media Transport Controls: keyboard media keys, the volume-flyout
//! media panel and Bluetooth headset buttons control Aura, and show the cover + title.

use crossbeam_channel::{Receiver, Sender, unbounded};

#[derive(Clone, Copy, Debug)]
pub enum MediaKey {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    SeekTo(f64),
    SeekBy(f64),
}

pub struct MediaKeys {
    pub rx: Receiver<MediaKey>,
    #[cfg_attr(not(windows), allow(dead_code))]
    tx: Sender<MediaKey>,
    #[cfg(windows)]
    controls: Option<souvlaki::MediaControls>,
    last: (String, bool),
}

impl MediaKeys {
    pub fn new() -> Self {
        let (tx, rx) = unbounded();
        Self {
            rx,
            tx,
            #[cfg(windows)]
            controls: None,
            last: (String::new(), false),
        }
    }

    /// Hooks into the window once it exists (needs its HWND on Windows).
    #[allow(unused_variables)]
    pub fn attach(&mut self, window: &rust_glass::winit::window::Window, wake: crate::jobs::Wake) {
        #[cfg(windows)]
        {
            use rust_glass::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            use souvlaki::{MediaControlEvent, MediaControls, PlatformConfig, SeekDirection};
            let hwnd = match window.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Win32(h)) => Some(h.hwnd.get() as *mut std::ffi::c_void),
                _ => None,
            };
            let config = PlatformConfig { dbus_name: "aura_desktop", display_name: "Aura", hwnd };
            let Ok(mut controls) = MediaControls::new(config) else { return };
            let tx = self.tx.clone();
            let ok = controls.attach(move |e: MediaControlEvent| {
                let k = match e {
                    MediaControlEvent::Play => Some(MediaKey::Play),
                    MediaControlEvent::Pause => Some(MediaKey::Pause),
                    MediaControlEvent::Toggle => Some(MediaKey::Toggle),
                    MediaControlEvent::Next => Some(MediaKey::Next),
                    MediaControlEvent::Previous => Some(MediaKey::Previous),
                    MediaControlEvent::Stop => Some(MediaKey::Stop),
                    MediaControlEvent::SetPosition(p) => Some(MediaKey::SeekTo(p.0.as_secs_f64())),
                    MediaControlEvent::Seek(SeekDirection::Forward) => Some(MediaKey::SeekBy(10.0)),
                    MediaControlEvent::Seek(SeekDirection::Backward) => Some(MediaKey::SeekBy(-10.0)),
                    MediaControlEvent::SeekBy(SeekDirection::Forward, d) => Some(MediaKey::SeekBy(d.as_secs_f64())),
                    MediaControlEvent::SeekBy(SeekDirection::Backward, d) => Some(MediaKey::SeekBy(-d.as_secs_f64())),
                    _ => None,
                };
                if let Some(k) = k {
                    let _ = tx.send(k);
                    wake.wake();
                }
            });
            if ok.is_ok() {
                self.controls = Some(controls);
            }
        }
    }

    /// Keeps the system panel in step (cheap: only talks to Windows when something changed).
    #[allow(unused_variables)]
    pub fn update(&mut self, track: Option<&crate::model::Track>, playing: bool, position: f64, duration: f64) {
        let id = track.map(|t| t.id.clone()).unwrap_or_default();
        let changed_track = id != self.last.0;
        let changed_state = playing != self.last.1;
        if !changed_track && !changed_state {
            return;
        }
        self.last = (id, playing);
        #[cfg(windows)]
        if let Some(c) = &mut self.controls {
            use souvlaki::{MediaMetadata, MediaPlayback, MediaPosition};
            use std::time::Duration;
            if changed_track && let Some(t) = track {
                let artist = t.artist_names();
                let album = t.album.as_ref().map(|a| a.title.clone());
                let cover = t.artwork.pick(2).map(str::to_owned);
                let _ = c.set_metadata(MediaMetadata {
                    title: Some(&t.title),
                    artist: Some(&artist),
                    album: album.as_deref(),
                    cover_url: cover.as_deref(),
                    duration: (duration > 0.0).then(|| Duration::from_secs_f64(duration)),
                });
            }
            let progress = Some(MediaPosition(Duration::from_secs_f64(position.max(0.0))));
            let _ = c.set_playback(match (track.is_some(), playing) {
                (false, _) => MediaPlayback::Stopped,
                (true, true) => MediaPlayback::Playing { progress },
                (true, false) => MediaPlayback::Paused { progress },
            });
        }
    }
}
