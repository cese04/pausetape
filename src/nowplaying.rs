//! The system's media controls: the keyboard's media keys and headphones' buttons, and what's
//! playing where the system shows it (Now Playing in macOS's Control Centre and menu bar, the
//! media overlay of Windows, an MPRIS player on Linux desktops).
//!
//! Both work while the window isn't drawn (minimised, hidden), when the app's own frame doesn't
//! run: the keys go straight to the playback thread, and a thread of its own here follows that
//! thread to say which song is on, with its cover, and whether it plays.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};

use crate::audio::{Remote, Status};

/// A song of the queue, as the system shows it.
#[derive(Clone, PartialEq)]
pub struct Song {
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Duration,
    /// The file, to tell it's still this song the queue's place points at, and to take the
    /// cover from.
    pub path: PathBuf,
    /// A cover waiting to be embedded in it, shown in its place.
    pub cover: Option<PathBuf>,
}

/// The media controls, kept for as long as this is.
pub struct NowPlaying {
    /// The queue's songs, by place, for the thread that says which is on.
    queue: Arc<Mutex<Vec<Song>>>,
}

/// How often the playback thread is looked at.
const LOOK: Duration = Duration::from_millis(250);
/// How far the media keys' "seek" goes when the system doesn't say (as ← and → do).
const SEEK: Duration = Duration::from_secs(10);

impl NowPlaying {
    /// Take the system's media controls for `window`, sending what they ask to the playback
    /// thread. `None` if the system has none to give.
    pub fn start(window: &impl raw_window_handle::HasWindowHandle, remote: Remote, ctx: egui::Context) -> Option<NowPlaying> {
        Self::start_with(hwnd(window), remote, ctx)
    }

    fn start_with(hwnd: Option<*mut std::ffi::c_void>, remote: Remote, ctx: egui::Context) -> Option<NowPlaying> {
        // Windows ties the controls to a window, and souvlaki can't do without one.
        if cfg!(windows) && hwnd.is_none() {
            return None;
        }
        let config = PlatformConfig { display_name: crate::APP_NAME, dbus_name: "pausetape", hwnd };
        let mut controls = MediaControls::new(config).ok()?;
        let keys = remote.clone();
        controls.attach(move |e| asked(e, &keys, &ctx)).ok()?;
        let queue = Arc::new(Mutex::new(Vec::new()));
        let songs = queue.clone();
        thread::Builder::new().name("now playing".into()).spawn(move || follow(controls, remote, songs)).ok()?;
        Some(NowPlaying { queue })
    }

    /// The queue changed: its songs, in the order it plays them.
    pub fn set_queue(&self, songs: Vec<Song>) {
        *self.queue.lock().unwrap() = songs;
    }
}

/// The window's handle on Windows (`None` elsewhere, where none is needed).
fn hwnd(window: &impl raw_window_handle::HasWindowHandle) -> Option<*mut std::ffi::c_void> {
    match window.window_handle().ok()?.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(h) => Some(h.hwnd.get() as *mut std::ffi::c_void),
        _ => None,
    }
}

/// What a media key, a headphone button or the system's controls asked for.
fn asked(e: MediaControlEvent, audio: &Remote, ctx: &egui::Context) {
    use MediaControlEvent as E;
    match e {
        E::Play => audio.play(),
        E::Pause => audio.pause(),
        E::Toggle => audio.toggle(),
        E::Next => audio.next(),
        E::Previous => audio.previous(),
        E::Stop => audio.stop(),
        E::Seek(d) => audio.seek_by(d == SeekDirection::Forward, SEEK),
        E::SeekBy(d, by) => audio.seek_by(d == SeekDirection::Forward, by),
        E::SetPosition(MediaPosition(to)) => audio.seek(to),
        E::Raise => {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        E::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        // The volume stays the app's own (its slider); nothing here opens files.
        _ => {}
    }
    ctx.request_repaint();
}

/// What the system was last told: the song (its place and file), and how it played.
#[derive(Default)]
struct Told {
    song: Option<(usize, PathBuf)>,
    /// (playing, stopped)
    state: Option<(bool, bool)>,
    /// Where it was then, and when, to tell a seek from playing on.
    at: Option<(Duration, Instant)>,
    /// The cover file shown, written by `cover_file`.
    cover: Option<PathBuf>,
}

/// Follow the playback thread and tell the system what's on, until `NowPlaying` is dropped
/// (then the controls go with this thread).
fn follow(mut controls: MediaControls, audio: Remote, queue: Arc<Mutex<Vec<Song>>>) {
    let mut told = Told::default();
    while Arc::strong_count(&queue) > 1 {
        thread::sleep(LOOK);
        let st = audio.status();
        let song = st.index.zip(st.path.clone()).and_then(|(i, path)| queue.lock().unwrap().get(i).filter(|s| s.path == path).cloned().map(|s| (i, s)));
        let now = song.as_ref().map(|(i, s)| (*i, s.path.clone()));
        let changed = now.is_some() && now != told.song;
        if changed && let Some((_, s)) = &song {
            let cover = cover_file(s);
            let url = cover.as_ref().map(|f| file_url(f));
            let duration = st.len.filter(|d| !d.is_zero()).unwrap_or(s.duration);
            let meta = MediaMetadata { title: Some(&s.title), artist: s.artist.as_deref(), album: s.album.as_deref(), cover_url: url.as_deref(), duration: Some(duration) };
            let _ = controls.set_metadata(meta);
            forget_cover(told.cover.take(), cover.as_ref());
            told.cover = cover;
            told.song = now;
        }
        let state = (st.path.is_some() && !st.paused, st.path.is_none());
        if changed || told.state != Some(state) || seeked(&told, &st) {
            let progress = Some(MediaPosition(st.pos));
            let playback = match state {
                (_, true) => MediaPlayback::Stopped,
                (true, _) => MediaPlayback::Playing { progress },
                (false, _) => MediaPlayback::Paused { progress },
            };
            let _ = controls.set_playback(playback);
            told.state = Some(state);
            told.at = Some((st.pos, Instant::now()));
        }
    }
    forget_cover(told.cover.take(), None);
}

/// Whether the song is somewhere other than where playing on since the last word would have
/// taken it (a seek, here or from the system): the system is told the new place.
fn seeked(told: &Told, st: &Status) -> bool {
    let Some((pos, when)) = told.at else { return false };
    let playing = told.state.is_some_and(|(playing, _)| playing);
    let expected = if playing { pos + when.elapsed() } else { pos };
    st.pos.abs_diff(expected) > Duration::from_millis(1500)
}

/// The folder the covers shown go in, for the system to read them from.
fn cover_folder() -> PathBuf {
    std::env::temp_dir().join("pausetape-now-playing")
}

/// The song's cover as a JPEG file the system can read (a cover waiting to be embedded, else
/// the song's own, else the image beside it), named by what's in it, so an album's songs share
/// one file and a cover that changes gets a new one.
fn cover_file(s: &Song) -> Option<PathBuf> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let jpeg = match &s.cover {
        Some(f) => crate::library::cover::for_embedding(f).ok(),
        None => crate::library::cover::cover_for_embedding(&s.path),
    }?;
    let mut h = DefaultHasher::new();
    jpeg.hash(&mut h);
    let folder = cover_folder();
    let file = folder.join(format!("{:016x}.jpg", h.finish()));
    if !file.exists() {
        std::fs::create_dir_all(&folder).ok()?;
        std::fs::write(&file, jpeg).ok()?;
    }
    Some(file)
}

/// Remove a cover file shown before, unless it's the one shown now.
fn forget_cover(old: Option<PathBuf>, now: Option<&PathBuf>) {
    if let Some(old) = old.filter(|o| Some(o) != now) {
        let _ = std::fs::remove_file(old);
    }
}

/// `file://` and the path, as souvlaki takes it on each system: on Windows the path as it is
/// (it opens the file itself); elsewhere a URL, so spaces are escaped.
fn file_url(f: &std::path::Path) -> String {
    let path = f.display().to_string();
    if cfg!(windows) { format!("file://{path}") } else { format!("file://{}", path.replace('%', "%25").replace(' ', "%20")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seek_is_told_from_playing_on() {
        let st = |pos: u64| Status { pos: Duration::from_secs(pos), path: Some("a.flac".into()), ..Default::default() };
        let told = |playing: bool| Told { state: Some((playing, false)), at: Some((Duration::from_secs(10), Instant::now())), ..Default::default() };
        assert!(!seeked(&told(true), &st(10)), "playing on from where it was told");
        assert!(seeked(&told(true), &st(40)), "jumped ahead");
        assert!(seeked(&told(false), &st(2)), "moved back while paused");
        assert!(!seeked(&Told::default(), &st(40)), "nothing told yet");
    }

    /// `PAUSETAPE_PLAY=<song> cargo test -- --ignored media_keys --nocapture` (plays sound;
    /// macOS). Media keys move the playback thread, and the system is told the song that's on.
    #[test]
    #[ignore]
    #[cfg(target_os = "macos")]
    fn media_keys_move_playback_and_the_system_hears_of_it() {
        let Some(song) = std::env::var_os("PAUSETAPE_PLAY").map(PathBuf::from) else { return };
        let audio = crate::audio::Audio::spawn(None, crate::audio::Rate::Output, || {});
        audio.volume(0.05);
        let ctx = egui::Context::default();
        let np = NowPlaying::start_with(None, audio.remote(), ctx.clone()).expect("media controls");
        let part = |a: u64| Some((song.clone(), Some((Duration::from_secs(a), Some(Duration::from_secs(a + 20))))));
        let songs = ["First part", "Second part"].map(|title| Song { title: title.into(), artist: Some("Tester".into()), album: Some("Album".into()), duration: Duration::from_secs(20), path: song.clone(), cover: None });
        np.set_queue(songs.to_vec());
        audio.play_queue(vec![part(30), part(60)], 0);
        let wait = || thread::sleep(Duration::from_millis(900));
        wait();
        let info = now_playing_info();
        println!("first: {info}");
        assert!(info.contains("First part") && info.contains("Tester"), "the system was told the song");
        let remote = audio.remote();
        asked(MediaControlEvent::Next, &remote, &ctx);
        wait();
        assert_eq!(audio.status().index, Some(1), "Next moved on");
        assert!(now_playing_info().contains("Second part"), "and the system heard");
        asked(MediaControlEvent::Toggle, &remote, &ctx);
        wait();
        assert!(audio.status().paused, "Toggle paused");
        asked(MediaControlEvent::Play, &remote, &ctx);
        wait();
        let at = audio.status().pos;
        asked(MediaControlEvent::SeekBy(SeekDirection::Forward, Duration::from_secs(5)), &remote, &ctx);
        wait();
        assert!(audio.status().pos >= at + Duration::from_secs(5), "SeekBy went forward");
        asked(MediaControlEvent::Previous, &remote, &ctx);
        wait();
        assert_eq!(audio.status().index, Some(1), "Previous past the first seconds starts the song again");
        assert!(audio.status().pos < Duration::from_secs(3));
        asked(MediaControlEvent::Previous, &remote, &ctx);
        wait();
        assert_eq!(audio.status().index, Some(0), "and near its start goes to the one before");
        println!("last: {}", now_playing_info());
    }

    /// `[[MPNowPlayingInfoCenter defaultCenter] nowPlayingInfo] description]`, through the
    /// Objective-C runtime souvlaki already links.
    #[cfg(target_os = "macos")]
    fn now_playing_info() -> String {
        use std::ffi::{CStr, c_char, c_void};
        unsafe extern "C" {
            fn objc_getClass(name: *const c_char) -> *mut c_void;
            fn sel_registerName(name: *const c_char) -> *mut c_void;
            fn objc_msgSend();
        }
        type Send = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
        // SAFETY: each message is sent to an object of a class that answers it (a class
        // object, the shared centre, a dictionary checked for null, an NSString), with no
        // arguments, and returns an object pointer or a C string, as `Send` says; the string is
        // read before the autorelease pool it lives in can go.
        unsafe {
            let send: Send = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let sel = |n: &CStr| sel_registerName(n.as_ptr());
            let center = send(objc_getClass(c"MPNowPlayingInfoCenter".as_ptr()), sel(c"defaultCenter"));
            let info = send(center, sel(c"nowPlayingInfo"));
            if info.is_null() {
                return String::new();
            }
            let text = send(send(info, sel(c"description")), sel(c"UTF8String")) as *const c_char;
            CStr::from_ptr(text).to_string_lossy().into_owned()
        }
    }

    #[test]
    fn cover_urls_suit_each_system() {
        let url = file_url(std::path::Path::new("/tmp/a b/c%d.jpg"));
        if cfg!(windows) {
            assert_eq!(url, "file:///tmp/a b/c%d.jpg");
        } else {
            assert_eq!(url, "file:///tmp/a%20b/c%25d.jpg");
        }
    }
}
