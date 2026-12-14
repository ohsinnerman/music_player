//! Sound & equalizer: 10-band EQ with presets, AutoEq headphone correction (from your server),
//! ReplayGain. Applied live in the output stage.

use rust_glass::prelude::*;

use super::AuraApp;
use crate::dsp::{self, BAND_LABELS, BAND_RANGE, PRESETS};
use crate::model::HeadphoneProfile;
use crate::pages::Load;
use crate::settings::Sound;
use crate::ui::*;

pub enum SoundEv {
    Changed,
    PickHeadphone(HeadphoneProfile),
}

impl AuraApp {
    /// Push the sound settings to the player (EQ + this song's ReplayGain).
    pub(super) fn apply_sound(&mut self) {
        self.player.set_eq(dsp::config(&self.settings.sound));
        let file = self.queue.current().and_then(|t| t.file.as_deref());
        self.player.set_track_gain_db(dsp::replay_gain_db(&self.settings.sound, file));
    }

    /// Headphone search as you type (300 ms after the last key).
    pub(super) fn eq_search_tick(&mut self, ctx: &mut Context) {
        let q = self.x.eq_query.trim().to_owned();
        if q != self.x.eq_sent && self.x.eq_due.is_none() {
            self.x.eq_due = Some(ctx.time + 0.3);
        }
        let Some(due) = self.x.eq_due else { return };
        if ctx.time < due {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((due - ctx.time).max(0.01)));
            return;
        }
        self.x.eq_due = None;
        self.x.eq_sent = q.clone();
        if q.chars().count() < 2 {
            self.x.eq_results = None;
            return;
        }
        self.x.eq_results = Some(Load::Loading);
        self.bg(
            move |api| api.eq_search(&q),
            move |app, _, r| {
                if app.x.eq_sent.trim() == app.x.eq_query.trim() {
                    app.x.eq_results = Some(crate::app::to_load(r));
                }
            },
        );
    }

    fn pick_headphone(&mut self, h: HeadphoneProfile) {
        self.x.eq_busy = true;
        let path = h.path.clone();
        self.bg(
            move |api| api.eq_profile(&path),
            |app, ctx, r| {
                app.x.eq_busy = false;
                match r {
                    Ok(p) => {
                        ctx.toast(Some(Icon::Check), format!("Correcting for {}", p.name));
                        app.settings.sound.headphone = Some(p);
                        app.settings.sound.eq_enabled = true;
                        app.settings.save();
                        app.apply_sound();
                        app.x.eq_query.clear();
                        app.x.eq_results = None;
                    }
                    Err(e) => ctx.toast(Some(Icon::Warning), format!("Couldn't load that profile: {e}")),
                }
            },
        );
    }

    pub(super) fn sound_page(&mut self, ctx: &mut Context, r: Rect, bottom: f32) {
        let mut ev: Option<SoundEv> = None;
        let snd = &mut self.settings.sound;
        let query = &mut self.x.eq_query;
        let results = &self.x.eq_results;
        let busy = self.x.eq_busy;
        let has_back = !self.back.is_empty();
        let mut back = false;
        region(ctx, "sound", r, |ui| {
            ScrollArea::new().id("sound").insets(26.0, bottom).fade(0.0, 30.0).show(ui, |ui| {
                if has_back && ui.add(Button::icon_only(Icon::ChevronLeft).small()).clicked() {
                    back = true;
                }
                ui.vertical(860.0_f32.min(ui.available_width()), |ui| {
                    page_title(ui, "Sound & equalizer");
                    // ── Equalizer ──
                    ui.card(|ui| {
                        if ui.add(Toggle::new(&mut snd.eq_enabled).label("Equalizer").tint(EMBER)).changed() {
                            ev = Some(SoundEv::Changed);
                        }
                        ui.space(4.0);
                        for row in PRESETS.chunks(5) {
                            ui.horizontal(|ui| {
                                for (id, name, bands) in row {
                                    let on = snd.preset.as_deref() == Some(*id);
                                    if ui.add(Button::new(name).small().selected(on)).clicked() {
                                        snd.bands = *bands;
                                        snd.preset = Some((*id).into());
                                        snd.eq_enabled = true;
                                        ev = Some(SoundEv::Changed);
                                    }
                                }
                            });
                        }
                        ui.space(8.0);
                        if eq_editor(ui, snd) {
                            ev = Some(SoundEv::Changed);
                        }
                        let cfg = dsp::config(snd);
                        if cfg.enabled && cfg.eq_preamp_db < -0.05 {
                            ui.caption(&format!("Preamp {:.1} dB keeps the loudest boost from clipping.", cfg.eq_preamp_db));
                        }
                    });
                    // ── Headphones ──
                    section_title(ui, "Headphone correction", Some("AutoEq profiles: flattens your headphones' frequency response so the EQ starts from neutral."));
                    ui.card(|ui| {
                        if let Some(h) = &snd.headphone {
                            ui.horizontal(|ui| {
                                ui.styled_text(&h.name, style(15.0, Weight::Semibold), ui.surface.text_color());
                                ui.caption(&format!("{} · {} filters", h.source, h.filters.len()));
                            });
                            if ui.add(Button::new("Remove correction").plain().small()).clicked() {
                                snd.headphone = None;
                                ev = Some(SoundEv::Changed);
                            }
                        }
                        ui.add(TextEdit::new(query).hint("Search your headphones — e.g. HD 600, AirPods Pro, Moondrop").search());
                        if busy {
                            ui.caption("Loading the profile…");
                        }
                        match results {
                            Some(Load::Loading) => {
                                ui.caption("Searching…");
                            }
                            Some(Load::Failed(e)) => {
                                ui.caption(&format!("Search failed: {e}"));
                            }
                            Some(Load::Ready(list)) if list.is_empty() => {
                                ui.caption("No profiles for that name.");
                            }
                            Some(Load::Ready(list)) => {
                                for h in list.iter().take(12) {
                                    let label = match &h.rig {
                                        Some(rig) => format!("{}  ·  {} ({rig})", h.name, h.source),
                                        None => format!("{}  ·  {}", h.name, h.source),
                                    };
                                    if ui.add(Button::new(&label).plain().small()).clicked() {
                                        ev = Some(SoundEv::PickHeadphone(h.clone()));
                                    }
                                }
                            }
                            None => {}
                        }
                    });
                    // ── ReplayGain ──
                    section_title(ui, "ReplayGain", Some("Plays every song at the same loudness using the ReplayGain tags in your files."));
                    ui.card(|ui| {
                        let mut mode = match snd.replay_gain.as_str() {
                            "track" => 1,
                            "album" => 2,
                            _ => 0,
                        };
                        if ui.add(Segmented::new(&mut mode, &["Off", "Track", "Album"]).width(320.0)).changed() {
                            snd.replay_gain = ["off", "track", "album"][mode].into();
                            ev = Some(SoundEv::Changed);
                        }
                        if snd.replay_gain != "off" {
                            ui.label(&format!("Preamp {:+.1} dB", snd.preamp_db));
                            if ui.add(Slider::new(&mut snd.preamp_db, -15.0..=15.0).tint(EMBER)).changed() {
                                snd.preamp_db = (snd.preamp_db * 2.0).round() / 2.0;
                                ev = Some(SoundEv::Changed);
                            }
                            ui.label(&format!("Songs without tags {:+.1} dB", snd.no_tag_db));
                            if ui.add(Slider::new(&mut snd.no_tag_db, -15.0..=15.0).tint(EMBER)).changed() {
                                snd.no_tag_db = (snd.no_tag_db * 2.0).round() / 2.0;
                                ev = Some(SoundEv::Changed);
                            }
                            if ui.add(Toggle::new(&mut snd.prevent_clip).label("Prevent clipping (uses the peak tags)").tint(EMBER)).changed() {
                                ev = Some(SoundEv::Changed);
                            }
                        }
                    });
                    section_title(ui, "Output", None);
                    ui.card(|ui| {
                        ui.secondary("32-bit float through Windows audio at the device's mix rate, resampled with a high-quality FFT resampler when the song's rate differs. Surround files are folded down to stereo.");
                    });
                });
            });
        });
        if back {
            self.go_back();
        }
        match ev {
            Some(SoundEv::Changed) => {
                self.settings.save();
                self.apply_sound();
            }
            Some(SoundEv::PickHeadphone(h)) => self.pick_headphone(h),
            None => {}
        }
    }
}

/// The frequency-response curve with ten draggable bands. Returns true when a band moved.
fn eq_editor(ui: &mut Ui, snd: &mut Sound) -> bool {
    let w = ui.available_width();
    let h = 230.0;
    let area = ui.allocate(vec2(w, h));
    let plot = rect(area.min.x + 30.0, area.min.y + 8.0, area.width() - 40.0, h - 40.0);
    let fg2 = ui.surface.secondary_color();
    let on = snd.eq_enabled;
    let accent = if on { EMBER } else { fg2 };
    let y_of = |db: f64| plot.center().y - (db as f32 / BAND_RANGE) * plot.height() / 2.0;
    let x_of = |f: f64| plot.min.x + ((f / 20.0).log10() / 3.0) as f32 * plot.width();
    {
        let mut p = ui.painter();
        p.fill(plot.expand(6.0), Corner::Radius(14.0), Color::white(0.04));
        for db in [-12.0, -6.0, 0.0, 6.0, 12.0] {
            let y = y_of(db);
            p.line(vec2(plot.min.x, y), vec2(plot.max.x, y), if db == 0.0 { 1.2 } else { 0.6 }, Color::white(if db == 0.0 { 0.18 } else { 0.07 }));
        }
    }
    for db in [-12, 0, 12] {
        let l = ui.layout_text(&format!("{db:+}"), &style(10.0, Weight::Medium));
        ui.painter().text(vec2(area.min.x, y_of(db as f64) - l.size.y / 2.0), &l, fg2);
    }
    // The combined curve (headphone correction + bands).
    let filters = dsp::chain(&snd.bands, snd.headphone.as_ref());
    let pts: Vec<Vec2> = dsp::freqs(120).map(|f| vec2(x_of(f), y_of(dsp::response_db(&filters, f, 48_000.0).clamp(-14.0, 14.0)))).collect();
    {
        let mut p = ui.painter();
        for s in pts.windows(2) {
            p.line(s[0], s[1], 2.4, accent.alpha(if on { 1.0 } else { 0.6 }));
        }
    }
    // Bands.
    let mut changed = false;
    for i in 0..10 {
        let x = x_of(dsp::BANDS[i]);
        let col = rect(x - 16.0, plot.min.y - 6.0, 32.0, plot.height() + 12.0);
        let res = ui.interact(Id::new(("eq-band", i)), col, Sense::Drag);
        if res.held
            && let Some(pt) = ui.ctx.input.pointer
        {
            let db = ((plot.center().y - pt.y) / (plot.height() / 2.0) * BAND_RANGE).clamp(-BAND_RANGE, BAND_RANGE);
            let db = (db * 2.0).round() / 2.0;
            if (db - snd.bands[i]).abs() > 0.01 {
                snd.bands[i] = db;
                snd.preset = None;
                snd.eq_enabled = true;
                changed = true;
            }
        }
        if res.double_clicked {
            snd.bands[i] = 0.0;
            snd.preset = None;
            changed = true;
        }
        let y = y_of(snd.bands[i] as f64);
        let hover = res.hovered || res.held;
        {
            let mut p = ui.painter();
            p.line(vec2(x, plot.min.y), vec2(x, plot.max.y), 1.0, Color::white(if hover { 0.2 } else { 0.08 }));
            let k = Rect::from_center_size(vec2(x, y), vec2(if hover { 18.0 } else { 14.0 }, if hover { 18.0 } else { 14.0 }));
            p.fill(k, Corner::Capsule, Color::WHITE);
            p.stroke(k, Corner::Capsule, 2.0, accent);
        }
        let l = ui.layout_text(BAND_LABELS[i], &style(10.5, Weight::Medium));
        ui.painter().text(vec2(x - l.size.x / 2.0, plot.max.y + 12.0), &l, fg2);
        if hover {
            let v = ui.layout_text(&format!("{:+.1}", snd.bands[i]), &style(11.0, Weight::Bold));
            ui.painter().text(vec2(x - v.size.x / 2.0, (y - 26.0).max(plot.min.y - 6.0)), &v, Color::WHITE);
            ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
        }
    }
    changed
}
