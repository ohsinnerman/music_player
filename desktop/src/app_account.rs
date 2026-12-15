//! Accounts: sign in / sign up, the synced library (likes, playlists, history in the account),
//! and the account settings. Same rules as the phone: songs on this PC never go to the server.

use std::sync::Arc;

use rust_glass::prelude::*;

use super::AuraApp;
use crate::account;
use crate::api::Api;
use crate::library::UserPlaylist;
use crate::model::*;
use crate::ui::*;

/// UI state for the newer screens, kept together so `AuraApp::new` stays readable.
#[derive(Default)]
pub struct Extra {
    // Sign in / sign up.
    pub auth_open: bool,
    pub auth_signup: bool,
    pub auth_email: String,
    pub auth_pass: String,
    pub auth_name: String,
    pub auth_busy: bool,
    pub auth_error: Option<String>,
    // Account dialogs.
    pub acct: Option<AcctDialog>,
    pub acct_a: String,
    pub acct_b: String,
    pub acct_busy: bool,
    pub acct_error: Option<String>,
    pub rename_pl: Option<(String, String)>,
    pub syncing: bool,
    // AI identification.
    pub idents: crate::ident::Store,
    pub batch: Option<(usize, usize, String)>,
    pub batch_cancel: Arc<std::sync::atomic::AtomicBool>,
    pub listening: std::collections::HashSet<String>,
    // Songs on this PC.
    pub local_tab: usize,
    pub local_filter: String,
    pub groups: Option<(u64, std::rc::Rc<Vec<crate::app::LocalAlbum>>, std::rc::Rc<Vec<crate::app::LocalArtist>>)>,
    pub album_info: std::collections::HashMap<String, crate::pages::Load<AlbumInfo>>,
    pub web: crate::app::local_ui::WebInfo,
    pub enrich: Option<(usize, usize, String)>,
    pub enrich_cancel: Arc<std::sync::atomic::AtomicBool>,
    pub artist_info: std::collections::HashMap<String, crate::pages::Load<ArtistInfo>>,
    // Sound.
    pub eq_query: String,
    pub eq_sent: String,
    pub eq_due: Option<f64>,
    pub eq_results: Option<crate::pages::Load<Vec<HeadphoneProfile>>>,
    pub eq_busy: bool,
    // Visualizer scenes (swipe between them).
    pub scenes: crate::viz2::Scenes,
    pub ascii: Option<crate::ascii::Aths>,
    /// When the Element scene last stepped (its dt), and the audio window it reads.
    pub ascii_last: Option<f32>,
    pub ascii_wave: Vec<f32>,
    pub viz_drag: f32,
    // Casting.
    pub cast_open: bool,
    pub cast: Option<crate::cast::Session>,
    pub cast_devices: Vec<crate::cast::Device>,
    pub cast_scanning: bool,
    pub cast_finished: u64,
    pub cast_error: Option<String>,
    pub cast_lyrics_sent: Option<String>,
    pub media: Option<std::sync::Arc<crate::cast::server::MediaServer>>,
    pub tv_app_edit: String,
    pub mc: Option<crate::pages::Load<crate::cast::yxc::Status>>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum AcctDialog {
    Rename,
    Password,
    Delete,
}

pub enum AcctEv {
    SignIn,
    SignOut,
    SignOutEverywhere,
    Open(AcctDialog),
    Sync,
}

impl AuraApp {
    /// Run `work` on a worker, then `done` on the UI thread with its result.
    pub(super) fn bg<R: Send + 'static>(&self, work: impl FnOnce(&Api) -> R + Send + 'static, done: impl FnOnce(&mut AuraApp, &mut Context, R) + Send + 'static) {
        let api = self.api.clone();
        self.jobs.spawn(move || {
            let r = work(&api);
            Some(crate::jobs::Msg::Apply(Box::new(move |app, ctx| done(app, ctx, r))))
        });
    }

    pub(super) fn signed_in(&self) -> bool {
        self.user.is_some()
    }

    /// At start: a saved sign-in shows the cached account library at once, then refreshes it.
    pub(super) fn boot_account(&mut self) {
        self.bg(|api| api.config(), |app, _, r| app.server_cfg = r.ok());
        if self.session.lock().refresh.is_none() {
            return;
        }
        self.user = account::load_user();
        if self.user.is_none() {
            self.user = Some(User { display_name: "Your account".into(), ..Default::default() });
        }
        self.lib.enter_cloud(None);
        self.bg(
            |api| api.whoami(),
            |app, ctx, r| match r {
                Ok(u) => {
                    account::save_user(Some(&u));
                    app.user = Some(u);
                    app.sync_library();
                }
                Err(e) => {
                    crate::log::line(format!("account check: {e}"));
                    if app.session.lock().expired {
                        app.local_sign_out();
                        ctx.toast(Some(Icon::User), "Your session ended — sign in again");
                    }
                }
            },
        );
    }

    /// Pulls the account's likes, playlists and history.
    pub(super) fn sync_library(&mut self) {
        if !self.signed_in() || self.x.syncing {
            return;
        }
        self.x.syncing = true;
        self.bg(
            |api| -> Result<_, String> { Ok((api.likes()?, api.my_playlists()?, api.history().unwrap_or_default())) },
            |app, ctx, r| {
                app.x.syncing = false;
                match r {
                    Ok((likes, pls, hist)) => {
                        app.lib.enter_cloud(Some((likes, pls.into_iter().map(UserPlaylist::from_account).collect(), hist)));
                    }
                    Err(e) => {
                        crate::log::line(format!("sync failed: {e}"));
                        ctx.toast(Some(Icon::Warning), format!("Couldn't sync your library: {e}"));
                    }
                }
            },
        );
    }

    /// Persist the refresh token whenever it changes; sign out if the server ended the session.
    pub(super) fn watch_session(&mut self, ctx: &mut Context) {
        let (ver, refresh, expired) = {
            let s = self.session.lock();
            (s.version, s.refresh.clone(), s.expired)
        };
        if ver != self.session_seen {
            self.session_seen = ver;
            account::save_refresh(refresh.as_deref());
            if expired && self.signed_in() {
                self.local_sign_out();
                ctx.toast(Some(Icon::User), "Your session ended — sign in again");
            }
        }
    }

    fn submit_auth(&mut self) {
        let (email, pass, name, signup) = (self.x.auth_email.trim().to_owned(), self.x.auth_pass.clone(), self.x.auth_name.trim().to_owned(), self.x.auth_signup);
        if email.is_empty() || pass.is_empty() || (signup && name.is_empty()) {
            self.x.auth_error = Some(if signup { "Fill in your name, email and a password".into() } else { "Enter your email and password".into() });
            return;
        }
        self.x.auth_busy = true;
        self.x.auth_error = None;
        // Songs liked / playlists made before signing in move into the account (not songs on this PC).
        let guest_likes: Vec<String> = self.lib.liked.iter().filter(|t| !t.is_local()).map(|t| t.id.clone()).collect();
        let guest_pls: Vec<(String, String, Vec<String>)> = self
            .lib
            .playlists
            .iter()
            .filter(|p| !p.remote)
            .map(|p| (p.id.clone(), p.title.clone(), p.tracks.iter().filter(|t| !t.is_local()).map(|t| t.id.clone()).collect()))
            .collect();
        self.bg(
            move |api| -> Result<_, String> {
                let user = if signup { api.register(&email, &pass, &name)? } else { api.login(&email, &pass)? };
                let mut moved = Vec::new();
                for id in guest_likes.iter().take(500) {
                    let _ = api.like(id, true);
                }
                for (pid, title, ids) in &guest_pls {
                    if ids.is_empty() {
                        continue;
                    }
                    let first: Vec<String> = ids.iter().take(100).cloned().collect();
                    if let Ok(p) = api.create_playlist(title, &first) {
                        for chunk in ids[first.len()..].chunks(100) {
                            let _ = api.add_to_playlist(&p.id, chunk);
                        }
                        moved.push(pid.clone());
                    }
                }
                let likes = api.likes()?;
                let pls = api.my_playlists()?;
                let hist = api.history().unwrap_or_default();
                Ok((user, moved, likes, pls, hist))
            },
            |app, ctx, r| {
                app.x.auth_busy = false;
                match r {
                    Ok((user, moved, likes, pls, hist)) => {
                        // Playlists now in the account: keep only their songs from this PC, if any.
                        for id in moved {
                            if let Some(i) = app.lib.playlists.iter().position(|p| p.id == id) {
                                let p = &mut app.lib.playlists[i];
                                p.tracks.retain(|t| t.is_local());
                                if p.tracks.is_empty() {
                                    app.lib.playlists.remove(i);
                                } else {
                                    p.title = format!("{} (on this PC)", p.title);
                                }
                            }
                        }
                        app.lib.enter_cloud(Some((likes, pls.into_iter().map(UserPlaylist::from_account).collect(), hist)));
                        account::save_user(Some(&user));
                        ctx.toast(Some(Icon::User), format!("Signed in as {}", user.display_name));
                        app.user = Some(user);
                        app.x.auth_open = false;
                        app.x.auth_pass.clear();
                    }
                    Err(e) => app.x.auth_error = Some(e),
                }
            },
        );
    }

    /// Forget the account on this PC (the server side is handled by the caller).
    pub(super) fn local_sign_out(&mut self) {
        self.user = None;
        self.lib.leave_cloud();
        account::save_user(None);
        account::save_refresh(None);
        let mut s = self.session.lock();
        s.access = None;
        s.refresh = None;
        s.expired = false;
    }

    pub(super) fn account_event(&mut self, ctx: &mut Context, ev: AcctEv) {
        match ev {
            AcctEv::SignIn => {
                self.x.auth_open = true;
                self.x.auth_error = None;
            }
            AcctEv::SignOut => {
                let api = self.api.clone();
                if let Some(rt) = self.session.lock().refresh.clone() {
                    std::thread::spawn(move || api.revoke(&rt));
                }
                self.local_sign_out();
                ctx.toast(Some(Icon::User), "Signed out");
            }
            AcctEv::SignOutEverywhere => self.bg(
                |api| api.logout_all(),
                |app, ctx, r| match r {
                    Ok(()) => {
                        app.local_sign_out();
                        ctx.toast(Some(Icon::User), "Signed out on every device");
                    }
                    Err(e) => ctx.toast(Some(Icon::Warning), e),
                },
            ),
            AcctEv::Open(d) => {
                self.x.acct = Some(d);
                self.x.acct_a = if d == AcctDialog::Rename { self.user.as_ref().map(|u| u.display_name.clone()).unwrap_or_default() } else { String::new() };
                self.x.acct_b.clear();
                self.x.acct_error = None;
            }
            AcctEv::Sync => {
                self.sync_library();
                ctx.toast(Some(Icon::Download), "Syncing your library…");
            }
        }
    }

    /* ───────────── Library changes that go to the account ───────────── */

    pub(super) fn cloud_like(&mut self, t: &Track, on: bool) {
        if !self.signed_in() || t.is_local() {
            return;
        }
        let (id, t2) = (t.id.clone(), t.clone());
        self.bg(
            move |api| api.like(&id, on),
            move |app, ctx, r| {
                if let Err(e) = r {
                    if app.lib.is_liked(&t2.id) == on {
                        app.lib.toggle_like(&t2);
                    }
                    ctx.toast(Some(Icon::Warning), format!("Couldn't update your likes: {e}"));
                }
            },
        );
    }

    pub(super) fn cloud_played(&self, t: &Track) {
        if self.signed_in() && !t.is_local() {
            let id = t.id.clone();
            self.bg(move |api| api.record_play(&id), |_, _, _| {});
        }
    }

    /// New playlist: in the account when signed in, otherwise on this PC.
    pub(super) fn create_playlist(&mut self, ctx: &mut Context, title: String, first: Option<Track>) {
        if self.signed_in() {
            if first.as_ref().is_some_and(|t| t.is_local()) {
                ctx.toast(Some(Icon::Info), "Songs on this PC stay on this PC — the new synced playlist starts empty");
            }
            let ids: Vec<String> = first.iter().filter(|t| !t.is_local()).map(|t| t.id.clone()).collect();
            self.bg(
                move |api| api.create_playlist(&title, &ids),
                |app, ctx, r| match r {
                    Ok(p) => {
                        ctx.toast(Some(Icon::Check), format!("Created {}", p.title));
                        app.lib.put_remote_playlist(UserPlaylist::from_account(p));
                    }
                    Err(e) => ctx.toast(Some(Icon::Warning), format!("Couldn't create the playlist: {e}")),
                },
            );
        } else {
            let i = self.lib.new_playlist(&title);
            if let Some(t) = first {
                self.lib.add_to_playlist(i, &t);
            }
            ctx.toast(Some(Icon::Check), format!("Created {title}"));
        }
    }

    /// Returns false when the change is handled here (an account playlist).
    pub(super) fn cloud_playlist_add(&mut self, ctx: &mut Context, pid: &str, t: &Track) -> bool {
        let Some(p) = self.lib.playlists.iter().find(|p| p.id == pid) else { return true };
        if !p.remote {
            return true;
        }
        if t.is_local() {
            ctx.toast(Some(Icon::Info), "Songs on this PC can't go in synced playlists");
            return false;
        }
        let (pid, id, title) = (pid.to_owned(), t.id.clone(), p.title.clone());
        self.bg(
            move |api| api.add_to_playlist(&pid, &[id]),
            move |app, ctx, r| match r {
                Ok(p) => {
                    app.lib.put_remote_playlist(UserPlaylist::from_account(p));
                    ctx.toast(Some(Icon::Check), format!("Added to {title}"));
                }
                Err(e) => ctx.toast(Some(Icon::Warning), format!("Couldn't add it: {e}")),
            },
        );
        false
    }

    pub(super) fn cloud_playlist_remove(&mut self, pid: &str, tid: &str) -> bool {
        let remote = self.lib.playlists.iter().any(|p| p.id == pid && p.remote);
        if !remote {
            return true;
        }
        if let Some(p) = self.lib.playlists.iter_mut().find(|p| p.id == pid) {
            p.tracks.retain(|t| t.id != tid);
            p.count = p.tracks.len();
        }
        let (pid, tid) = (pid.to_owned(), tid.to_owned());
        self.bg(
            move |api| api.remove_from_playlist(&pid, &tid),
            |app, ctx, r| match r {
                Ok(p) => app.lib.put_remote_playlist(UserPlaylist::from_account(p)),
                Err(e) => ctx.toast(Some(Icon::Warning), format!("Couldn't remove it: {e}")),
            },
        );
        false
    }

    pub(super) fn cloud_playlist_delete(&mut self, pid: &str) -> bool {
        let remote = self.lib.playlists.iter().any(|p| p.id == pid && p.remote);
        if !remote {
            return true;
        }
        self.lib.playlists.retain(|p| p.id != pid);
        self.lib.mark_dirty();
        let pid = pid.to_owned();
        self.bg(
            move |api| api.delete_playlist(&pid),
            |app, ctx, r| {
                if let Err(e) = r {
                    ctx.toast(Some(Icon::Warning), format!("Couldn't delete it: {e}"));
                    app.sync_library();
                }
            },
        );
        false
    }

    pub(super) fn rename_playlist(&mut self, ctx: &mut Context, pid: String, title: String) {
        let title = title.trim().to_owned();
        if title.is_empty() {
            return;
        }
        let remote = self.lib.playlists.iter().any(|p| p.id == pid && p.remote);
        if let Some(p) = self.lib.playlists.iter_mut().find(|p| p.id == pid) {
            p.title = title.clone();
        }
        self.lib.mark_dirty();
        if remote {
            self.bg(
                move |api| api.rename_playlist(&pid, &title),
                |app, ctx, r| match r {
                    Ok(p) => app.lib.put_remote_playlist(UserPlaylist::from_account(p)),
                    Err(e) => ctx.toast(Some(Icon::Warning), format!("Couldn't rename it: {e}")),
                },
            );
        } else {
            ctx.toast(Some(Icon::Pencil), "Renamed");
        }
    }

    /// Fetch an account playlist's songs the first time it's opened.
    pub(super) fn ensure_playlist_tracks(&mut self, pid: &str) {
        let need = self.lib.playlists.iter().any(|p| p.id == pid && p.remote && !p.loaded);
        if !need {
            return;
        }
        if let Some(p) = self.lib.playlists.iter_mut().find(|p| p.id == pid) {
            p.loaded = true; // don't ask twice
        }
        let pid = pid.to_owned();
        self.bg(
            move |api| api.my_playlist(&pid),
            |app, ctx, r| match r {
                Ok(p) => app.lib.put_remote_playlist(UserPlaylist::from_account(p)),
                Err(e) => ctx.toast(Some(Icon::Warning), format!("Couldn't load the playlist: {e}")),
            },
        );
    }

    /* ───────────── Dialogs ───────────── */

    pub(super) fn account_dialogs(&mut self, ctx: &mut Context) {
        // Sign in / create account.
        let mut submit = false;
        let mut switch = false;
        {
            let x = &mut self.x;
            let registration = self.server_cfg.as_ref().is_none_or(|c| c.registration);
            let mut open = x.auth_open;
            modal(ctx, Id::new("auth"), &mut open, 420.0, |ui| {
                ui.heading(if x.auth_signup { "Create your Aura account" } else { "Sign in to Aura" });
                ui.secondary("Your likes, playlists and recently played sync with the phone app. Songs on this PC stay on this PC.");
                ui.space(6.0);
                if x.auth_signup {
                    ui.add(TextEdit::new(&mut x.auth_name).hint("Your name").icon(Icon::User));
                }
                ui.add(TextEdit::new(&mut x.auth_email).hint("Email").icon(Icon::Mail));
                ui.add(TextEdit::new(&mut x.auth_pass).hint("Password").password());
                if let Some(e) = &x.auth_error {
                    ui.styled_text(e, style(13.0, Weight::Medium), Color::hex(0xFF6B5A));
                }
                ui.horizontal(|ui| {
                    let label = if x.auth_busy { "Please wait…" } else if x.auth_signup { "Create account" } else { "Sign in" };
                    if (ui.add(Button::new(label).prominent()).clicked() || ui.ctx.input.key(rust_glass::input::Key::Enter)) && !x.auth_busy {
                        submit = true;
                    }
                    if registration || x.auth_signup {
                        let other = if x.auth_signup { "I have an account" } else { "Create an account" };
                        if ui.add(Button::new(other).plain()).clicked() {
                            switch = true;
                        }
                    }
                });
            });
            x.auth_open = open;
        }
        if switch {
            self.x.auth_signup = !self.x.auth_signup;
            self.x.auth_error = None;
        }
        if submit {
            self.submit_auth();
        }

        // Account changes.
        if let Some(d) = self.x.acct {
            let mut open = true;
            let mut go = false;
            let x = &mut self.x;
            let (title, a_hint, b_hint, button) = match d {
                AcctDialog::Rename => ("Your name", "Name", None, "Save"),
                AcctDialog::Password => ("Change password", "Current password", Some("New password"), "Update password"),
                AcctDialog::Delete => ("Delete your account", "Your password", None, "Delete forever"),
            };
            modal(ctx, Id::new("acct"), &mut open, 400.0, |ui| {
                ui.heading(title);
                if d == AcctDialog::Delete {
                    ui.secondary("Your likes, playlists and history are removed from the server. Songs on this PC aren't touched.");
                }
                let te = TextEdit::new(&mut x.acct_a).hint(a_hint);
                ui.add(if d == AcctDialog::Rename { te } else { te.password() });
                if let Some(h) = b_hint {
                    ui.add(TextEdit::new(&mut x.acct_b).hint(h).password());
                    ui.caption("At least 8 characters, not your email.");
                }
                if let Some(e) = &x.acct_error {
                    ui.styled_text(e, style(13.0, Weight::Medium), Color::hex(0xFF6B5A));
                }
                let mut b = Button::new(if x.acct_busy { "Please wait…" } else { button }).prominent();
                if d == AcctDialog::Delete {
                    b = b.tinted(Color::hex(0xE5484D));
                }
                if ui.add(b).clicked() && !x.acct_busy {
                    go = true;
                }
            });
            if !open {
                self.x.acct = None;
            }
            if go {
                self.x.acct_busy = true;
                self.x.acct_error = None;
                let (a, b) = (self.x.acct_a.clone(), self.x.acct_b.clone());
                self.bg(
                    move |api| -> Result<Option<User>, String> {
                        match d {
                            AcctDialog::Rename => api.rename(a.trim()).map(Some),
                            AcctDialog::Password => api.change_password(&a, &b).map(|_| None),
                            AcctDialog::Delete => api.delete_account(&a).map(|_| None),
                        }
                    },
                    move |app, ctx, r| {
                        app.x.acct_busy = false;
                        match r {
                            Ok(u) => {
                                app.x.acct = None;
                                match d {
                                    AcctDialog::Rename => {
                                        if let Some(u) = u {
                                            account::save_user(Some(&u));
                                            app.user = Some(u);
                                        }
                                        ctx.toast(Some(Icon::Check), "Name updated");
                                    }
                                    AcctDialog::Password => ctx.toast(Some(Icon::Check), "Password changed — other devices were signed out"),
                                    AcctDialog::Delete => {
                                        app.local_sign_out();
                                        ctx.toast(Some(Icon::Trash), "Account deleted");
                                    }
                                }
                            }
                            Err(e) => app.x.acct_error = Some(e),
                        }
                    },
                );
            }
        }

        // Rename a playlist.
        if let Some((pid, mut name)) = self.x.rename_pl.take() {
            let mut open = true;
            let mut save = false;
            modal(ctx, Id::new("rename-pl"), &mut open, 380.0, |ui| {
                ui.heading("Rename playlist");
                ui.add(TextEdit::new(&mut name).hint("Name"));
                if ui.add(Button::new("Save").prominent()).clicked() || ui.ctx.input.key(rust_glass::input::Key::Enter) {
                    save = true;
                }
            });
            if save {
                self.rename_playlist(ctx, pid, name);
            } else if open {
                self.x.rename_pl = Some((pid, name));
            }
        }
    }
}

/// The account card on the Settings page.
pub fn account_card(ui: &mut Ui, user: Option<&User>, syncing: bool, ev: &mut Option<AcctEv>) {
    ui.card(|ui| match user {
        None => {
            ui.label("You're using Aura without an account.");
            ui.secondary("Sign in to sync likes, playlists and recently played with your phone.");
            if ui.add(Button::new("Sign in or create an account").icon(Icon::User).prominent()).clicked() {
                *ev = Some(AcctEv::SignIn);
            }
        }
        Some(u) => {
            ui.styled_text(&u.display_name, style(17.0, Weight::Semibold), ui.surface.text_color());
            ui.secondary(&u.email);
            ui.horizontal(|ui| {
                if ui.add(Button::new(if syncing { "Syncing…" } else { "Sync now" }).icon(Icon::Download).small()).clicked() {
                    *ev = Some(AcctEv::Sync);
                }
                if ui.add(Button::new("Change name").icon(Icon::Pencil).small()).clicked() {
                    *ev = Some(AcctEv::Open(AcctDialog::Rename));
                }
                if ui.add(Button::new("Change password").small()).clicked() {
                    *ev = Some(AcctEv::Open(AcctDialog::Password));
                }
            });
            ui.horizontal(|ui| {
                if ui.add(Button::new("Sign out").small()).clicked() {
                    *ev = Some(AcctEv::SignOut);
                }
                if ui.add(Button::new("Sign out everywhere").plain().small()).clicked() {
                    *ev = Some(AcctEv::SignOutEverywhere);
                }
                if ui.add(Button::new("Delete account").plain().tinted(Color::hex(0xFF6B5A)).small()).clicked() {
                    *ev = Some(AcctEv::Open(AcctDialog::Delete));
                }
            });
        }
    });
}
