//! The play queue on top of the audio thread. The thread owns the queue and moves from song to
//! song by itself; the app follows its position (`follow_audio`) to show the right song, cover
//! and waveform whenever the window is drawn.

use super::*;

impl App {
    /// A song as the audio thread plays it. Songs nothing here can decode (Opus, APE… without
    /// ffmpeg) stay in the queue as `None`, so positions match, and the thread steps over them.
    fn queue_item(&self, i: usize) -> crate::audio::Item {
        let t = &self.tracks[i];
        t.plays_here().then(|| (t.path.clone(), t.cue.as_ref().map(|c| (c.start_time(), c.end_time()))))
    }

    /// Play `queue` from `start`. Shuffling, the song at `start` plays first and the rest
    /// follow in an order of chance; the queue's own order is kept to go back to.
    pub fn play(&mut self, queue: Vec<usize>, start: usize) {
        self.unshuffled = None;
        if self.saved.shuffle && queue.len() > 1 {
            let start = start.min(queue.len() - 1);
            let mut rest: Vec<usize> = queue.iter().enumerate().filter(|&(i, _)| i != start).map(|(_, &t)| t).collect();
            shuffle(&mut rest);
            let order = std::iter::once(queue[start]).chain(rest).collect();
            self.unshuffled = Some(queue);
            return self.load_queue(order, 0);
        }
        self.load_queue(queue, start);
    }

    /// The queue as it stands again from `qpos`, after it ended (its order as it is).
    pub fn play_again(&mut self) {
        self.load_queue(self.queue.clone(), self.qpos);
    }

    fn load_queue(&mut self, queue: Vec<usize>, start: usize) {
        let items = queue.iter().map(|&i| self.queue_item(i)).collect();
        self.queue = queue;
        self.qpos = start;
        self.audio.play_queue(items, start);
        self.show_current();
        self.tell_queue();
    }

    /// The queue's songs to the system's Now Playing, which shows whichever of them plays.
    pub(super) fn tell_queue(&self) {
        let Some(np) = &self.now_playing else { return };
        let song = |&i: &usize| {
            let t = &self.tracks[i];
            crate::nowplaying::Song { title: t.display_title(), artist: t.artist.clone(), album: t.album.clone(), duration: t.duration, path: t.path.clone(), cover: t.cover.clone() }
        };
        np.set_queue(self.queue.iter().map(song).collect());
    }

    /// Shuffle the queue, or put it back in its own order. What's playing goes on: shuffling,
    /// it comes first and every other song after it by chance (those played before too, as the
    /// queue repeats); back in order, it's where it was, and songs added meanwhile stay after the
    /// song they followed.
    pub fn set_shuffle(&mut self, on: bool) {
        self.saved.shuffle = on;
        if !on {
            if let Some(own) = self.unshuffled.take() {
                let e = in_order(&own, &self.queue_entries());
                self.edit_queue(e);
            }
            return;
        }
        if self.unshuffled.is_some() || self.queue.len() < 2 {
            return;
        }
        self.unshuffled = Some(self.queue.clone());
        let mut rest: Vec<(usize, Option<usize>)> = self.queue_entries().into_iter().filter(|&(_, p)| p != Some(self.qpos)).collect();
        shuffle(&mut rest);
        let e = std::iter::once((self.queue[self.qpos], Some(self.qpos))).chain(rest).collect();
        self.edit_queue(e);
    }

    /// What happens when a song ends: the next, round again after the last, or the same.
    pub fn set_repeat(&mut self, r: audio::Repeat) {
        self.saved.repeat = r;
        self.audio.repeat(r);
    }

    /// The queue's songs found again in a new library (`now`: song id to its place), the
    /// order to go back to with them; none, if one of its songs is gone.
    pub(super) fn follow_unshuffled(&mut self, now: &HashMap<PathBuf, usize>, before: &[Track]) {
        self.unshuffled = self.unshuffled.take().and_then(|own| own.iter().map(|&i| now.get(&before[i].id()).copied()).collect());
    }

    pub fn current(&self) -> Option<usize> {
        self.queue.get(self.qpos).copied()
    }

    /// Play through this output (an id from `audio::outputs`, named as listed), or the system's
    /// default; what's playing moves to it from where it is.
    pub fn choose_output(&mut self, output: Option<(String, String)>) {
        let (id, name) = output.unzip();
        self.saved.output_name = name.unwrap_or_default();
        self.saved.output = id.clone();
        self.audio.output(id);
        self.rates = None;
    }

    /// Play at this sample rate (Settings); what's playing carries on at it.
    pub fn choose_rate(&mut self, r: audio::Rate) {
        self.saved.rate = r;
        self.audio.rate(r);
    }

    /// Catch up with the audio thread: the song it's on, and songs it stepped over.
    pub(super) fn follow_audio(&mut self) {
        let (skipped, why) = self.audio.take_skipped();
        if skipped > 0 {
            let why = why.map(|w| format!(" (last: {w})")).unwrap_or_default();
            self.notice(format!("skipped {} Pausetape can't play{why}", plural_files(skipped)));
        }
        let status = self.audio.status();
        if status.stand_in != self.stand_in {
            self.stand_in = status.stand_in;
            let name = &self.saved.output_name;
            if status.stand_in {
                self.notice(format!("{name} isn't connected: playing through the system's output until it's back"));
            } else if self.saved.output.is_some() {
                self.notice(format!("playing through {name} again"));
            }
        }
        if let Some(i) = status.index
            && i != self.qpos
            && i < self.queue.len()
        {
            self.qpos = i;
            // The lyrics follow the song that's begun, not one chosen before it.
            self.lyrics_song = None;
            self.lyrics_follow = true;
            self.show_current();
        }
    }

    /// Load the cover and waveform of the song at `qpos`, if not already shown.
    fn show_current(&mut self) {
        let Some(i) = self.current() else { return };
        let t = &self.tracks[i];
        let (path, id, expected) = (t.path.clone(), t.id(), t.duration);
        let span = t.cue.as_ref().map(|c| (c.start_time(), c.end_time()));
        if self.cover.as_ref().is_none_or(|(p, _, _)| *p != path) {
            self.load_cover(path.clone());
        }
        if self.envelope.as_ref().is_none_or(|(p, _)| *p != id) {
            self.envelope = None;
            self.spawn(move |tx| {
                match audio::envelope(&path, span, expected) {
                    Some(audio::Envelope::Loudness(env)) => _ = tx.send(Msg::Envelope(id, env)),
                    Some(audio::Envelope::Damaged(why)) => _ = tx.send(Msg::Damaged(path, why)),
                    None => {}
                }
            });
        }
    }
    /// Playing a file found its audio broken: it's listed with the damaged files, with what's
    /// wrong, until the file changes; a notice says so once. It still plays and goes on the card.
    /// card, and remembered as damaged until the file changes; a notice says so once.
    pub(super) fn found_damaged(&mut self, path: &std::path::Path, why: String) {
        let mut name = None;
        for t in self.tracks.iter_mut().filter(|t| t.path == path && !t.harmed()) {
            name.get_or_insert_with(|| t.display_title());
            t.damage = Some(why.clone());
        }
        let Some(name) = name else { return };
        if let Some(db) = &mut self.db
            && let Err(e) = db.mark_damaged(path, &why)
        {
            self.notice(format!("couldn't note the damage in the library database (it's found again when played): {e:#}"));
        }
        self.refresh_on_card();
        self.notice(format!("“{name}” is damaged: {why}. It's under Review › Damaged files"));
    }

    /// Look up the cover for a track path in the background (`Msg::Cover`): one waiting to be
    /// embedded, else the file's own.
    pub fn load_cover(&mut self, p: std::path::PathBuf) {
        let pending = self.tracks.iter().find(|t| t.path == p).and_then(|t| t.cover.clone());
        self.spawn(move |tx| {
            let found = match pending {
                Some(f) => crate::library::cover::load_image(&f).map(|img| (img, Some(f))),
                None => crate::library::cover::load(&p),
            };
            let file = found.as_ref().and_then(|(_, f)| f.clone());
            let img = found.map(|(rgba, _)| egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()));
            let _ = tx.send(Msg::Cover(p.clone(), img, file));
        });
    }

    /// Change the queue while it plays: `entries` is the new queue, each song with where it was
    /// (`None` for one just added). What's playing goes on.
    fn edit_queue(&mut self, entries: Vec<(usize, Option<usize>)>) {
        let moved = moved_to(self.queue.len(), &entries);
        let items = entries.iter().map(|&(t, _)| self.queue_item(t)).collect();
        self.queue = entries.iter().map(|&(t, _)| t).collect();
        self.qpos = moved.get(self.qpos).copied().flatten().unwrap_or(0);
        self.audio.edit_queue(items, moved);
        self.tell_queue();
    }

    /// The queue as it is, each song with its own position: the start of an edit.
    fn queue_entries(&self) -> Vec<(usize, Option<usize>)> {
        self.queue.iter().enumerate().map(|(i, &t)| (t, Some(i))).collect()
    }

    /// Play these songs after the one playing (or now, if nothing is queued).
    pub fn play_next(&mut self, songs: &[usize]) {
        if self.queue.is_empty() {
            return self.play(songs.to_vec(), 0);
        }
        let mut e = self.queue_entries();
        let at = (self.qpos + 1).min(e.len());
        e.splice(at..at, songs.iter().map(|&t| (t, None)));
        self.edit_queue(e);
        self.notice(format!("{} next", self.songs_named(songs, "plays", "play")));
    }

    /// Add these songs to the end of the queue (or play them, if nothing is queued).
    pub fn add_to_queue(&mut self, songs: &[usize]) {
        if self.queue.is_empty() {
            return self.play(songs.to_vec(), 0);
        }
        let mut e = self.queue_entries();
        e.extend(songs.iter().map(|&t| (t, None)));
        self.edit_queue(e);
        self.notice(format!("{} at the end of the queue", self.songs_named(songs, "plays", "play")));
    }

    /// Take a song out of the queue (not the one playing).
    pub fn remove_from_queue(&mut self, pos: usize) {
        if pos == self.qpos || pos >= self.queue.len() {
            return;
        }
        let mut e = self.queue_entries();
        e.remove(pos);
        self.edit_queue(e);
    }

    /// Move a song in the queue from `from` to `to`.
    pub fn move_in_queue(&mut self, from: usize, to: usize) {
        if from >= self.queue.len() || to >= self.queue.len() || from == to {
            return;
        }
        let mut e = self.queue_entries();
        let entry = e.remove(from);
        e.insert(to, entry);
        self.edit_queue(e);
    }

    /// Take out everything after the song playing.
    pub fn clear_upcoming(&mut self) {
        let mut e = self.queue_entries();
        e.truncate(self.qpos + 1);
        self.edit_queue(e);
    }

    /// "“Hunter” plays" or "3 songs play", for notices about the queue.
    fn songs_named(&self, songs: &[usize], one: &str, many: &str) -> String {
        match songs {
            [t] => format!("“{}” {one}", self.tracks[*t].display_title()),
            _ => format!("{} songs {many}", songs.len()),
        }
    }

    /// The cover of the album whose first song is `p`, for the details panel, unless it's the
    /// one shown or on its way.
    pub fn want_detail_cover(&mut self, p: &std::path::Path) {
        if self.detail_cover.as_ref().is_some_and(|(q, _)| q == p) {
            return;
        }
        self.detail_cover = Some((p.to_path_buf(), None));
        self.load_detail_cover(p.to_path_buf());
    }

    /// These songs' cover changed (found, added, dropped, written into them): the player's and
    /// the details panel's are looked up again, what's shown kept until the new one comes.
    pub(super) fn covers_changed(&mut self, songs: &[usize]) {
        if let Some(c) = self.current().filter(|c| songs.contains(c)) {
            self.load_cover(self.tracks[c].path.clone());
        }
        if let Some((p, _)) = &self.detail_cover
            && songs.iter().any(|&i| self.tracks[i].path == *p)
        {
            self.load_detail_cover(p.clone());
        }
    }

    fn load_detail_cover(&mut self, p: std::path::PathBuf) {
        let pending = self.tracks.iter().find(|t| t.path == p).and_then(|t| t.cover.clone());
        self.spawn(move |tx| {
            let rgba = match pending {
                Some(f) => crate::library::cover::load_image(&f),
                None => crate::library::cover::load(&p).map(|(img, _)| img),
            };
            let img = rgba.map(|rgba| egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()));
            let _ = tx.send(Msg::DetailCover(p, img));
        });
    }

    /// The next song; after the last, the first (repeating all) or silence. The playback thread
    /// decides, as it does for the system's media keys, so both move the same way.
    pub fn next(&mut self) {
        self.audio.next();
    }

    /// Like most players: the song before (stepping over songs that can't play here; from the
    /// first, the last when repeating all), or this one from its start past its first seconds.
    pub fn prev(&mut self) {
        self.audio.previous();
    }
}

/// Shuffle `v` in place (Fisher–Yates), seeded afresh each time from the system's randomness.
fn shuffle<T>(v: &mut [T]) {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    let mut x = h.finish() | 1;
    for i in (1..v.len()).rev() {
        // xorshift64
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

/// A shuffled queue's `entries` (song, place) back in the order of `own`, the queue before it
/// was shuffled. A song added since (not in `own`, or more times than there) stays after the
/// song it followed, at the start if none did; one added after all of the queue's own songs
/// (at the end of the queue) stays at the end.
fn in_order(own: &[usize], entries: &[(usize, Option<usize>)]) -> Vec<(usize, Option<usize>)> {
    let mut places: HashMap<usize, std::collections::VecDeque<usize>> = HashMap::new();
    for (i, &t) in own.iter().enumerate() {
        places.entry(t).or_default().push_back(i);
    }
    let found: Vec<Option<usize>> = entries.iter().map(|e| places.get_mut(&e.0).and_then(|q| q.pop_front())).collect();
    let last_own = found.iter().rposition(Option::is_some);
    // Each entry's rank: (place in `own` of the song it is or follows, how many added songs
    // after that one).
    let (mut after, mut added) = (-1i64, 0);
    let mut ranks = Vec::with_capacity(entries.len());
    for (i, f) in found.iter().enumerate() {
        match f {
            Some(p) => (after, added) = (*p as i64, 0),
            None if last_own.is_none_or(|l| i > l) => (after, added) = (i64::MAX, added + 1),
            None => added += 1,
        }
        ranks.push((after, added));
    }
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by_key(|&i| ranks[i]);
    order.into_iter().map(|i| entries[i]).collect()
}

/// Where each entry of a queue `len` long went in `entries` (each with the position it had,
/// `None` for one added). An entry taken out goes where the one before it went, so playback
/// carries on after it; `None` if nothing before it stayed.
fn moved_to(len: usize, entries: &[(usize, Option<usize>)]) -> Vec<Option<usize>> {
    let mut moved = vec![None; len];
    for (new, &(_, old)) in entries.iter().enumerate() {
        if let Some(old) = old.filter(|&o| o < len) {
            moved[old] = Some(new);
        }
    }
    let mut last = None;
    for m in &mut moved {
        match m {
            Some(_) => last = *m,
            None => *m = last,
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::{in_order, moved_to, shuffle};

    #[test]
    fn shuffling_keeps_every_song() {
        let mut v: Vec<usize> = (0..50).collect();
        shuffle(&mut v);
        assert_ne!(v, (0..50).collect::<Vec<_>>(), "an order of chance (1 in 50! to fail)");
        v.sort();
        assert_eq!(v, (0..50).collect::<Vec<_>>());
    }

    #[test]
    fn unshuffling_puts_songs_back_and_added_ones_after_the_song_they_followed() {
        // Own order a b c d (10..13), shuffled to c a d b; then x added after c ("play next")
        // and y at the end.
        let own = [10, 11, 12, 13];
        let e = [(12, Some(0)), (20, None), (10, Some(1)), (13, Some(2)), (11, Some(3)), (21, None)];
        let back: Vec<usize> = in_order(&own, &e).iter().map(|&(t, _)| t).collect();
        assert_eq!(back, [10, 11, 12, 20, 13, 21]);
        // A song taken out meanwhile is simply missing; one there twice keeps both places.
        let own = [10, 11, 10, 12];
        let e = [(10, Some(0)), (12, Some(1)), (10, Some(2))];
        let back: Vec<usize> = in_order(&own, &e).iter().map(|&(t, _)| t).collect();
        assert_eq!(back, [10, 10, 12]);
        // An added song before any of the queue's own stays first.
        let back: Vec<usize> = in_order(&[10, 11], &[(20, None), (11, Some(0)), (10, Some(1))]).iter().map(|&(t, _)| t).collect();
        assert_eq!(back, [20, 10, 11]);
    }

    #[test]
    fn songs_inserted_after_the_one_playing_move_the_rest_along() {
        // Playing position 1 of [a, b, c]; two songs go in after it: [a, b, x, y, c].
        let e = [(10, Some(0)), (11, Some(1)), (20, None), (21, None), (12, Some(2))];
        assert_eq!(moved_to(3, &e), vec![Some(0), Some(1), Some(4)]);
    }

    #[test]
    fn a_song_taken_out_hands_its_place_to_the_one_before() {
        // [a, b, c, d] without c: playing c would go on with d, after b's new place.
        let e = [(10, Some(0)), (11, Some(1)), (13, Some(3))];
        assert_eq!(moved_to(4, &e), vec![Some(0), Some(1), Some(1), Some(2)]);
        // Without a, nothing before it stayed: from the start.
        let e = [(11, Some(1)), (12, Some(2))];
        assert_eq!(moved_to(3, &e), vec![None, Some(0), Some(1)]);
    }

    #[test]
    fn a_moved_song_is_followed() {
        // [a, b, c] with a moved to the end: [b, c, a].
        let e = [(11, Some(1)), (12, Some(2)), (10, Some(0))];
        assert_eq!(moved_to(3, &e), vec![Some(2), Some(0), Some(1)]);
    }
}
