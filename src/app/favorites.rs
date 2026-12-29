//! Favourite songs: a playlist like the others (it goes on a card the same way, and undo takes
//! changes back the same way), always there and first, filled by the heart on any song, ⌘L, or
//! the menu.

use super::*;
use crate::card::playlist::FAVORITES;

impl Saved {
    /// The favourites, first among the playlists: made if missing; a playlist already called so
    /// becomes them.
    pub(super) fn keep_favorites(&mut self) {
        match self.playlists.iter().position(Playlist::is_favorites) {
            Some(0) => {}
            Some(i) => {
                let fav = self.playlists.remove(i);
                self.playlists.insert(0, fav);
            }
            None => self.playlists.insert(0, Playlist { name: FAVORITES.into(), tracks: Vec::new() }),
        }
    }
}

impl App {
    /// The favourite songs' ids (`Track::id`), to mark them where songs are listed.
    pub fn favorite_ids(&self) -> HashSet<PathBuf> {
        self.saved.playlists.iter().find(|p| p.is_favorites()).map(|p| p.tracks.iter().cloned().collect()).unwrap_or_default()
    }

    pub fn is_favorite(&self, song: usize) -> bool {
        let id = self.tracks[song].id();
        self.saved.playlists.iter().find(|p| p.is_favorites()).is_some_and(|p| p.tracks.contains(&id))
    }

    /// What ⌘L hearts: the songs selected in the library (the selected albums', in the table),
    /// else the song playing.
    pub fn favorite_target(&self) -> Vec<usize> {
        let selected: Vec<usize> = match (self.tab, self.saved.album_table) {
            (Tab::Library, false) => self.selected.iter().copied().collect(),
            (Tab::Library, true) => self.index.artists.iter().flat_map(|a| {
                let ck = &self.index.clusters[a.cluster].key;
                a.albums.iter().filter(|al| self.selected_albums.contains(&al.id(ck))).flat_map(|al| al.tracks.iter().copied())
            }).collect(),
            _ => Vec::new(),
        };
        if selected.is_empty() { self.current().into_iter().collect() } else { selected }
    }

    /// These songs into the favourites, at the end; or out of them, if they're all there already
    /// (as ⌘D does with the card). A notice says so, and undo takes it back.
    pub fn toggle_favorites(&mut self, songs: &[usize]) {
        if songs.is_empty() {
            return;
        }
        self.saved.keep_favorites();
        let ids: Vec<PathBuf> = songs.iter().map(|&t| self.tracks[t].id()).collect();
        let all = ids.iter().all(|id| self.saved.playlists[0].tracks.contains(id));
        let what = match songs {
            [one] => format!("“{}”", self.tracks[*one].display_title()),
            _ => format!("{} songs", songs.len()),
        };
        self.remember_playlists(if all { format!("taking {what} out of {FAVORITES}") } else { format!("adding {what} to {FAVORITES}") });
        let list = &mut self.saved.playlists[0].tracks;
        if all {
            list.retain(|id| !ids.contains(id));
        } else {
            for id in ids {
                if !list.contains(&id) {
                    list.push(id);
                }
            }
        }
        self.write_preview = None;
        self.notice_undoable(if all { format!("took {what} out of {FAVORITES}") } else { format!("added {what} to {FAVORITES}") });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(names: &[&str]) -> Saved {
        let playlists = names.iter().map(|n| Playlist { name: n.to_string(), tracks: Vec::new() }).collect();
        Saved { playlists, ..Saved::default() }
    }

    fn names(s: &Saved) -> Vec<&str> {
        s.playlists.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn the_favourites_are_always_there_and_first() {
        let mut s = named(&["Road Trip"]);
        s.keep_favorites();
        assert_eq!(names(&s), ["Favorites", "Road Trip"]);
        s.keep_favorites();
        assert_eq!(names(&s), ["Favorites", "Road Trip"], "made once");
        let mut s = named(&["Road Trip", "favorites"]);
        s.keep_favorites();
        assert_eq!(names(&s), ["favorites", "Road Trip"], "a playlist already called so becomes them");
    }
}
