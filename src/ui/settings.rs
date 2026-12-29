//! The settings tab.

use egui::{RichText, Ui};

use super::icons::Icon;
use super::theme::{Accent, ink};
use super::widgets::{self, help, icon_link, setting};
use crate::app::{App, ThemePref};
use super::layout::{S1, S2, row, font};

pub fn show(app: &mut App, ui: &mut Ui) {
    let area = egui::ScrollArea::vertical().auto_shrink(false);
    // The screenshot demo scrolls down to a section (PAUSETAPE_SHOT_SETTINGS_AT=<points>).
    #[cfg(debug_assertions)]
    let area = match std::env::var("PAUSETAPE_SHOT_SETTINGS_AT").ok().and_then(|v| v.parse::<f32>().ok()).filter(|_| std::env::var_os("PAUSETAPE_SHOT").is_some()) {
        Some(y) => area.vertical_scroll_offset(y),
        None => area,
    };
    area.show(ui, |ui| {
        widgets::section(ui, Icon::Folder, "Music folder");
        ui.add_space(S1);
        super::folders::settings_section(app, ui);
        ui.add_space(S2);
        widgets::section(ui, Icon::Settings, "Appearance");
        ui.add_space(S1);
        setting(ui, "Colours", |ui| {
            row(ui, |ui| {
                let mut changed = false;
                changed |= ui.radio_value(&mut app.saved.theme, ThemePref::System, "like the system").changed();
                changed |= ui.radio_value(&mut app.saved.theme, ThemePref::Light, "paper").changed();
                changed |= ui.radio_value(&mut app.saved.theme, ThemePref::Dark, "ink").changed();
                if changed {
                    app.apply_theme();
                }
            });
        });
        setting(ui, "Accent", |ui| {
            row(ui, |ui| {
                let dark = ui.visuals().dark_mode;
                for accent in Accent::ALL {
                    if widgets::swatch(ui, accent.colour(dark), app.saved.accent == accent, accent.name()).on_hover_text(accent.name()).clicked() {
                        app.saved.accent = accent;
                        app.apply_theme();
                    }
                }
                ui.add_space(S1);
                ui.label(RichText::new(app.saved.accent.name()).color(ink(ui).muted));
            });
            help(ui, "Marks the open tab, the main button, progress and what's playing. Warnings stay red.");
        });
        setting(ui, "Text size", |ui| {
            let ctx = ui.ctx().clone();
            let size = ctx.zoom_factor();
            let (least, most) = crate::app::TEXT_SIZES;
            row(ui, |ui| {
                ui.add_enabled_ui(size > least + 0.01, |ui| {
                    if widgets::button(ui, "Smaller").clicked() {
                        ctx.set_zoom_factor(((size * 10.0).round() - 1.0) / 10.0);
                    }
                });
                ui.label(RichText::new(format!("{:.0}%", size * 100.0)).font(widgets::data()).color(ink(ui).text));
                ui.add_enabled_ui(size < most - 0.01, |ui| {
                    if widgets::button(ui, "Larger").clicked() {
                        ctx.set_zoom_factor(((size * 10.0).round() + 1.0) / 10.0);
                    }
                });
                if (size - 1.0).abs() > 0.01 && widgets::link(ui, "As designed").clicked() {
                    ctx.set_zoom_factor(1.0);
                }
            });
            let k = |s| ctx.format_shortcut(s);
            use egui::gui_zoom::kb_shortcuts::{ZOOM_IN, ZOOM_OUT, ZOOM_RESET};
            help(ui, format!("Everything grows or shrinks with the text. Also {} and {} anywhere, {} for as designed.", k(&ZOOM_IN), k(&ZOOM_OUT), k(&ZOOM_RESET)));
        });
        setting(ui, "Lists", |ui| {
            row(ui, |ui| {
                ui.radio_value(&mut app.saved.compact, false, "comfortable");
                ui.radio_value(&mut app.saved.compact, true, "compact");
            });
            help(ui, "Compact packs songs and albums tight, as Calibre does: more of them in view.");
        });
        setting(ui, "Motion", |ui| {
            if app.system_reduce_motion {
                ui.add_enabled(false, egui::Checkbox::new(&mut true, "reduce motion"));
                help(ui, "Your system asks for less motion, so there's none: changes happen at once and the cassette's reels stay still.");
            } else {
                ui.checkbox(&mut app.saved.reduce_motion, "reduce motion");
                help(ui, "Changes happen at once, without fading or sliding, and the cassette's reels stay still. Followed on its own when the system asks for it.");
            }
        });

        ui.add_space(S2);
        widgets::section(ui, Icon::Library, "Library");
        ui.add_space(S1);
        setting(ui, "Library database", |ui| {
            match &app.db {
                Some(db) => {
                    let (tracks, edits) = db.counts();
                    ui.label(format!("{tracks} songs remembered · {edits} unsaved corrections"));
                }
                None => {
                    ui.label("not available; every scan reads all files");
                }
            }
            help(ui, "Rescans only open files that are new or changed since they were last read.");
            ui.add(egui::Label::new(RichText::new(crate::library::db::default_path().display().to_string()).size(font::META).color(ink(ui).muted)).truncate());
            row(ui, |ui| {
                if app.busy.is_none() && icon_link(ui, Icon::Rescan, "Read every file again").on_hover_text("for tags edited by tools that don't update the file's date").clicked() {
                    app.read_all_again();
                }
                if icon_link(ui, Icon::Trash, "Forget stored tags").on_hover_text("asks first; unsaved corrections are kept").clicked() {
                    app.confirm = Some(crate::app::Confirm::ForgetTags);
                }
            });
        });
        setting(ui, "Artist decisions", |ui| {
            let p = &app.saved.prefs;
            if p.merges.is_empty() && p.rejected.is_empty() && p.names.is_empty() {
                ui.label("none yet");
            }
            // An artist key as the tags spell it, or as the key itself once no song does.
            let name = |key: &str| {
                let spelt = app.index.clusters.iter().flat_map(|c| c.variants.keys()).find(|v| crate::library::names::artist_key(v) == key);
                spelt.cloned().unwrap_or_else(|| key.to_string())
            };
            let mut undo = None;
            for (i, (a, b)) in p.merges.iter().enumerate() {
                row(ui, |ui| {
                    ui.label(format!("“{}” and “{}”: the same artist", name(a), name(b)));
                    if icon_link(ui, Icon::Close, "Undo").clicked() {
                        undo = Some(Undo::Merge(i));
                    }
                });
            }
            for (a, b) in &p.rejected {
                row(ui, |ui| {
                    ui.label(format!("“{}” and “{}”: different artists", name(a), name(b)));
                    if icon_link(ui, Icon::Close, "Undo").clicked() {
                        undo = Some(Undo::Reject(a.clone(), b.clone()));
                    }
                });
            }
            for (k, n) in &p.names {
                row(ui, |ui| {
                    ui.label(format!("{k} shown as “{n}”"));
                    if icon_link(ui, Icon::Close, "Undo").clicked() {
                        undo = Some(Undo::Name(k.clone()));
                    }
                });
            }
            help(ui, "What you said in the library about artists whose names look alike. Renaming an artist changes its songs' tags instead, like any correction.");
            if let Some(u) = undo {
                let p = &mut app.saved.prefs;
                match u {
                    Undo::Merge(i) => {
                        p.merges.remove(i);
                    }
                    Undo::Reject(a, b) => {
                        p.rejected.remove(&(a, b));
                    }
                    Undo::Name(k) => {
                        p.names.remove(&k);
                    }
                }
                app.rebuild();
            }
        });

        ui.add_space(S2);
        widgets::section(ui, Icon::Play, "Playing and converting");
        ui.add_space(S1);
        setting(ui, "Sample rate", |ui| sample_rate(app, ui));
        setting(ui, "ffmpeg", |ui| match crate::audio::ffmpeg() {
            Some(p) => {
                if crate::audio::ffmpeg_is_bundled() {
                    ui.label("included with the app");
                    help(ui, "LGPL v2.1; licence and source details are in the app's Resources folder.");
                } else {
                    ui.label(format!("found at {}", p.display()));
                }
                help(ui, "Plays what the built-in decoder can't: Dolby E-AC-3/AC-3 (e.g. Atmos releases), TrueHD, DTS, Opus, APE, WavPack, WMA.");
                if crate::audio::ffmpeg_encodes("libmp3lame") {
                    help(ui, "Also converts songs for the card: lossless ones to FLAC, the rest to MP3 320.");
                } else {
                    ui.label(
                        RichText::new("This ffmpeg can't make MP3s (no LAME encoder): lossless songs are still converted to FLAC for the card, but AAC, Dolby and other lossy ones are left out.")
                            .size(font::UI)
                            .color(ink(ui).warn),
                    );
                }
            }
            None => {
                ui.label(RichText::new("not found").color(ink(ui).warn));
                help(
                    ui,
                    format!(
                        "Install it ({}) to play Dolby, Opus, APE, WavPack and WMA files here, and to convert songs the card's player can't play when writing to it.",
                        crate::platform::FFMPEG_INSTALL
                    ),
                );
            }
        });

        ui.add_space(S2);
        widgets::section(ui, Icon::Info, "Keyboard");
        ui.add_space(S1);
        // Keys in the column where settings have their names.
        for (keys, what) in super::keys::list(ui.ctx()) {
            row(ui, |ui| {
                ui.allocate_ui_with_layout(egui::vec2(widgets::LABEL_W, 0.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_width(widgets::LABEL_W);
                    ui.label(RichText::new(keys).color(ink(ui).text));
                });
                ui.label(RichText::new(what).color(ink(ui).muted));
            });
        }
        help(ui, "The arrows, Enter and the shortcuts for selecting, tags and the card act on the library. Shortcuts wait while you type in a field or a dialog is open.");

        ui.add_space(S2);
        widgets::section(ui, Icon::Search, "MusicBrainz");
        ui.add_space(S1);
        setting(ui, "Contact", |ui| {
            ui.add(egui::TextEdit::singleline(&mut app.saved.mb_contact).align(egui::Align2::LEFT_CENTER).hint_text("email or URL (optional)").desired_width(320.0));
            help(ui, "MusicBrainz asks apps to say who's asking; this is sent with each lookup.");
        });

        ui.add_space(S2);
        widgets::section(ui, Icon::Info, "About");
        ui.add_space(S1);
        setting(ui, "Version", |ui| {
            ui.label(env!("CARGO_PKG_VERSION"));
        });
        help(ui, "The text of each licence, for what's built into the app:");
        for (name, text) in LICENCES {
            egui::CollapsingHeader::new(RichText::new(*name).color(ink(ui).muted)).show(ui, |ui| {
                ui.set_max_width(640.0);
                ui.label(RichText::new(*text).size(font::META).color(ink(ui).muted));
            });
        }
    });
}

/// The rate the output plays at: its own, each song's, or one chosen from those it takes; then
/// what it plays at now, and a warning when that isn't what was asked for.
fn sample_rate(app: &mut App, ui: &mut Ui) {
    use crate::audio::Rate;
    let ink = ink(ui);
    let st = app.audio.status();
    let output = app.saved.output.clone();
    let rates = app.rates.get_or_insert_with(|| crate::audio::rates(output.as_deref())).clone();
    let name = |r: Rate| match r {
        Rate::Output => "like the output".to_string(),
        Rate::Song => "each song's own".to_string(),
        Rate::Fixed(r) => khz(r),
    };
    let mut chosen = app.saved.rate;
    egui::ComboBox::from_id_salt("sample rate").selected_text(name(chosen)).width(200.0).show_ui(ui, |ui| {
        ui.selectable_value(&mut chosen, Rate::Output, name(Rate::Output));
        ui.selectable_value(&mut chosen, Rate::Song, name(Rate::Song));
        for r in &rates {
            ui.selectable_value(&mut chosen, Rate::Fixed(*r), khz(*r));
        }
        // One chosen before that this output doesn't list, so it can be seen what's chosen.
        if let Rate::Fixed(r) = app.saved.rate
            && !rates.contains(&r)
        {
            ui.selectable_value(&mut chosen, app.saved.rate, format!("{} (not on this output)", khz(r)));
        }
    });
    if chosen != app.saved.rate {
        app.choose_rate(chosen);
    }
    let playing = st.path.is_some();
    if let Some(out) = st.rate {
        let (line, warning) = rate_lines(chosen, out, st.mixed, st.song_rate.filter(|_| playing));
        ui.label(RichText::new(line).size(font::UI).color(ink.muted));
        if let Some(w) = warning {
            ui.label(RichText::new(w).size(font::UI).color(ink.warn));
        }
    }
    help(
        ui,
        if cfg!(windows) {
            "Songs at another rate than the output's are converted on the way. Windows plays each output at the rate set for it in Sound settings, and converts what it's sent to that rate, whatever is chosen here."
        } else {
            "Songs at another rate than the output's are converted on the way. With each song's own, the output changes to the rate of each song as it begins, so none is converted; where the rate changes between songs there's a short pause. A rate chosen here is set on the output itself, so the system and other apps play at it too while Pausetape plays."
        },
    );
}

/// What's said below the choice of rate: what the output plays at and whether the song is
/// converted, then a warning when that isn't what was asked for. `out` is the rate the output
/// was opened at; `mixed`, the system's own rate for it where it converts to that (Windows),
/// which is then what's heard; `song`, the rate of the song playing.
fn rate_lines(chosen: crate::audio::Rate, out: u32, mixed: Option<u32>, song: Option<u32>) -> (String, Option<String>) {
    use crate::audio::Rate;
    let heard = mixed.unwrap_or(out);
    let mut line = format!("the output plays at {}", khz(heard));
    match song {
        Some(s) if s != heard => line.push_str(&format!("; this song is at {}, converted on the way", khz(s))),
        Some(_) => line.push_str(", the song's own rate"),
        None => {}
    }
    let warning = match mixed {
        // Windows doesn't let the choice change the output's rate.
        Some(m) if chosen != Rate::Output => Some(format!(
            "Windows plays this output at {}, the rate set for it in Sound settings (the output's Properties › Advanced), and converts what Pausetape sends to it. To play at another rate, change it there.",
            khz(m)
        )),
        // Asked for a rate the output didn't take.
        _ => {
            let wanted = match chosen {
                Rate::Fixed(r) => Some(r),
                Rate::Song => song,
                Rate::Output => None,
            };
            wanted.filter(|&r| r != out).map(|r| format!("This output won't play at {}, so it plays at {}.", khz(r), khz(out)))
        }
    };
    (line, warning)
}

/// A sample rate in kHz: "44.1 kHz", "96 kHz".
fn khz(hz: u32) -> String {
    if hz.is_multiple_of(1000) { format!("{} kHz", hz / 1000) } else { format!("{:.1} kHz", hz as f32 / 1000.0) }
}

/// What's built into the app, with the licence that asks for its text to go along with it.
const LICENCES: &[(&str, &str)] = &[
    ("Pausetape (MIT)", include_str!("../../LICENSE")),
    ("ET Book, the type of the music (MIT)", include_str!("../../assets/fonts/LICENSE-ET-Book.txt")),
    ("Courier Prime, the type of the figures (SIL Open Font Licence)", include_str!("../../assets/fonts/OFL-Courier-Prime.txt")),
    ("Kalam, the type of the names (SIL Open Font Licence)", include_str!("../../assets/fonts/OFL-Kalam.txt")),
];

/// One artist decision to take back.
enum Undo {
    Merge(usize),
    Reject(String, String),
    Name(String),
}

#[cfg(test)]
mod tests {
    use super::rate_lines;
    use crate::audio::Rate;

    #[test]
    fn the_rate_said_is_the_one_heard() {
        // The output itself follows the song (macOS): nothing converted, nothing to warn of.
        assert_eq!(rate_lines(Rate::Song, 96_000, None, Some(96_000)), ("the output plays at 96 kHz, the song's own rate".into(), None));
        // An output that won't take the song's rate.
        let (line, warning) = rate_lines(Rate::Song, 48_000, None, Some(192_000));
        assert_eq!(line, "the output plays at 48 kHz; this song is at 192 kHz, converted on the way");
        assert_eq!(warning.as_deref(), Some("This output won't play at 192 kHz, so it plays at 48 kHz."));
        // Windows mixes at its own rate: the stream at 192 kHz is heard at 96, and the choice
        // can't change that.
        let (line, warning) = rate_lines(Rate::Song, 192_000, Some(96_000), Some(192_000));
        assert_eq!(line, "the output plays at 96 kHz; this song is at 192 kHz, converted on the way");
        assert!(warning.is_some_and(|w| w.starts_with("Windows plays this output at 96 kHz")));
        let (line, warning) = rate_lines(Rate::Fixed(44_100), 44_100, Some(48_000), None);
        assert_eq!(line, "the output plays at 48 kHz");
        assert!(warning.is_some());
        // Like the output, on Windows: the line alone, as it's what was asked for.
        assert_eq!(rate_lines(Rate::Output, 48_000, Some(48_000), Some(44_100)), ("the output plays at 48 kHz; this song is at 44.1 kHz, converted on the way".into(), None));
    }
}
