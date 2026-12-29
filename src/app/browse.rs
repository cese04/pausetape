//! Browsing the library: what the search box asks of each album, and the album table's rows,
//! order and selection.

use super::*;
use crate::library::grouping::{Quality, describe};
use crate::library::search::{AlbumFacts, CardFacts, Query};

/// The album table's columns, and what it can be sorted by.
#[derive(Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortBy {
    #[default]
    Artist,
    Album,
    Year,
    Format,
    Songs,
    Size,
    Card,
    Cover,
    /// When the album came into the library (its latest file).
    Added,
}

/// One album in the table.
pub struct AlbumRow {
    pub artist: usize,
    pub album: usize,
    pub id: String,
    pub artist_name: String,
    pub title: String,
    pub year: Option<u16>,
    pub format: String,
    quality: Quality,
    pub songs: usize,
    pub bytes: u64,
    pub card: CardFacts,
    pub cover: bool,
    pub edited: bool,
    /// Every song plays on the card's player as it is.
    pub plays_on_device: bool,
    /// When its latest file came into the library (seconds since 1970; 0: not known).
    pub added: u64,
}

/// A song or an album of the library: where a search left off.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Place {
    Song(usize),
    Album(String),
}

/// Where a cleared search goes back to: what was clicked in it, to the middle; else what was
/// first in view, kept at the top; else nowhere (the scroll stays where it is).
fn return_to(clicked: Option<Place>, in_view: Option<Place>) -> Option<ReturnTo> {
    match (clicked, in_view) {
        (Some(place), _) => Some(ReturnTo { place, centred: true }),
        (None, Some(place)) => Some(ReturnTo { place, centred: false }),
        (None, None) => None,
    }
}

/// Where to scroll once a search is cleared, and how.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ReturnTo {
    pub place: Place,
    /// Clicked while searching: brought to the middle, with what's around it. Only in view at
    /// the top of the results: kept at the top.
    pub centred: bool,
}

impl App {
    /// Once a frame, before the library is drawn. A search just cleared, by any means, takes
    /// the library back to the song or album last clicked while searching, else to the first
    /// result that was in view, with its artist open, rather than to wherever the scroll was.
    pub fn follow_search(&mut self) {
        let searching = !self.filter.trim().is_empty();
        let was = !self.search_was.trim().is_empty();
        if searching && !was {
            self.search_clicked = None;
            self.search_in_view = None;
        }
        if !searching
            && was
            && let Some(to) = return_to(self.search_clicked.take(), self.search_in_view.take())
        {
            if let Some(ai) = self.artist_of(&to.place) {
                self.expanded.insert(crate::library::names::artist_key(&self.index.artists[ai].name));
            }
            self.return_to = Some(to);
        }
        if self.search_was != self.filter {
            self.search_was = self.filter.clone();
        }
    }

    /// The artist a song or album is under.
    pub fn artist_of(&self, place: &Place) -> Option<usize> {
        self.index.artists.iter().position(|a| {
            let ck = &self.index.clusters[a.cluster].key;
            a.albums.iter().any(|al| match place {
                Place::Song(t) => al.tracks.contains(t),
                Place::Album(id) => al.id(ck) == *id,
            })
        })
    }

    /// The id of the album a place is, or is in.
    pub fn album_id_of(&self, place: &Place) -> Option<String> {
        match place {
            Place::Album(id) => Some(id.clone()),
            Place::Song(t) => self.index.artists.iter().find_map(|a| {
                let ck = &self.index.clusters[a.cluster].key;
                a.albums.iter().find(|al| al.tracks.contains(t)).map(|al| al.id(ck))
            }),
        }
    }

    /// Where an album stands with the card.
    pub fn card_facts(&self, ck: &str, artist: &grouping::ArtistNode, al: &AlbumNode) -> CardFacts {
        let cs = &self.card_state;
        let on = al.tracks.iter().any(|i| cs.on_card.contains(i));
        let planned = al.tracks.iter().any(|i| cs.planned.contains(i));
        let changing = al.tracks.iter().any(|i| cs.on_card.contains(i) != cs.planned.contains(i));
        let chosen = self.write().custom.includes(ck, al, &artist.albums);
        let better = chosen && al.edition.as_ref().and_then(|e| e.superseded.as_ref()).is_some_and(|s| s.higher);
        CardFacts { on, changing, better, chosen: chosen || planned }
    }

    /// The album (artist, album) with this id (`AlbumNode::id`).
    pub fn album_by_id(&self, id: &str) -> Option<(usize, usize)> {
        self.index.artists.iter().enumerate().find_map(|(ai, a)| {
            let ck = &self.index.clusters[a.cluster].key;
            a.albums.iter().position(|al| al.id(ck) == id).map(|bi| (ai, bi))
        })
    }

    /// The albums (artist, album) these songs belong to, in library order.
    pub fn albums_of(&self, songs: &BTreeSet<usize>) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for (ai, a) in self.index.artists.iter().enumerate() {
            for (bi, al) in a.albums.iter().enumerate() {
                if al.tracks.iter().any(|t| songs.contains(t)) {
                    out.push((ai, bi));
                }
            }
        }
        out
    }

    /// Whether all these albums go on the active setup's card, every song.
    pub fn all_on_card(&self, albums: &[(usize, usize)]) -> bool {
        albums.iter().all(|&(ai, bi)| matches!(self.songs_chosen(ai, bi), (n, all) if n == all))
    }

    /// How many songs of album `bi` of artist `ai` go on the active setup's card, of how many.
    pub fn songs_chosen(&self, ai: usize, bi: usize) -> (usize, usize) {
        let a = &self.index.artists[ai];
        self.write().custom.songs_chosen(&self.index.clusters[a.cluster].key, &a.albums[bi], &a.albums, &self.tracks)
    }

    /// Send these albums to the card, or take them off if they're all there already (⌘D).
    pub fn toggle_on_card(&mut self, albums: Vec<(usize, usize)>) {
        if albums.is_empty() {
            return;
        }
        let on = !self.all_on_card(&albums);
        self.card_albums(&albums, on);
    }

    /// What the search box looks at in album `bi` of artist `ai`.
    pub fn album_facts(&self, ai: usize, bi: usize) -> AlbumFacts<'_> {
        let a = &self.index.artists[ai];
        let al = &a.albums[bi];
        let ck = &self.index.clusters[a.cluster].key;
        AlbumFacts {
            artist: &a.name,
            album: al.title.as_deref().unwrap_or(""),
            year: al.year,
            tracks: al.tracks.iter().map(|&i| &self.tracks[i]).collect(),
            card: self.card_facts(ck, a, al),
            cover: !self.lacks_cover(al),
            genres: self.album_genres(ai, bi).names.iter().map(|g| crate::library::genres::key(g)).collect(),
        }
    }

    /// The search box, parsed (cheap enough to do every frame).
    pub fn query(&self) -> Query {
        Query::parse(&self.filter)
    }

    /// The albums the query lets through, in the table's order.
    pub fn album_rows(&self, q: &Query) -> Vec<AlbumRow> {
        let mut rows = Vec::new();
        for (ai, a) in self.index.artists.iter().enumerate() {
            let ck = &self.index.clusters[a.cluster].key;
            for (bi, al) in a.albums.iter().enumerate() {
                let facts = self.album_facts(ai, bi);
                if !q.album_matches(&facts) {
                    continue;
                }
                let (format, quality) = describe(&self.tracks, &al.tracks);
                let device = self.player();
                rows.push(AlbumRow {
                    artist: ai,
                    album: bi,
                    id: al.id(ck),
                    artist_name: a.name.clone(),
                    title: al.title.clone().unwrap_or_else(|| "Loose tracks".into()),
                    year: al.year,
                    format,
                    quality,
                    songs: al.tracks.len(),
                    bytes: al.tracks.iter().map(|&i| self.tracks[i].size).sum(),
                    card: facts.card,
                    cover: facts.cover,
                    edited: facts.tracks.iter().any(|t| t.dirty),
                    plays_on_device: facts.tracks.iter().all(|t| device.plays(t)),
                    added: al.tracks.iter().map(|&i| self.tracks[i].added).max().unwrap_or(0),
                });
            }
        }
        let (by, descending) = self.album_sort;
        let key = |r: &AlbumRow| (crate::library::names::artist_key(&r.artist_name), r.year, r.title.to_lowercase());
        rows.sort_by(|x, y| {
            let o = match by {
                SortBy::Artist => std::cmp::Ordering::Equal,
                SortBy::Album => x.title.to_lowercase().cmp(&y.title.to_lowercase()),
                SortBy::Year => x.year.cmp(&y.year),
                SortBy::Format => x.quality.compare(&y.quality).then_with(|| x.format.cmp(&y.format)),
                SortBy::Songs => x.songs.cmp(&y.songs),
                SortBy::Size => x.bytes.cmp(&y.bytes),
                SortBy::Card => (x.card.on, x.card.chosen, x.card.changing).cmp(&(y.card.on, y.card.chosen, y.card.changing)),
                SortBy::Cover => x.cover.cmp(&y.cover),
                SortBy::Added => x.added.cmp(&y.added),
            };
            let o = if by == SortBy::Artist { key(x).cmp(&key(y)) } else { o.then_with(|| key(x).cmp(&key(y))) };
            if descending { o.reverse() } else { o }
        });
        rows
    }

    /// Albums that came into the library in the last `days` days.
    pub fn albums_added_within(&self, days: u64) -> usize {
        let since = crate::card::now().saturating_sub(days * 86_400);
        self.index.artists.iter().flat_map(|a| &a.albums).filter(|al| al.tracks.iter().any(|&i| self.tracks[i].added >= since)).count()
    }

    /// Click a column heading: sort by it, or turn the order around.
    pub fn sort_albums(&mut self, by: SortBy) {
        self.album_sort = match self.album_sort {
            (b, d) if b == by => (by, !d),
            // Numbers read best largest first, and dates latest first.
            _ => (by, matches!(by, SortBy::Songs | SortBy::Size | SortBy::Added)),
        };
    }

    /// The songs of the selected albums, in table order.
    pub fn selected_album_songs(&self, rows: &[AlbumRow]) -> Vec<usize> {
        rows.iter().filter(|r| self.selected_albums.contains(&r.id)).flat_map(|r| self.index.artists[r.artist].albums[r.album].tracks.iter().copied()).collect()
    }

    /// These songs by album: (artist, album, its songs among them), in library order.
    fn songs_by_album(&self, songs: &[usize]) -> Vec<(usize, usize, Vec<usize>)> {
        let set: BTreeSet<usize> = songs.iter().copied().collect();
        self.albums_of(&set)
            .into_iter()
            .map(|(ai, bi)| (ai, bi, self.index.artists[ai].albums[bi].tracks.iter().copied().filter(|t| set.contains(t)).collect()))
            .collect()
    }

    /// Whether all these songs go on the active setup's card.
    pub fn songs_on_card(&self, songs: &[usize]) -> bool {
        let custom = &self.write().custom;
        self.songs_by_album(songs).iter().all(|(ai, bi, these)| {
            let a = &self.index.artists[*ai];
            let ck = &self.index.clusters[a.cluster].key;
            these.iter().all(|&t| custom.song_on(ck, &a.albums[*bi], &a.albums, &self.tracks[t]))
        })
    }

    /// Whether any of these songs is in an album file with a CUE sheet, which goes whole.
    pub fn songs_in_album_files(&self, songs: &[usize]) -> bool {
        songs.iter().any(|&t| self.tracks[t].cue.is_some())
    }

    /// Send these songs to the card, or take them off if they all go already (⌘D on songs).
    pub fn toggle_songs_on_card(&mut self, songs: Vec<usize>) {
        if songs.is_empty() {
            return;
        }
        let on = !self.songs_on_card(&songs);
        self.card_songs(&songs, on);
    }

    /// Put songs on the card, in their albums' folders, or take them off; a song of an album file
    /// with a CUE sheet takes its whole album.
    pub fn card_songs(&mut self, songs: &[usize], on: bool) {
        let what = match songs {
            [t] if self.tracks[*t].cue.is_some() => format!("“{}”", self.tracks[*t].album.clone().unwrap_or_default()),
            [t] => format!("“{}”", self.tracks[*t].display_title()),
            _ => format!("{} songs", songs.len()),
        };
        self.remember_chosen(if on { format!("sending {what} to the card") } else { format!("taking {what} off the card") });
        for (ai, bi, these) in self.songs_by_album(songs) {
            let a = &self.index.artists[ai];
            let ck = self.index.clusters[a.cluster].key.clone();
            self.saved.writes[self.saved.active_write].custom.set_songs(&ck, &a.albums[bi], &a.albums, &self.tracks, &these, on);
        }
        self.chosen_changed();
    }

    /// Put the selected albums on the card, or take them off.
    pub fn card_albums(&mut self, albums: &[(usize, usize)], on: bool) {
        let n = albums.len();
        let what = if n == 1 { "1 album".to_string() } else { format!("{n} albums") };
        self.remember_chosen(if on { format!("sending {what} to the card") } else { format!("taking {what} off the card") });
        for &(ai, bi) in albums {
            let a = &self.index.artists[ai];
            let ck = self.index.clusters[a.cluster].key.clone();
            self.saved.writes[self.saved.active_write].custom.set_album(&ck, &a.albums[bi], &self.tracks, on);
        }
        self.chosen_changed();
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;

    #[test]
    fn a_cleared_search_goes_back_to_the_last_click_else_to_what_was_in_view() {
        let (song, album) = (Place::Song(7), Place::Album("a/b".into()));
        assert_eq!(return_to(Some(song.clone()), Some(album.clone())), Some(ReturnTo { place: song, centred: true }), "a click wins, brought to the middle");
        assert_eq!(return_to(None, Some(album.clone())), Some(ReturnTo { place: album, centred: false }), "else the first result in view, at the top");
        assert_eq!(return_to(None, None), None, "nothing seen: the scroll stays");
    }
}
