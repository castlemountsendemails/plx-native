//! The audio sink: the engine's audio AUs played by an `AudioTrack`. On Fire TV, AC-3, E-AC3 and DTS
//! go out as they are (HDMI passthrough); AAC, and on Samsung AC-3 and E-AC3 too, is decoded to PCM
//! by a `MediaCodec` first. `feed` queues AUs on
//! the engine thread; a writer thread moves them into the track without blocking and publishes which
//! stream time the track is playing, which the video drain times its frames against.

use std::collections::VecDeque;
use std::ffi::c_char;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::amediacodec::{now_ns, FEED_FULL, FEED_OK};
use crate::audio::{self, Plan, Position, Source, Timeline, Transport, AC3_FRAMES, ENCODING_AC3, ENCODING_DTS, ENCODING_E_AC3, ENCODING_PCM_FLOAT};
use crate::harness::Span;
use crate::jni::{self, Codec, Input, Output, Track};
use crate::entry::{log, LOG_ERROR, LOG_INFO};
use crate::video::Audio;

/// AUs queued ahead of the track: over a second of AC-3 or AAC, on top of the track's own buffer.
const QUEUE: usize = 48;
const IDLE: Duration = Duration::from_millis(4);
const POLL_NS: i64 = 20_000_000;
const LOG_EVERY_NS: i64 = 5_000_000_000;
/// The first few position readings after each play are logged, to show how the track's clock starts.
const LOG_FIRST_POLLS: u32 = 6;
/// Passthrough tracks are opened as 5.1; Java falls back to stereo if the track refuses that.
const PASSTHROUGH_CHANNELS: i32 = 6;

static OUT: Mutex<Option<Out>> = Mutex::new(None);
/// The stream time the track plays and the `CLOCK_MONOTONIC` time it plays it.
static CLOCK: Mutex<Option<(i64, i64)>> = Mutex::new(None);
/// Whether audio is played, so frames wait for its clock.
static EXPECTED: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);
static WRITER: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);
static STATUS: Mutex<String> = Mutex::new(String::new());
static FED: AtomicU64 = AtomicU64::new(0);
static WRITTEN: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
/// How long `feed` waits for `OUT`, and how long the writer holds it per pass.
pub(crate) static FEED_WAIT: Span = Span::new();
pub(crate) static HELD: Span = Span::new();

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn publish(clock: Option<(i64, i64)>) {
    *lock(&CLOCK) = clock;
}

struct Chunk {
    data: Vec<u8>,
    at: usize,
    pts: i64,
    marked: bool,
    /// Samples per channel a passthrough AU carries; 0 for PCM, which is counted in bytes.
    frames: i64,
}

struct Out {
    plan: Plan,
    decoder: Option<Codec>,
    /// The AAC config the decoder was opened with; zeros for a Dolby plan, which has none.
    csd: [u8; 2],
    /// The encoding, rate and channels of the track, from the first passthrough AU or the decoder's output.
    format: Option<(i32, i32, i32)>,
    track: Option<Track>,
    queue: VecDeque<(Vec<u8>, i64)>,
    chunk: Option<Chunk>,
    timeline: Timeline,
    /// Frames written since the track was opened; for PCM, `bytes` over the frame size.
    frames: i64,
    bytes: i64,
    /// Samples per channel of the last passthrough AU whose header was read, for one that cannot be.
    au_frames: i64,
    position: Position,
    source: Option<Source>,
    transport: Transport,
    polls: u32,
    polled_ns: i64,
    logged_ns: i64,
}

impl Out {
    fn new(plan: Plan) -> Self {
        Self {
            plan,
            decoder: None,
            csd: [0; 2],
            format: None,
            track: None,
            queue: VecDeque::new(),
            chunk: None,
            timeline: Timeline::new(1),
            frames: 0,
            bytes: 0,
            au_frames: AC3_FRAMES,
            position: Position::default(),
            source: None,
            transport: Transport::default(),
            polls: 0,
            polled_ns: 0,
            logged_ns: 0,
        }
    }

    fn decodes(&self) -> bool {
        matches!(self.plan, Plan::Aac | Plan::Dolby { .. })
    }

    fn playable(&self) -> bool {
        self.plan != Plan::None
    }

    /// Plays the rest of the clip without sound, the video on its own clock.
    fn fail(&mut self, why: &str) {
        log(LOG_ERROR, &format!("audio: {why}; the clip plays without sound"));
        *lock(&STATUS) = why.into();
        self.plan = Plan::None;
        self.queue.clear();
        self.chunk = None;
        self.close();
        EXPECTED.store(false, Relaxed);
    }

    fn close(&mut self) {
        if let Some(decoder) = self.decoder.take() {
            decoder.close();
        }
        if let Some(track) = self.track.take() {
            track.close();
        }
        publish(None);
    }

    /// One pass of the writer; false when there was nothing to do.
    fn step(&mut self, now: i64) -> bool {
        let busy = match self.plan {
            Plan::Aac | Plan::Dolby { .. } => match self.decode() {
                Ok(busy) => busy,
                Err(why) => {
                    let dolby = matches!(self.plan, Plan::Dolby { .. });
                    self.fail(why);
                    if dolby {
                        plx_platform::devcaps::lose_dolby();
                    }
                    return false;
                }
            },
            Plan::Passthrough { encoding } => self.next_au(encoding),
            _ => return false,
        };
        if self.track.is_none() {
            if let Some((encoding, rate, channels)) = self.format {
                self.open(encoding, rate, channels);
            }
        }
        let wrote = self.write();
        if self.transport.runs() && now - self.polled_ns >= POLL_NS {
            self.poll(now);
        }
        busy || wrote
    }

    fn next_au(&mut self, encoding: i32) -> bool {
        if self.chunk.is_some() {
            return false;
        }
        let Some((data, pts)) = self.queue.pop_front() else {
            return false;
        };
        let header = audio::syncframe(encoding, &data);
        if self.format.is_none() {
            let rate = header.map_or_else(
                || {
                    log(LOG_ERROR, &format!("audio: the first AU is not an {} syncframe; opening the track at 48 kHz", encoding_name(encoding)));
                    48_000
                },
                |(rate, _)| rate,
            );
            self.format = Some((encoding, rate, PASSTHROUGH_CHANNELS));
        }
        if let Some((_, frames)) = header {
            self.au_frames = frames;
        }
        self.chunk = Some(Chunk { data, at: 0, pts, marked: false, frames: self.au_frames });
        true
    }

    /// Feeds queued AUs to the AAC or Dolby decoder and takes its next decoded buffer.
    fn decode(&mut self) -> Result<bool, &'static str> {
        // A new config drops the old decoder with the few AUs still inside it; the new one's
        // output format then reopens the track.
        if self.decoder.is_some() && self.queue.front().is_some_and(|(au, _)| audio::config_changes(self.csd, au)) {
            if let Some(decoder) = self.decoder.take() {
                decoder.close();
            }
        }
        if self.decoder.is_none() {
            let Some((au, _)) = self.queue.front() else {
                return Ok(false);
            };
            let (mime, rate, channels, csd) = match self.plan {
                Plan::Dolby { encoding } => {
                    let (rate, channels) = audio::dolby(encoding, au).ok_or("the first AU is not a Dolby syncframe")?;
                    (audio::dolby_mime(encoding), rate, channels, None)
                }
                _ => {
                    let adts = audio::adts(au).ok_or("the first AAC AU has no ADTS header")?;
                    ("audio/mp4a-latm", adts.rate, adts.channels, Some(adts.csd))
                }
            };
            let decoder = Codec::open_audio(mime, rate, channels, csd.as_ref().map(|csd| &csd[..])).ok_or("no audio decoder opened")?;
            log(LOG_INFO, &format!("audio: {} started for {mime}, {rate} Hz, {channels} channels, csd {csd:?}", decoder.name));
            self.decoder = Some(decoder);
            self.csd = csd.unwrap_or_default();
        }
        let Some(decoder) = self.decoder.as_ref() else {
            return Ok(false);
        };
        let mut busy = false;
        while let Some((au, pts)) = self.queue.front() {
            if audio::config_changes(self.csd, au) {
                break;
            }
            let raw = audio::adts(au).map_or(&au[..], |adts| &au[adts.header_len..]);
            match decoder.queue(raw, pts / 1_000, false).ok_or("the audio decoder failed")? {
                Input::Queued => {}
                Input::Full => break,
                Input::TooBig(capacity) => log(LOG_ERROR, &format!("audio: a {}-byte AU is over the {capacity}-byte input buffer", raw.len())),
            }
            self.queue.pop_front();
            busy = true;
        }
        if self.chunk.is_some() {
            return Ok(busy);
        }
        match decoder.dequeue().ok_or("the audio decoder failed")? {
            Output::None => {}
            Output::FormatChanged => {
                let (rate, channels, encoding) = decoder.audio_format().ok_or("the audio output format was unreadable")?;
                let format = Some((encoding, rate, channels));
                if format != self.format {
                    log(LOG_INFO, &format!("audio: decoding to {rate} Hz, {channels} channels, encoding {encoding}"));
                    if let Some(track) = self.track.take() {
                        track.close();
                    }
                    self.format = format;
                }
                busy = true;
            }
            Output::Frame { index, pts_us, end } => {
                let data = decoder.output(index);
                decoder.release(index, None).ok_or("the audio decoder failed")?;
                if let Some(data) = data.filter(|data| !data.is_empty() && !end) {
                    self.chunk = Some(Chunk { data, at: 0, pts: pts_us * 1_000, marked: false, frames: 0 });
                }
                busy = true;
            }
        }
        Ok(busy)
    }

    fn open(&mut self, encoding: i32, rate: i32, channels: i32) {
        let Some(track) = Track::open(encoding, rate, channels) else {
            let kind = if self.decodes() { "PCM" } else { encoding_name(encoding) };
            self.fail(&format!("the {kind} track did not open"));
            return;
        };
        if self.transport.runs() {
            track.play();
        }
        self.track = Some(track);
        self.timeline = Timeline::new(rate);
        self.frames = 0;
        self.bytes = 0;
        self.position.reset();
        self.polls = 0;
        log(LOG_INFO, &format!("audio: track open, encoding {encoding}, {rate} Hz, {channels} channels"));
    }

    fn frame_bytes(&self) -> i64 {
        match self.format {
            Some((ENCODING_PCM_FLOAT, _, channels)) => 4 * i64::from(channels),
            Some((_, _, channels)) => 2 * i64::from(channels),
            None => 1,
        }
    }

    fn write(&mut self) -> bool {
        let pcm = self.decodes();
        let frame_bytes = self.frame_bytes();
        let (Some(track), Some(chunk)) = (self.track.as_ref(), self.chunk.as_mut()) else {
            return false;
        };
        if !chunk.marked {
            self.timeline.mark(self.frames, chunk.pts);
            chunk.marked = true;
        }
        let Some(n) = track.write(&chunk.data[chunk.at..]) else {
            log(LOG_ERROR, &format!("audio: the track refused the AU at {}ms; it is skipped", chunk.pts / 1_000_000));
            self.chunk = None;
            return true;
        };
        chunk.at += n;
        if pcm {
            self.bytes += n as i64;
            self.frames = self.bytes / frame_bytes;
        }
        if chunk.at < chunk.data.len() {
            return n > 0;
        }
        if !pcm {
            self.frames += chunk.frames;
        }
        self.chunk = None;
        WRITTEN.fetch_add(1, Relaxed);
        true
    }

    fn follow(&mut self, runs: Option<bool>) {
        let Some(runs) = runs else {
            return;
        };
        if runs {
            self.position.reset();
            self.polls = 0;
        }
        if let Some(track) = self.track.as_ref() {
            if runs {
                track.play();
            } else {
                track.pause();
            }
        }
        publish(None);
    }

    fn poll(&mut self, now: i64) {
        self.polled_ns = now;
        let Some(track) = self.track.as_ref() else {
            return;
        };
        let stamp = track.timestamp().flatten();
        let head = track.head().unwrap_or(0);
        if let Some((frame, at, source)) = self.position.sample(stamp, head, self.frames, now) {
            if let Some(pts) = self.timeline.pts_at(frame) {
                publish(Some((pts, at)));
                if self.source != Some(source) {
                    log(LOG_INFO, &format!("audio: clock from {source:?}"));
                    self.source = Some(source);
                }
            }
        }
        self.polls += 1;
        if self.polls <= LOG_FIRST_POLLS || now - self.logged_ns >= LOG_EVERY_NS {
            self.logged_ns = now;
            let clock = lock(&CLOCK).map(|(pts, at)| format!("{}ms at now{:+}ms", pts / 1_000_000, (at - now) / 1_000_000));
            log(
                LOG_INFO,
                &format!(
                    "audio: poll #{} stamp={stamp:?} head={head} written={} frames clock={} underruns={}",
                    self.polls,
                    self.frames,
                    clock.unwrap_or_else(|| "-".into()),
                    track.underruns().unwrap_or(-1)
                ),
            );
        }
    }
}

fn run() {
    while RUNNING.load(Relaxed) {
        let busy = {
            let mut out = lock(&OUT);
            let start = now_ns();
            let busy = out.as_mut().is_some_and(|out| out.step(start));
            HELD.note(now_ns() - start);
            busy
        };
        if !busy {
            std::thread::sleep(IDLE);
        }
    }
}

fn encoding_name(encoding: i32) -> &'static str {
    match encoding {
        ENCODING_AC3 => "AC-3",
        ENCODING_E_AC3 => "E-AC-3",
        ENCODING_DTS => "DTS",
        _ => "?",
    }
}

fn listed(takes: i32) -> &'static str {
    match takes {
        1 => "yes",
        0 => "no",
        _ => "unknown",
    }
}

/// Decides from the Load payload how its audio is played and starts the writer if it is.
pub fn load(payload: &str) {
    unload();
    for count in [&FED, &WRITTEN, &DROPPED] {
        count.store(0, Relaxed);
    }
    let mut plan = audio::plan(payload, jni::decodes_dolby());
    let status = match plan {
        Plan::Passthrough { encoding } => {
            let takes = jni::sink_takes(encoding);
            if takes == 0 {
                plan = Plan::None;
                format!("sink has no {}", encoding_name(encoding))
            } else {
                format!("{} passthrough (HDMI lists it: {})", encoding_name(encoding), listed(takes))
            }
        }
        Plan::Aac => "AAC to PCM".into(),
        Plan::Dolby { encoding } => format!("{} to PCM", encoding_name(encoding)),
        Plan::None => "none".into(),
    };
    log(LOG_INFO, &format!("audio: {status}"));
    lock(&STATUS).clone_from(&status);
    let out = Out::new(plan);
    if !out.playable() {
        return;
    }
    *lock(&OUT) = Some(out);
    EXPECTED.store(true, Relaxed);
    RUNNING.store(true, Relaxed);
    match std::thread::Builder::new().name("amc-audio".into()).spawn(run) {
        Ok(writer) => *lock(&WRITER) = Some(writer),
        Err(e) => {
            log(LOG_ERROR, &format!("audio: no writer thread ({e}); the clip plays without sound"));
            unload();
        }
    }
}

pub fn feed(data: &[u8], pts: i64) -> c_char {
    let mut out = FEED_WAIT.time(|| lock(&OUT));
    let Some(out) = out.as_mut().filter(|out| out.playable()) else {
        DROPPED.fetch_add(1, Relaxed);
        return FEED_OK;
    };
    if out.queue.len() >= QUEUE {
        return FEED_FULL;
    }
    out.queue.push_back((data.to_vec(), pts));
    let n = FED.fetch_add(1, Relaxed) + 1;
    if n <= 3 {
        log(LOG_INFO, &format!("audio: feed #{n} pts={}ms size={}", pts / 1_000_000, data.len()));
    }
    FEED_OK
}

pub fn play() {
    if let Some(out) = lock(&OUT).as_mut() {
        let runs = out.transport.set_playing(true);
        out.follow(runs);
    }
}

pub fn pause() {
    if let Some(out) = lock(&OUT).as_mut() {
        let runs = out.transport.set_playing(false);
        out.follow(runs);
    }
}

/// A paused preroll's picture: the track stays stopped, and frames run on their own clock, since
/// no audio clock will start for them to wait on.
pub fn set_muted(muted: bool) {
    if let Some(out) = lock(&OUT).as_mut() {
        EXPECTED.store(!muted && out.playable(), Relaxed);
        let runs = out.transport.set_muted(muted);
        out.follow(runs);
    }
}

/// Drops everything queued and the track itself, which the writer opens again for the next AU:
/// a new track counts its frames from zero, which is what the timeline is marked in. A new
/// decoder starts from the next AU's header too.
pub fn flush() {
    if let Some(out) = lock(&OUT).as_mut() {
        out.queue.clear();
        out.chunk = None;
        out.close();
    }
}

pub fn unload() {
    RUNNING.store(false, Relaxed);
    if let Some(writer) = lock(&WRITER).take() {
        let _ = writer.join();
    }
    let underruns = lock(&OUT).take().map(|mut out| {
        let underruns = out.track.as_ref().and_then(Track::underruns);
        out.close();
        underruns
    });
    EXPECTED.store(false, Relaxed);
    publish(None);
    if let Some(underruns) = underruns {
        log(
            LOG_INFO,
            &format!(
                "audio: closed after fed={} written={} dropped={} underruns={}",
                FED.load(Relaxed),
                WRITTEN.load(Relaxed),
                DROPPED.load(Relaxed),
                underruns.unwrap_or(-1)
            ),
        );
    }
}

/// The audio position frames are timed against.
pub fn clock() -> Audio {
    if !EXPECTED.load(Relaxed) {
        return Audio::None;
    }
    match *lock(&CLOCK) {
        Some((pts_ns, at_ns)) => Audio::At { pts_ns, at_ns },
        None => Audio::Pending,
    }
}

/// For the label: how the clip's audio is played and where its clock comes from.
pub fn status() -> String {
    let status = lock(&STATUS).clone();
    match lock(&OUT).as_ref().and_then(|out| out.source) {
        Some(source) => format!("{status}, clock {source:?}"),
        None => status,
    }
}
