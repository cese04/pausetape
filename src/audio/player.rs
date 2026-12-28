//! Playback on a dedicated thread (the OS audio stream isn't `Send`); the UI talks to it with
//! commands and reads a shared `Status`. The thread owns the play queue, so songs follow one
//! another even when the window isn't being drawn.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Sender, unbounded};
use rodio::Source;

use super::decode::{Span, open_span};

enum Cmd {
    Queue(Vec<Item>, usize),
    /// The queue edited while it plays: its new entries, and where each old position went
    /// (`None`: before every entry kept). What's playing goes on; only its position changes.
    Edit(Vec<Item>, Vec<Option<usize>>),
    Jump(usize),
    Toggle,
    Seek(Duration),
    Volume(f32),
    /// Play through this output (its id, from `outputs`), or the system's default.
    Output(Option<String>),
    Repeat(Repeat),
    Stop,
}

/// What happens when a song ends: the next (and silence after the last), the next and the first
/// again after the last, or the same song again.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    /// Off, all, one, off: the order a click goes through.
    pub fn next(self) -> Repeat {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

/// The queue positions to try, in order, for playing from `from` in a queue `len` long: to the
/// end, then (`wrap`, repeating all) from the start up to where it began. Each once, so a queue
/// where nothing plays ends.
fn tries(from: usize, len: usize, wrap: bool) -> impl Iterator<Item = usize> {
    let from = from.min(len);
    (from..len).chain(0..if wrap { from } else { 0 })
}

/// One entry of the play queue: a file, or a song's part of an album file. `None` for an entry
/// nothing here can decode; playback steps over it.
pub type Item = Option<(PathBuf, Option<Span>)>;

#[derive(Clone, Default)]
pub struct Status {
    pub path: Option<PathBuf>,
    /// Position in the queue of what's playing (or last played).
    pub index: Option<usize>,
    pub pos: Duration,
    pub len: Option<Duration>,
    pub paused: bool,
    pub error: Option<String>,
    /// Set while ffmpeg converts a file the built-in decoder can't read.
    pub converting: bool,
    /// Entries stepped over since the UI last asked (`take_skipped`).
    pub skipped: usize,
    /// Why the last of them failed to open, when it was tried.
    pub skip_reason: Option<String>,
    /// The output chosen isn't there (unplugged, switched off): playing through the system's
    /// default until it's back.
    pub stand_in: bool,
}

const NO_OUTPUT: &str = "no audio output";

pub struct Audio {
    tx: Sender<Cmd>,
    status: Arc<Mutex<Status>>,
}

/// The playback thread's own state. It owns the queue and moves on to the next song itself, so
/// playback continues while the window isn't drawing (hidden behind other windows, minimised).
struct Queue {
    items: Vec<Item>,
    /// A song is loaded and hasn't reported its end yet.
    live: bool,
    repeat: Repeat,
}

impl Queue {
    /// Play the first entry from `from` that opens; report where the queue stands.
    fn start(&mut self, from: usize, player: &rodio::Player, shared: &Mutex<Status>, wake: &impl Fn()) {
        player.clear();
        self.live = false;
        let mut skipped = 0;
        for i in tries(from, self.items.len(), self.repeat == Repeat::All) {
            let Some((path, span)) = self.items[i].clone() else {
                skipped += 1;
                continue;
            };
            let decoded = open_span(&path, span, || {
                let mut st = shared.lock().unwrap();
                (st.converting, st.path, st.index) = (true, Some(path.clone()), Some(i));
                wake();
            });
            let mut st = shared.lock().unwrap();
            match decoded {
                Ok(src) => {
                    let (total, skip_reason, stand_in) = (st.skipped + skipped, st.skip_reason.take(), st.stand_in);
                    *st = Status { len: src.total_duration(), path: Some(path), index: Some(i), skipped: total, skip_reason, stand_in, ..Default::default() };
                    // Decoded ahead on a thread of its own: a busy disk mustn't reach the speakers.
                    player.append(super::prefetch::Prefetch::new(src));
                    player.play();
                    self.live = true;
                    wake();
                    return;
                }
                Err(e) => {
                    // Note it and carry on with the next song.
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    st.skip_reason = Some(format!("{name}: {e}"));
                    st.error = Some(format!("{}: {e}", path.display()));
                    skipped += 1;
                }
            }
        }
        // Nothing left to play: the queue is done.
        let mut st = shared.lock().unwrap();
        let (error, index, total, skip_reason, stand_in) = (st.error.take(), st.index, st.skipped + skipped, st.skip_reason.take(), st.stand_in);
        *st = Status { error, index, skipped: total, skip_reason, stand_in, ..Default::default() };
        wake();
    }
}

/// The audio output and its player. On the system's default output, the stream follows it by
/// itself where it changes (headphones plugged in) on macOS, Windows and PipeWire; when it fails
/// for good (a USB DAC or Bluetooth headphones gone with nothing taking over, or the output
/// chosen unplugged), `lost` is set and the playback thread opens an output afresh.
struct Output {
    _sink: rodio::MixerDeviceSink,
    player: rodio::Player,
}

/// How often to try again while there's no output, or to look for the chosen one while
/// another stands in for it.
const RETRY: Duration = Duration::from_secs(2);

/// The outputs there are to play through: (id to keep, name to show), as the system lists them.
pub fn outputs() -> Vec<(String, String)> {
    use rodio::cpal::traits::{DeviceTrait, HostTrait};
    let Ok(devices) = rodio::cpal::default_host().output_devices() else { return Vec::new() };
    devices
        .filter_map(|d| {
            let id = d.id().ok()?.to_string();
            let name = d.description().map(|n| n.name().to_string()).unwrap_or_else(|_| d.to_string());
            Some((id, name))
        })
        .collect()
}

/// The output with this id, if it's there.
fn find_output(id: &str) -> Option<rodio::Device> {
    use rodio::cpal::traits::HostTrait;
    let id: rodio::cpal::DeviceId = id.parse().ok()?;
    rodio::cpal::host_from_id(id.host()).ok()?.device_by_id(&id)
}

/// Open `device`, or the system's default output (which the stream then follows by itself).
fn open_output(device: Option<rodio::Device>, lost: &Arc<AtomicBool>, volume: f32) -> Result<Output, String> {
    let flag = lost.clone();
    let builder = match device {
        Some(d) => rodio::DeviceSinkBuilder::from_device(d),
        None => rodio::DeviceSinkBuilder::from_default_device(),
    };
    let mut sink = builder
        .map_err(|e| e.to_string())?
        .with_error_callback(move |e: rodio::CpalError| {
            use rodio::CpalErrorKind as K;
            // Rerouted to the new default, or a glitch: playback goes on as it is.
            if !matches!(e.kind(), K::DeviceChanged | K::Xrun | K::RealtimeDenied) {
                flag.store(true, Ordering::Relaxed);
            }
        })
        .open_sink_or_fallback()
        .map_err(|e| e.to_string())?;
    // Quiet on closing: the library would otherwise print a notice to the terminal (R19).
    sink.log_on_drop(false);
    let player = rodio::Player::connect_new(sink.mixer());
    player.set_volume(volume);
    lost.store(false, Ordering::Relaxed);
    Ok(Output { _sink: sink, player })
}

/// Open the output chosen, or the default when it isn't there (or won't open); and whether the
/// default is standing in for it.
fn open_chosen(want: Option<&str>, lost: &Arc<AtomicBool>, volume: f32) -> Result<(Output, bool), String> {
    if let Some(d) = want.and_then(find_output)
        && let Ok(o) = open_output(Some(d), lost, volume)
    {
        return Ok((o, false));
    }
    open_output(None, lost, volume).map(|o| (o, want.is_some()))
}

/// Where playback stands on an output about to be let go of: (queue position, where, paused).
fn standing(o: &Output, queue: &mut Queue, shared: &Mutex<Status>) -> Option<(usize, Duration, bool)> {
    let index = shared.lock().unwrap().index;
    let here = index.filter(|_| queue.live).map(|i| (i, o.player.get_pos(), o.player.is_paused()));
    queue.live = false;
    here
}

/// Carry on, on a newly opened output, from where playback stood.
fn pick_up(o: &Output, from: Option<(usize, Duration, bool)>, queue: &mut Queue, shared: &Mutex<Status>, wake: &impl Fn()) {
    let Some((i, pos, paused)) = from else { return };
    queue.start(i, &o.player, shared, wake);
    let _ = o.player.try_seek(pos);
    if paused {
        o.player.pause();
    }
}

impl Audio {
    /// Start the playback thread, playing through `output` (an id from `outputs`) or the
    /// system's default output.
    pub fn spawn(output: Option<String>, wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = unbounded::<Cmd>();
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = status.clone();
        thread::spawn(move || {
            let lost = Arc::new(AtomicBool::new(false));
            let mut volume = 1.0;
            let mut want = output;
            let mut out: Option<Output> = None;
            // The default is playing in place of the output chosen.
            let mut stand_in = false;
            let mut tried: Option<Instant> = None;
            // What was playing when the output went: (queue position, where, paused).
            let mut resume: Option<(usize, Duration, bool)> = None;
            let mut queue = Queue { items: Vec::new(), live: false, repeat: Repeat::Off };
            loop {
                if lost.load(Ordering::Relaxed)
                    && let Some(o) = out.take()
                {
                    resume = standing(&o, &mut queue, &shared);
                    // Dropped before opening the next, so the old device is let go of first.
                    drop(o);
                }
                let due = tried.is_none_or(|t| t.elapsed() >= RETRY);
                if out.is_none() && due {
                    tried = Some(Instant::now());
                    match open_chosen(want.as_deref(), &lost, volume) {
                        Ok((o, standing_in)) => {
                            pick_up(&o, resume.take(), &mut queue, &shared, &wake);
                            stand_in = standing_in;
                            let mut st = shared.lock().unwrap();
                            if st.error.as_deref().is_some_and(|e| e.starts_with(NO_OUTPUT)) {
                                st.error = None;
                            }
                            st.stand_in = stand_in;
                            drop(st);
                            out = Some(o);
                            wake();
                        }
                        Err(e) => {
                            let mut st = shared.lock().unwrap();
                            if st.error.is_none() {
                                st.error = Some(format!("{NO_OUTPUT}: {e}"));
                                wake();
                            }
                        }
                    }
                } else if stand_in && due {
                    // The output chosen is back: open it before letting the stand-in go, so a
                    // device that's there but won't open leaves playback as it is.
                    tried = Some(Instant::now());
                    if let Some(d) = want.as_deref().and_then(find_output)
                        && let Ok(o) = open_output(Some(d), &lost, volume)
                        && let Some(old) = out.take()
                    {
                        let from = standing(&old, &mut queue, &shared);
                        drop(old);
                        pick_up(&o, from, &mut queue, &shared, &wake);
                        stand_in = false;
                        shared.lock().unwrap().stand_in = false;
                        out = Some(o);
                        wake();
                    }
                }
                let cmd = rx.recv_timeout(Duration::from_millis(100));
                if let Err(crossbeam_channel::RecvTimeoutError::Disconnected) = cmd {
                    return;
                }
                let Some(o) = &out else {
                    // No output: keep what was asked for, to play once there is one.
                    match cmd {
                        Ok(Cmd::Queue(items, from)) => (queue.items, resume) = (items, Some((from, Duration::ZERO, false))),
                        Ok(Cmd::Edit(items, moved)) => {
                            queue.items = items;
                            resume = resume.and_then(|(i, pos, paused)| moved.get(i).copied().flatten().map(|i| (i, pos, paused)));
                        }
                        Ok(Cmd::Jump(i)) => resume = Some((i, Duration::ZERO, false)),
                        Ok(Cmd::Volume(v)) => volume = v,
                        Ok(Cmd::Output(o)) => (want, tried) = (o, None),
                        Ok(Cmd::Repeat(r)) => queue.repeat = r,
                        Ok(Cmd::Stop) => resume = None,
                        _ => {}
                    }
                    continue;
                };
                let player = &o.player;
                match cmd {
                    Ok(Cmd::Queue(items, from)) => {
                        queue.items = items;
                        queue.start(from, player, &shared, &wake);
                    }
                    Ok(Cmd::Edit(items, moved)) => {
                        queue.items = items;
                        let mut st = shared.lock().unwrap();
                        st.index = st.index.and_then(|i| moved.get(i).copied().flatten());
                    }
                    Ok(Cmd::Jump(i)) => queue.start(i, player, &shared, &wake),
                    Ok(Cmd::Toggle) => {
                        if player.is_paused() { player.play() } else { player.pause() }
                    }
                    Ok(Cmd::Seek(to)) => {
                        let _ = player.try_seek(to);
                    }
                    Ok(Cmd::Volume(v)) => {
                        volume = v;
                        player.set_volume(v);
                    }
                    Ok(Cmd::Output(o)) => {
                        // Let go of this output and open that one at once, carrying on from here.
                        (want, tried) = (o, None);
                        lost.store(true, Ordering::Relaxed);
                    }
                    Ok(Cmd::Repeat(r)) => queue.repeat = r,
                    Ok(Cmd::Stop) => {
                        player.clear();
                        queue.live = false;
                        let index = shared.lock().unwrap().index;
                        *shared.lock().unwrap() = Status { index, stand_in, ..Default::default() };
                    }
                    Err(_) => {}
                }
                {
                    let mut st = shared.lock().unwrap();
                    st.paused = player.is_paused();
                    st.pos = player.get_pos();
                }
                // A failed output stops taking samples without emptying: only a real end moves on.
                if queue.live && player.empty() && !lost.load(Ordering::Relaxed) {
                    let at = shared.lock().unwrap().index;
                    let next = if queue.repeat == Repeat::One { at.unwrap_or(0) } else { at.map_or(0, |i| i + 1) };
                    queue.start(next, player, &shared, &wake);
                }
            }
        });
        Audio { tx, status }
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    /// How many queue entries were stepped over (undecodable, or failed to open) since last
    /// asked, and why the last one that was tried failed.
    pub fn take_skipped(&self) -> (usize, Option<String>) {
        let mut st = self.status.lock().unwrap();
        (std::mem::take(&mut st.skipped), st.skip_reason.take())
    }

    /// Play `items` from position `from`, then the rest in order, without the UI's help.
    pub fn play_queue(&self, items: Vec<Item>, from: usize) {
        let _ = self.tx.send(Cmd::Queue(items, from));
    }

    /// Change the queue without stopping what plays: `moved[old]` is where each old entry went
    /// (for one taken out, where the entry before it went: playback goes on after that).
    pub fn edit_queue(&self, items: Vec<Item>, moved: Vec<Option<usize>>) {
        let _ = self.tx.send(Cmd::Edit(items, moved));
    }

    /// Play the queue from position `i` (stepping over entries that can't play).
    pub fn jump(&self, i: usize) {
        let _ = self.tx.send(Cmd::Jump(i));
    }
    pub fn toggle(&self) {
        let _ = self.tx.send(Cmd::Toggle);
    }
    pub fn seek(&self, to: Duration) {
        let _ = self.tx.send(Cmd::Seek(to));
    }
    pub fn volume(&self, v: f32) {
        let _ = self.tx.send(Cmd::Volume(v));
    }
    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }
    /// What happens when a song ends: see `Repeat`.
    pub fn repeat(&self, r: Repeat) {
        let _ = self.tx.send(Cmd::Repeat(r));
    }
    /// Play through this output (an id from `outputs`), or the system's default; what's
    /// playing carries on from where it is.
    pub fn output(&self, id: Option<String>) {
        let _ = self.tx.send(Cmd::Output(id));
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    #[test]
    fn repeating_all_goes_round_once() {
        let v = |from, len, wrap| super::tries(from, len, wrap).collect::<Vec<_>>();
        assert_eq!(v(2, 4, false), [2, 3]);
        assert_eq!(v(2, 4, true), [2, 3, 0, 1], "on from the start, up to where it began");
        assert_eq!(v(4, 4, false), Vec::<usize>::new(), "past the end: nothing");
        assert_eq!(v(4, 4, true), [0, 1, 2, 3], "past the end, repeating: from the start");
        assert_eq!(v(0, 0, true), Vec::<usize>::new());
    }

    /// `PAUSETAPE_PLAY=<song> cargo test -- --ignored switching_output --nocapture` (plays sound)
    /// Plays a song, moves it to each output there is and back to the default, and checks it
    /// carries on from where it was each time rather than starting over.
    #[test]
    #[ignore]
    fn switching_output_carries_on() {
        let Some(song) = std::env::var_os("PAUSETAPE_PLAY").map(std::path::PathBuf::from) else { return };
        let outputs = super::outputs();
        println!("outputs: {outputs:?}");
        let audio = super::Audio::spawn(None, || {});
        audio.volume(0.05);
        audio.play_queue(vec![Some((song, None))], 0);
        std::thread::sleep(Duration::from_secs(2));
        let mut was = audio.status().pos;
        for id in outputs.iter().map(|(id, _)| Some(id.clone())).chain([None]) {
            audio.output(id.clone());
            std::thread::sleep(Duration::from_millis(1500));
            let st = audio.status();
            println!("{id:?}: at {:?} (was {was:?}), stand-in {}, error {:?}", st.pos, st.stand_in, st.error);
            assert!(st.pos > was, "carried on from where it was");
            assert!(!st.stand_in, "a listed output opens");
            was = st.pos;
        }
        audio.output(Some("coreaudio:no-such-output".into()));
        std::thread::sleep(Duration::from_millis(1500));
        assert!(audio.status().stand_in, "an output that isn't there leaves the default standing in");
    }

    /// `PAUSETAPE_PLAY=<song> cargo test -- --ignored repeating --nocapture` (plays sound)
    /// Two one-second parts of a song: repeating all goes back to the first after the second,
    /// repeating one plays the same part again.
    #[test]
    #[ignore]
    fn repeating_all_and_one() {
        let Some(song) = std::env::var_os("PAUSETAPE_PLAY").map(std::path::PathBuf::from) else { return };
        let audio = super::Audio::spawn(None, || {});
        audio.volume(0.05);
        let part = |a: u64| Some((song.clone(), Some((Duration::from_secs(a), Some(Duration::from_secs(a + 1))))));
        let watch = |secs: u64| {
            let (t, mut seen) = (Instant::now(), Vec::new());
            while t.elapsed() < Duration::from_secs(secs) {
                let st = audio.status();
                // Each start of a part: its index, when the position is back near the start.
                if st.path.is_some() && st.pos < Duration::from_millis(150) && seen.last() != Some(&st.index) {
                    seen.push(st.index);
                }
                if st.pos > Duration::from_millis(300) && seen.last().is_some() {
                    seen.push(None);
                }
                seen.dedup();
                std::thread::sleep(Duration::from_millis(20));
            }
            seen.into_iter().flatten().collect::<Vec<_>>()
        };
        audio.repeat(super::Repeat::All);
        audio.play_queue(vec![part(30), part(60)], 0);
        let all = watch(5);
        println!("all: {all:?}");
        assert!(all.starts_with(&[0, 1, 0]), "round again after the last");
        audio.repeat(super::Repeat::One);
        audio.play_queue(vec![part(30), part(60)], 1);
        // What the status said before the new queue reached the thread doesn't count.
        let one: Vec<usize> = watch(4).into_iter().skip_while(|&i| i != 1).collect();
        println!("one: {one:?}");
        assert!(one.len() >= 3 && one.iter().all(|&i| i == 1), "the same part again and again");
    }

    /// `PAUSETAPE_PLAY=<song> cargo test -- --ignored queue_advances --nocapture` (plays sound)
    /// Queues two one-second parts of a song, plus an entry that can't play, and checks the
    /// audio thread moves through them with no UI asking it to.
    #[test]
    #[ignore]
    fn queue_advances_without_ui() {
        let Some(song) = std::env::var_os("PAUSETAPE_PLAY").map(std::path::PathBuf::from) else { return };
        let audio = super::Audio::spawn(None, || {});
        let part = |a: u64, b: u64| Some((song.clone(), Some((Duration::from_secs(a), Some(Duration::from_secs(b))))));
        audio.play_queue(vec![part(30, 31), None, part(60, 61)], 0);
        let t = Instant::now();
        let mut seen = Vec::new();
        while t.elapsed() < Duration::from_secs(6) {
            let st = audio.status();
            if seen.last() != Some(&(st.index, st.path.is_some())) {
                seen.push((st.index, st.path.is_some()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        println!("{seen:?}, skipped {:?}", audio.take_skipped());
        assert!(seen.contains(&(Some(0), true)) && seen.contains(&(Some(2), true)), "played 0, stepped over 1, played 2");
        assert_eq!(seen.last(), Some(&(Some(2), false)), "then stopped at the end of the queue");
    }
}
