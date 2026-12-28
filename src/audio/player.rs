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
    /// The sample rate to open outputs at.
    Rate(Rate),
    Stop,
}

/// The sample rate the output plays at. Songs at another rate are converted to it on the way.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Rate {
    /// The output's own (as set in the system).
    #[default]
    Output,
    /// Each song's own: the output is opened afresh at it when a song at another rate begins.
    Song,
    /// This one, in Hz.
    Fixed(u32),
}

impl Rate {
    /// The rate to ask the output for, `song` being the rate of the song playing (if known).
    fn wanted(self, song: Option<u32>) -> Option<u32> {
        match self {
            Rate::Output => None,
            Rate::Song => song,
            Rate::Fixed(r) => Some(r),
        }
    }
}

/// The rates offered, of those an output takes: CD's and video's, and their doubles and
/// quadruples.
const RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];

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
    /// The rate the output plays at, in Hz, once one is open.
    pub rate: Option<u32>,
    /// The rate of the song playing, in Hz.
    pub song_rate: Option<u32>,
}

impl Status {
    /// A fresh status for the queue at `index`, keeping what belongs to the output rather than
    /// the song.
    fn fresh(&self, index: Option<usize>) -> Status {
        Status { index, stand_in: self.stand_in, rate: self.rate, ..Default::default() }
    }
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
}

impl Queue {
    /// Play the first entry from `from` that opens; report where the queue stands.
    fn start(&mut self, from: usize, player: &rodio::Player, shared: &Mutex<Status>, wake: &impl Fn()) {
        player.clear();
        self.live = false;
        let mut skipped = 0;
        for i in from..self.items.len() {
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
                    let (total, skip_reason) = (st.skipped + skipped, st.skip_reason.take());
                    *st = Status { len: src.total_duration(), path: Some(path), skipped: total, skip_reason, song_rate: Some(src.sample_rate().get()), ..st.fresh(Some(i)) };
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
        let (error, total, skip_reason) = (st.error.take(), st.skipped + skipped, st.skip_reason.take());
        *st = Status { error, skipped: total, skip_reason, ..st.fresh(st.index) };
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
    /// The rate it plays at, in Hz.
    rate: u32,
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

/// Open `device`, or the system's default output (which the stream then follows by itself), at
/// `rate` (in Hz) or the output's own. An output that won't play at that rate opens at one it
/// will (`Output::rate` says which).
fn open_output(device: Option<rodio::Device>, lost: &Arc<AtomicBool>, volume: f32, rate: Option<u32>) -> Result<Output, String> {
    use rodio::cpal::BufferSize;
    let device = match device {
        Some(d) => d,
        None => rodio::cpal::traits::HostTrait::default_output_device(&rodio::cpal::default_host()).ok_or("no output device")?,
    };
    let mut sink = match rate.and_then(std::num::NonZero::new) {
        None => open_sink(&device, lost, None)?,
        Some(r) => {
            // About 50 ms of sound held ahead, as rodio sizes it for the output's own rate (a
            // buffer sized for 48 kHz would run dry four times as fast at 192); where the output
            // won't take that, its own buffer, before settling for another rate.
            let frames = r.get() / 20;
            let (up, down) = (frames.next_power_of_two(), frames.next_power_of_two() / 2);
            let sized = if frames - down <= up - frames { down } else { up };
            let first = open_sink(&device, lost, Some((r, BufferSize::Fixed(sized))))?;
            if first.config().sample_rate() == r {
                first
            } else {
                drop(first);
                open_sink(&device, lost, Some((r, BufferSize::Default)))?
            }
        }
    };
    // Quiet on closing: the library would otherwise print a notice to the terminal (R19).
    sink.log_on_drop(false);
    let player = rodio::Player::connect_new(sink.mixer());
    player.set_volume(volume);
    lost.store(false, Ordering::Relaxed);
    let rate = sink.config().sample_rate().get();
    Ok(Output { _sink: sink, player, rate })
}

/// A stream on `device` at its own settings, or at this rate with this buffer; failing that,
/// at another of the settings it takes.
fn open_sink(device: &rodio::Device, lost: &Arc<AtomicBool>, at: Option<(rodio::SampleRate, rodio::cpal::BufferSize)>) -> Result<rodio::MixerDeviceSink, String> {
    let flag = lost.clone();
    let mut builder = rodio::DeviceSinkBuilder::from_device(device.clone()).map_err(|e| e.to_string())?;
    if let Some((rate, buffer)) = at {
        builder = builder.with_sample_rate(rate).with_buffer_size(buffer);
    }
    let mut sink = builder
        .with_error_callback(move |e: rodio::CpalError| {
            use rodio::CpalErrorKind as K;
            // Rerouted to the new default, or a glitch: playback goes on as it is.
            if !matches!(e.kind(), K::DeviceChanged | K::Xrun | K::RealtimeDenied) {
                flag.store(true, Ordering::Relaxed);
            }
        })
        .open_sink_or_fallback()
        .map_err(|e| e.to_string())?;
    sink.log_on_drop(false);
    Ok(sink)
}

/// Open the output chosen, or the default when it isn't there (or won't open); and whether the
/// default is standing in for it.
fn open_chosen(want: Option<&str>, lost: &Arc<AtomicBool>, volume: f32, rate: Option<u32>) -> Result<(Output, bool), String> {
    if let Some(d) = want.and_then(find_output)
        && let Ok(o) = open_output(Some(d), lost, volume, rate)
    {
        return Ok((o, false));
    }
    open_output(None, lost, volume, rate).map(|o| (o, want.is_some()))
}

/// The rates of `RATES` the output with this id (or the system's default) takes.
pub fn rates(output: Option<&str>) -> Vec<u32> {
    use rodio::cpal::traits::{DeviceTrait, HostTrait};
    let device = output.and_then(find_output).or_else(|| rodio::cpal::default_host().default_output_device());
    let Some(ranges) = device.and_then(|d| d.supported_output_configs().ok()) else { return Vec::new() };
    let ranges: Vec<(u32, u32)> = ranges.map(|c| (c.min_sample_rate(), c.max_sample_rate())).collect();
    RATES.into_iter().filter(|&r| ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&r))).collect()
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
    pub fn spawn(output: Option<String>, rate: Rate, wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = unbounded::<Cmd>();
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = status.clone();
        thread::spawn(move || {
            let lost = Arc::new(AtomicBool::new(false));
            let mut volume = 1.0;
            let mut want = output;
            let mut rate = rate;
            // The rate the open output was asked for, so a song's rate the output won't take
            // isn't asked for again and again.
            let mut asked: Option<u32> = None;
            let mut out: Option<Output> = None;
            // The default is playing in place of the output chosen.
            let mut stand_in = false;
            let mut tried: Option<Instant> = None;
            // What was playing when the output went: (queue position, where, paused).
            let mut resume: Option<(usize, Duration, bool)> = None;
            let mut queue = Queue { items: Vec::new(), live: false };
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
                    // Following songs' rates, the song that's on (picked up again once it's open)
                    // is the one whose rate counts.
                    asked = rate.wanted(shared.lock().unwrap().song_rate);
                    match open_chosen(want.as_deref(), &lost, volume, asked) {
                        Ok((o, standing_in)) => {
                            pick_up(&o, resume.take(), &mut queue, &shared, &wake);
                            stand_in = standing_in;
                            let mut st = shared.lock().unwrap();
                            if st.error.as_deref().is_some_and(|e| e.starts_with(NO_OUTPUT)) {
                                st.error = None;
                            }
                            st.stand_in = stand_in;
                            st.rate = Some(o.rate);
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
                        && let Ok(o) = open_output(Some(d), &lost, volume, asked)
                        && let Some(old) = out.take()
                    {
                        let from = standing(&old, &mut queue, &shared);
                        drop(old);
                        pick_up(&o, from, &mut queue, &shared, &wake);
                        stand_in = false;
                        let mut st = shared.lock().unwrap();
                        (st.stand_in, st.rate) = (false, Some(o.rate));
                        drop(st);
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
                        Ok(Cmd::Rate(r)) => (rate, tried) = (r, None),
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
                    Ok(Cmd::Rate(r)) => {
                        // Opened afresh at the rate now wanted, if it's another.
                        rate = r;
                        if rate.wanted(shared.lock().unwrap().song_rate) != asked {
                            tried = None;
                            lost.store(true, Ordering::Relaxed);
                        }
                    }
                    Ok(Cmd::Stop) => {
                        player.clear();
                        queue.live = false;
                        let mut st = shared.lock().unwrap();
                        *st = st.fresh(st.index);
                    }
                    Err(_) => {}
                }
                {
                    let mut st = shared.lock().unwrap();
                    st.paused = player.is_paused();
                    st.pos = player.get_pos();
                }
                // Following each song's rate: a song at another rate than the output was asked for
                // opens it afresh at that rate, carrying on from where it is (just begun).
                if rate == Rate::Song && queue.live && !lost.load(Ordering::Relaxed) {
                    let song = shared.lock().unwrap().song_rate;
                    if song.is_some() && song != asked {
                        tried = None;
                        lost.store(true, Ordering::Relaxed);
                    }
                }
                // A failed output stops taking samples without emptying: only a real end moves on.
                if queue.live && player.empty() && !lost.load(Ordering::Relaxed) {
                    let next = shared.lock().unwrap().index.map_or(0, |i| i + 1);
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
    /// Open outputs at this rate; what's playing carries on, at it, from where it is.
    pub fn rate(&self, r: Rate) {
        let _ = self.tx.send(Cmd::Rate(r));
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
    fn the_rate_asked_for_follows_the_choice() {
        use super::Rate;
        assert_eq!(Rate::Output.wanted(Some(96_000)), None, "the output's own");
        assert_eq!(Rate::Song.wanted(Some(96_000)), Some(96_000));
        assert_eq!(Rate::Song.wanted(None), None, "no song yet: the output's own");
        assert_eq!(Rate::Fixed(48_000).wanted(Some(96_000)), Some(48_000));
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
        let audio = super::Audio::spawn(None, super::Rate::Output, || {});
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

    /// `PAUSETAPE_RATES=<song at 44.1 kHz>,<song at 96 kHz> cargo test -- --ignored rates --nocapture`
    /// (plays sound, through the system's output, and sets its rate: put back as found at the
    /// end). The output follows each song's rate, opens at a rate chosen, and says what it plays at.
    #[test]
    #[ignore]
    fn rates_follow_songs_or_stay_as_chosen() {
        let Some(songs) = std::env::var("PAUSETAPE_RATES").ok() else { return };
        let songs: Vec<super::Item> = songs.split(',').map(|p| Some((std::path::PathBuf::from(p), None))).collect();
        let audio = super::Audio::spawn(None, super::Rate::Output, || {});
        audio.volume(0.05);
        let settle = || std::thread::sleep(Duration::from_millis(1200));
        settle();
        let found = audio.status().rate.expect("an output");
        println!("the output's own rate: {found}");
        println!("it takes {:?}", super::rates(None));
        audio.rate(super::Rate::Song);
        audio.play_queue(songs, 0);
        settle();
        let st = audio.status();
        println!("first song: {:?} at {:?}", st.song_rate, st.rate);
        assert_eq!((st.song_rate, st.rate), (Some(44_100), Some(44_100)), "the output at the first song's rate");
        std::thread::sleep(Duration::from_secs(3));
        let st = audio.status();
        println!("second song: {:?} at {:?} (index {:?})", st.song_rate, st.rate, st.index);
        assert_eq!(st.index, Some(1));
        assert_eq!(st.rate, st.song_rate, "and at the second's");
        audio.rate(super::Rate::Fixed(48_000));
        settle();
        let st = audio.status();
        println!("fixed: {:?}, playing {:?} at {:?}", st.rate, st.index, st.pos);
        assert_eq!(st.rate, Some(48_000));
        assert_eq!(st.index, Some(1), "carried on with the same song");
        audio.rate(super::Rate::Fixed(found));
        settle();
        assert_eq!(audio.status().rate, Some(found), "put back as it was");
    }

    /// `PAUSETAPE_PLAY=<song> cargo test -- --ignored queue_advances --nocapture` (plays sound)
    /// Queues two one-second parts of a song, plus an entry that can't play, and checks the
    /// audio thread moves through them with no UI asking it to.
    #[test]
    #[ignore]
    fn queue_advances_without_ui() {
        let Some(song) = std::env::var_os("PAUSETAPE_PLAY").map(std::path::PathBuf::from) else { return };
        let audio = super::Audio::spawn(None, super::Rate::Output, || {});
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
