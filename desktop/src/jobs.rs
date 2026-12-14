//! Background work: a small thread pool for network / disk jobs, results back to the UI.

use std::sync::Arc;
use std::thread;

use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::Mutex;

use crate::model::*;

/// A result for the UI thread.
pub enum Msg {
    Home(Result<Vec<Section>, String>),
    Search(u64, Result<SearchResults, String>),
    Album(String, Result<Album, String>),
    Artist(String, Result<ArtistDetail, String>),
    Playlist(String, Result<Playlist, String>),
    Genre(String, Result<GenrePage, String>),
    Lyrics(String, Result<Option<Lyrics>, String>),
    Radio(String, Result<Vec<Track>, String>),
    Image { key: String, img: Option<crate::art::Decoded> },
    LocalScan(Vec<Track>, Vec<String>),
    ServerCheck(Result<(), String>),
    Toast(String),
    /// Finish a job on the UI thread with full access to the app.
    Apply(Box<dyn FnOnce(&mut crate::app::AuraApp, &mut rust_glass::Context) + Send>),
}

type Job = Box<dyn FnOnce() -> Option<Msg> + Send>;

#[derive(Clone, Default)]
pub struct Wake(Arc<Mutex<Option<rust_glass::Waker>>>);

impl Wake {
    pub fn set(&self, w: Option<rust_glass::Waker>) {
        *self.0.lock() = w;
    }
    pub fn wake(&self) {
        if let Some(w) = self.0.lock().as_ref() {
            w.wake();
        }
    }
}

#[derive(Clone)]
pub struct Poster {
    tx: Sender<Msg>,
    wake: Wake,
}

impl Poster {
    pub fn post(&self, m: Msg) {
        let _ = self.tx.send(m);
        self.wake.wake();
    }
}

pub struct Jobs {
    net: Sender<Job>,
    img: Sender<Job>,
    out_tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
    pub wake: Wake,
}

impl Jobs {
    pub fn new() -> Self {
        let (out_tx, rx) = unbounded::<Msg>();
        let wake = Wake::default();
        let net = pool("net", 4, out_tx.clone(), wake.clone());
        let img = pool("img", 4, out_tx.clone(), wake.clone());
        Self { net, img, out_tx, rx, wake }
    }

    /// API calls and scans.
    pub fn spawn(&self, f: impl FnOnce() -> Option<Msg> + Send + 'static) {
        let _ = self.net.send(Box::new(f));
    }
    /// Artwork downloads / decodes (their own pool so covers never queue behind slow API calls).
    pub fn spawn_image(&self, f: impl FnOnce() -> Option<Msg> + Send + 'static) {
        let _ = self.img.send(Box::new(f));
    }
    /// A cheap handle a long-running worker can use to report progress.
    pub fn poster(&self) -> Poster {
        Poster { tx: self.out_tx.clone(), wake: self.wake.clone() }
    }
    pub fn post(&self, m: Msg) {
        let _ = self.out_tx.send(m);
        self.wake.wake();
    }
}

fn pool(name: &str, n: usize, out: Sender<Msg>, wake: Wake) -> Sender<Job> {
    let (tx, rx) = unbounded::<Job>();
    for i in 0..n {
        let rx = rx.clone();
        let out = out.clone();
        let wake = wake.clone();
        thread::Builder::new()
            .name(format!("aura-{name}-{i}"))
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    if let Some(m) = job() {
                        let _ = out.send(m);
                        wake.wake();
                    }
                }
            })
            .expect("spawn worker");
    }
    tx
}
