//! Debug builds only: `PAUSETAPE_SHOT=<dir>` stages a demo (expand, play, look up, playlist),
//! saves a screenshot of every tab as PPM, then quits. `PAUSETAPE_SHOT_ARTIST` (default
//! Radiohead) chooses the album played and looked up; more switches below. Handy for checking
//! the look headlessly.
//! The demo changes playlists and the active write in memory only: `App::save` skips saving
//! while it runs, so a tester's real settings are left alone.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::app::{App, Tab};
use crate::card::playlist::{FAVORITES, Playlist};

const TABS: [(Tab, &str); 16] = [
    (Tab::Library, "folders"),
    (Tab::Library, "picker"),
    (Tab::Library, "cardpicker"),
    (Tab::Library, "library"),
    (Tab::Library, "tageditor"),
    (Tab::Library, "job"),
    (Tab::Library, "albums"),
    (Tab::Library, "covers"),
    (Tab::Card, "card"),
    (Tab::Card, "cardowner"),
    (Tab::Card, "syncconfirm"),
    (Tab::Card, "takeover"),
    (Tab::Card, "playertest"),
    (Tab::Playlists, "playlists"),
    (Tab::Genres, "genres"),
    (Tab::Settings, "settings"),
];

pub struct Shooter {
    dir: PathBuf,
    step: usize,
    until: Option<Instant>,
    /// PAUSETAPE_SHOT_SURVEY: check the card's own music once the comparison is in (reads only).
    survey: bool,
    /// The app looks for cards plugged in only once the demo is set up (PAUSETAPE_SHOT_WATCH).
    pub watch: bool,
}

impl Shooter {
    pub fn from_env() -> Option<Self> {
        std::env::var_os("PAUSETAPE_SHOT").map(|d| Shooter { dir: d.into(), step: 0, until: None, survey: std::env::var_os("PAUSETAPE_SHOT_SURVEY").is_some(), watch: false })
    }

    pub fn tick(&mut self, app: &mut App, ctx: &egui::Context) {
        ctx.request_repaint();
        // The "job" shot shows a pretend write, so it doesn't wait for that one.
        let pretend = app.busy.as_ref().is_some_and(|b| b.stop.is_some()) && self.step / 2 < TABS.len() && TABS[self.step.saturating_sub(1) / 2].1 == "job";
        // PAUSETAPE_SHOT_SOURCE=<missing folder>: the library stays empty; go on once that's known.
        let waiting = app.tracks.is_empty() && !app.source_missing;
        if waiting || (app.busy.is_some() && !pretend) || self.until.is_some_and(|t| Instant::now() < t) {
            return;
        }
        if self.survey && app.write_preview.as_ref().is_some_and(|(_, p)| p.foreign > 0) {
            self.survey = false;
            app.survey_card();
            return;
        }
        if self.step == 0 {
            // PAUSETAPE_SHOT_SIZE=720x560 checks narrow-window layouts.
            if let Some((w, h)) = std::env::var("PAUSETAPE_SHOT_SIZE").ok().and_then(|v| {
                let (w, h) = v.split_once('x')?;
                Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
            }) {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
            }
            // PAUSETAPE_SHOT_THEME=light|dark, whatever the saved choice.
            match std::env::var("PAUSETAPE_SHOT_THEME").as_deref() {
                Ok("light") => ctx.set_theme(egui::ThemePreference::Light),
                Ok("dark") => ctx.set_theme(egui::ThemePreference::Dark),
                _ => {}
            }
            // PAUSETAPE_SHOT_ACCENT=teal (any name from the settings tab).
            if let Some(a) = std::env::var("PAUSETAPE_SHOT_ACCENT").ok().and_then(|n| crate::ui::theme::Accent::ALL.into_iter().find(|a| a.name() == n)) {
                app.saved.accent = a;
                crate::ui::theme::set_accent(ctx, a);
            }
            for a in &app.index.artists {
                app.expanded.insert(crate::library::names::artist_key(&a.name));
            }
            // PAUSETAPE_SHOT_ARTIST picks whose album plays and is looked up (preferring an
            // album stored as one file with a CUE sheet).
            let who = std::env::var("PAUSETAPE_SHOT_ARTIST").unwrap_or_else(|_| "Radiohead".into());
            let found = app.index.artists.iter().enumerate().find(|(_, a)| a.name.eq_ignore_ascii_case(&who));
            // Favourites: the song playing and another of its album.
            let mut loved = Vec::new();
            if let Some((ai, a)) = found {
                // PAUSETAPE_SHOT_ALBUM=<text>: the album whose title holds it, instead.
                let named = std::env::var("PAUSETAPE_SHOT_ALBUM").ok().and_then(|n| a.albums.iter().position(|al| al.title.as_deref().is_some_and(|t| t.to_lowercase().contains(&n.to_lowercase()))));
                let al = named.or_else(|| a.albums.iter().position(|al| al.tracks.iter().any(|&i| app.tracks[i].cue.is_some()))).unwrap_or(0);
                let (queue, cluster) = (a.albums[al].tracks.clone(), a.cluster);
                // PAUSETAPE_SHOT_TRACK=<n>: the album's nth song plays (1 is the first); else the second.
                let nth = std::env::var("PAUSETAPE_SHOT_TRACK").ok().and_then(|v| v.parse::<usize>().ok()).map_or(1, |n| n.saturating_sub(1));
                let nth = nth.min(queue.len().saturating_sub(1));
                loved = [nth, nth + 2].iter().filter_map(|&n| queue.get(n)).map(|&i| app.tracks[i].id()).collect();
                app.play(queue, nth);
                // PAUSETAPE_SHOT_NO_LOOKUP=1: no MusicBrainz suggestions for the album (the artist's still come).
                if std::env::var_os("PAUSETAPE_SHOT_NO_LOOKUP").is_none() {
                    app.lookup_album(ai, al);
                }
                app.ask_artist_info(cluster, None);
            }
            let some: Vec<PathBuf> = app.tracks.iter().take(5).map(|t| t.id()).collect();
            app.saved.playlists = vec![Playlist { name: FAVORITES.into(), tracks: loved }, Playlist { name: "Road Trip".into(), tracks: some }];
            app.active_playlist = Some(1);
            app.preview_tidy();
            app.filter = std::env::var("PAUSETAPE_SHOT_FILTER").unwrap_or_default();
            // PAUSETAPE_SHOT_DUPLICATES=1 opens the library on the duplicate copies.
            app.duplicates_only = std::env::var_os("PAUSETAPE_SHOT_DUPLICATES").is_some();
            app.card_filter = app.filter.clone();
            for a in &app.index.artists {
                app.card_expanded.insert(app.index.clusters[a.cluster].key.clone());
            }
            app.write_mut().playlists.insert("Road Trip".into());
            // PAUSETAPE_SHOT_ON_CARD=<text>: pretend, in memory, that the write put the albums
            // whose title contains <text> (all but one song of the first) on the card.
            if let Ok(what) = std::env::var("PAUSETAPE_SHOT_ON_CARD") {
                let plan = app.write().plan(&app.tracks, &app.index);
                let mut first = true;
                let mut written = Vec::new();
                for a in &app.index.artists {
                    for al in a.albums.iter().filter(|al| al.title.as_deref().is_some_and(|t| t.to_lowercase().contains(&what.to_lowercase()))) {
                        let skip_one = std::mem::take(&mut first);
                        for p in plan.iter().filter(|p| al.tracks.contains(&p.track)).skip(skip_one as usize) {
                            written.push(crate::card::Written { rel: p.rel.clone(), size: 0, source: None });
                        }
                    }
                }
                app.write_mut().manifest = written;
                app.refresh_on_card();
            }
            // PAUSETAPE_SHOT_TOGGLE=<text>: send albums whose title contains <text> to the card,
            // or take them off, in memory, to show the marks of changes waiting for Sync.
            if let Ok(what) = std::env::var("PAUSETAPE_SHOT_TOGGLE") {
                let mut toggle = Vec::new();
                for (ai, a) in app.index.artists.iter().enumerate() {
                    let ck = &app.index.clusters[a.cluster].key;
                    for (bi, al) in a.albums.iter().enumerate().filter(|(_, al)| al.title.as_deref().is_some_and(|t| t.to_lowercase().contains(&what.to_lowercase()))) {
                        toggle.push((ai, bi, !app.write().custom.includes(ck, al, &a.albums)));
                    }
                }
                for (ai, bi, on) in toggle {
                    app.card_album(ai, bi, on);
                }
            }
            // PAUSETAPE_SHOT_SONGS=<text>: the first two songs of albums whose title contains <text>
            // sent to the card on their own, or taken off it, in memory: albums in part.
            if let Ok(what) = std::env::var("PAUSETAPE_SHOT_SONGS") {
                let firsts: Vec<Vec<usize>> = app.index.artists.iter().flat_map(|a| &a.albums).filter(|al| al.title.as_deref().is_some_and(|t| t.to_lowercase().contains(&what.to_lowercase()))).map(|al| al.tracks.iter().take(2).copied().collect()).collect();
                for songs in firsts {
                    let on = !app.songs_on_card(&songs);
                    app.card_songs(&songs, on);
                }
            }
            // PAUSETAPE_SHOT_DEVICE=stock|walkman|rockbox|other: write for that player instead of
            // RECHO, in the music folder it looks in.
            use crate::card::Device;
            let device = match std::env::var("PAUSETAPE_SHOT_DEVICE").as_deref() {
                Ok("stock") => Some(Device::EchoMiniStock),
                Ok("walkman") => Some(Device::Walkman),
                Ok("rockbox") => Some(Device::Rockbox),
                Ok("other") => Some(Device::Other),
                _ => None,
            };
            if let Some(d) = device {
                let w = app.write_mut();
                w.options.device = d;
                w.music_folder = d.music_folder().into();
            }
            // PAUSETAPE_SHOT_PATTERN=<pattern>: name the card's songs by it.
            if let Ok(p) = std::env::var("PAUSETAPE_SHOT_PATTERN") {
                app.write_mut().options.pattern = Some(p);
                app.refresh_on_card();
            }
            // PAUSETAPE_SHOT_QUEUE=1: two songs of another album to play next, and the queue open.
            if std::env::var_os("PAUSETAPE_SHOT_QUEUE").is_some()
                && let Some(other) = app.index.artists.iter().flat_map(|a| &a.albums).find(|al| !al.tracks.iter().any(|t| app.queue.contains(t)))
            {
                let next: Vec<usize> = other.tracks.iter().take(2).copied().collect();
                app.play_next(&next);
            }
            // PAUSETAPE_SHOT_SHUFFLE=1: the queue shuffled; PAUSETAPE_SHOT_REPEAT=all|one.
            if std::env::var_os("PAUSETAPE_SHOT_SHUFFLE").is_some() {
                app.set_shuffle(true);
            }
            match std::env::var("PAUSETAPE_SHOT_REPEAT").as_deref() {
                Ok("all") => app.set_repeat(crate::audio::Repeat::All),
                Ok("one") => app.set_repeat(crate::audio::Repeat::One),
                _ => {}
            }
            // PAUSETAPE_SHOT_MESSAGES=1: a session's messages, from an hour ago to now, and their list open.
            if std::env::var_os("PAUSETAPE_SHOT_MESSAGES").is_some() {
                let now = crate::card::now();
                let earlier = [
                    (3900, "Sync finished: 12 albums written, 3 taken off · 41.2 GB free on the card"),
                    (1500, "“OK Computer”: 6 suggested corrections from MusicBrainz, under its title"),
                    (420, "Fosi Audio K5 Pro isn't connected: playing through the system's output until it's back"),
                    (300, "playing through Fosi Audio K5 Pro again"),
                ];
                let mut history: Vec<(u64, String)> = earlier.iter().map(|&(ago, s)| (now - ago, s.to_string())).collect();
                history.append(&mut app.history);
                app.history = history;
            }
            // PAUSETAPE_SHOT_PROBLEMS=1: a tag write's problems, with long paths, above the library.
            if std::env::var_os("PAUSETAPE_SHOT_PROBLEMS").is_some() {
                let long = "writing /Volumes/Elements/Music/Lamp - 東京ユートピア通信 (2011)/03 - Jesus bleibet meine Freude [Herz und Mund und Tat und Leben BWV 147].mp3: Permission denied (os error 13)";
                app.problems = Some(crate::app::Problems { what: "writing tags".into(), list: vec![long.to_string(); 3], log: None });
            }
            // PAUSETAPE_SHOT_LYRICS=1: the details panel on the lyrics (=unfollowed: as if
            // scrolled by hand, not following the song).
            app.details_lyrics = std::env::var_os("PAUSETAPE_SHOT_LYRICS").is_some();
            app.lyrics_follow = std::env::var("PAUSETAPE_SHOT_LYRICS").map_or(true, |v| v != "unfollowed");
            // PAUSETAPE_SHOT_COMPACT=1: lists packed tight. PAUSETAPE_SHOT_TEXT=<size>: the text size
            // (1.25: a quarter larger).
            app.saved.compact = std::env::var_os("PAUSETAPE_SHOT_COMPACT").is_some();
            if let Some(z) = std::env::var("PAUSETAPE_SHOT_TEXT").ok().and_then(|v| v.parse::<f32>().ok()) {
                ctx.set_zoom_factor(z);
            }
            // PAUSETAPE_SHOT_CARD_SETUP=1: the card's view on its setup rather than its albums.
            app.card_setup_open = std::env::var_os("PAUSETAPE_SHOT_CARD_SETUP").is_some();
            // PAUSETAPE_SHOT_SELECT=1: three songs of the album that plays chosen for editing.
            if std::env::var_os("PAUSETAPE_SHOT_SELECT").is_some() {
                app.selected = app.queue.iter().take(3).copied().collect();
            }
            // PAUSETAPE_SHOT_CARD=<folder>: the card this write goes to (only read; the website's
            // shots use an empty FAT32 disk image).
            if let Some(card) = std::env::var_os("PAUSETAPE_SHOT_CARD") {
                app.write_mut().dest = Some(card.into());
            }
            // PAUSETAPE_SHOT_EMPTY=1: nothing chosen, as in a new setup for a card.
            if std::env::var_os("PAUSETAPE_SHOT_EMPTY").is_some() {
                app.write_mut().custom.chosen = Some(Default::default());
            }
            // PAUSETAPE_SHOT_ROOM=<GB>: pretend the card (an empty temporary folder) has this
            // much room, to show what the card tab offers when the choice doesn't fit.
            if let Some(gb) = std::env::var("PAUSETAPE_SHOT_ROOM").ok().and_then(|v| v.parse::<f64>().ok()) {
                let card = std::env::temp_dir().join("pausetape-shot-card");
                // Something copied by hand, for the take-over.
                let _ = std::fs::create_dir_all(card.join("Hand Copied"));
                let _ = std::fs::write(card.join("Hand Copied/01 - Song.mp3"), b"not really a song");
                app.write_mut().dest = Some(card);
                app.room_while_writing = Some((app.write().id.clone(), (gb * 1e9) as u64));
            }
            // PAUSETAPE_SHOT_WATCH=<a mounted scratch volume>: label it for a second setup,
            // "Road trip", that shares the first one's destination, then look for cards: the
            // volume should bring "Road trip" up. Writes only the label there.
            if let Some(vol) = std::env::var_os("PAUSETAPE_SHOT_WATCH").map(PathBuf::from) {
                app.write_mut().dest = Some(vol.clone());
                app.new_write(true);
                app.write_mut().name = "Road trip".into();
                let _ = crate::card::Label::of(app.write()).save(&vol);
                app.select_write(0);
                self.watch = true;
            }
            // PAUSETAPE_SHOT_DONE=<a mounted scratch volume>: as if a Sync to it had just finished,
            // its notice offering to eject it (nothing is written there, nor ejected).
            if let Some(vol) = std::env::var_os("PAUSETAPE_SHOT_DONE").map(PathBuf::from) {
                app.write_mut().dest = Some(vol);
                app.volumes = crate::card::volumes();
                app.notice("Done · “Echo Mini”: 412 copied · 0 unchanged · 0 removed · 3 left out · 0 retagged · 12 mac files cleaned");
                let id = app.write().id.clone();
                app.offer_eject(&id);
            }
            app.preview_write();
        }
        let (n, half) = (self.step / 2, self.step % 2);
        if n >= TABS.len() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if half == 0 {
            app.tab = TABS[n].0;
            app.picker = match TABS[n].1 {
                "picker" => Some(crate::ui::folders::Picker::Source(crate::ui::navigator::Navigator::new(app.saved.source.as_deref().and_then(|p| p.parent())))),
                "cardpicker" => Some(crate::ui::folders::Picker::Card { browse: None, show_all: true }),
                _ => None,
            };
            let filter = std::env::var("PAUSETAPE_SHOT_FILTER").unwrap_or_default();
            app.saved.album_table = TABS[n].1 == "albums";
            app.take_over_open = TABS[n].1 == "takeover";
            app.player_test_open = TABS[n].1 == "playertest";
            if TABS[n].1 == "playertest" {
                // Some answers, in memory, to show what they change.
                use crate::card::Sample;
                for (s, a) in [(Sample::Flac, true), (Sample::Aac, false), (Sample::Alac, true), (Sample::Flac384, false), (Sample::Cover, true)] {
                    app.set_tested(s, Some(a));
                }
            }
            // The first-run welcome, and the folder dialogs over it.
            app.welcome_open = matches!(TABS[n].1, "folders" | "picker" | "cardpicker");
            app.sync_confirm = (TABS[n].1 == "syncconfirm").then(|| (app.write().id.clone(), 4100, 4412));
            if TABS[n].1 == "cardowner" {
                // Another setup's card where this one writes: the note, and no Sync.
                if app.saved.writes.len() < 2 {
                    app.new_write(true);
                    app.write_mut().name = "Road trip".into();
                }
                let other = crate::card::Label::of(&app.saved.writes[1]);
                app.select_write(0);
                app.dest_label.get_or_insert(other);
            }
            // PAUSETAPE_SHOT_QUIET=1: no notice above the page (the scan's "40 songs…").
            if std::env::var_os("PAUSETAPE_SHOT_QUIET").is_some() {
                app.notices.clear();
            }
            app.filter = if TABS[n].1 == "covers" { "cover:no".into() } else { filter };
            if TABS[n].1 == "albums" {
                app.selected_albums = app.album_rows(&app.query()).iter().skip(2).take(2).map(|r| r.id.clone()).collect();
            } else {
                // Not carried into the shots after it (the card's table shares the selection).
                app.selected_albums.clear();
            }
            match TABS[n].1 {
                "tageditor" => app.edit_tags(app.queue.clone()),
                "job" => {
                    app.tag_edit = None;
                    app.busy = Some(crate::app::Busy::pretend("writing “Echo Mini”", 1204, 2466, 300));
                }
                "takeover" => {
                    app.tag_edit = None;
                    app.busy = None;
                    // The card's own label again, not the one the "cardowner" shot pretended, and
                    // the comparison (and check) that switching setups since has dropped.
                    app.refresh_label();
                    app.preview_write();
                    self.survey = std::env::var_os("PAUSETAPE_SHOT_SURVEY").is_some();
                }
                _ => {
                    app.tag_edit = None;
                    app.busy = None;
                }
            }
            // First tab waits for MusicBrainz and the waveform.
            self.until = Some(Instant::now() + Duration::from_millis(if n == 0 { 15000 } else { 600 }));
        } else {
            let path = self.dir.join(format!("{}.ppm", TABS[n].1));
            ctx.request_screenshot(move |img| {
                let mut out = format!("P6\n{} {}\n255\n", img.size[0], img.size[1]).into_bytes();
                for p in &img.pixels {
                    out.extend_from_slice(&[p.r(), p.g(), p.b()]);
                }
                let _ = std::fs::write(path, out);
            });
            self.until = Some(Instant::now() + Duration::from_millis(400));
        }
        self.step += 1;
    }
}
