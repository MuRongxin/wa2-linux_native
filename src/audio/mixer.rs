//! Audio mixer: SDL2 audio device + software mixing of multiple PCM streams.
//!
//! Stream decoding (Ogg Vorbis from LAC, WMA from ASF) is delegated to an
//! `ffmpeg` subprocess that writes raw interleaved s16le PCM to a pipe; this
//! module pulls that PCM on a background thread, keeps a ring buffer per
//! stream, applies per-stream volume/pan, mixes to a master buffer, and hands
//! it to SDL_QueueAudio. The SDL audio callback is not used (we push from the
//! mixer thread instead) which keeps mixing simple and deterministic.

use std::collections::VecDeque;
use std::io::Read;
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
unsafe extern "C" { fn fcntl(fd: i32, cmd: i32, ...) -> i32; }
/// O_NONBLOCK; F_GETFL (3) and F_SETFL (4) agree across Linux and macOS, this does not.
#[cfg(all(unix, not(target_os = "macos")))]
const O_NONBLOCK: i32 = 0x800;
#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x4;
use std::process::{Child, ChildStdout, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

#[cfg(unix)]
fn read_ready(pipe: &mut ChildStdout, dst: &mut [u8]) -> std::io::Result<usize> { pipe.read(dst) }

/// Windows anonymous pipes have no fcntl. There is a single reader, so a
/// successful peek permits a read of at most this many bytes without blocking
/// the mixer thread while holding its lock.
#[cfg(windows)]
fn read_ready(pipe: &mut ChildStdout, dst: &mut [u8]) -> std::io::Result<usize> {
    use std::{ffi::c_void, io, os::windows::io::AsRawHandle, ptr::null_mut};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn PeekNamedPipe(h: *mut c_void, data: *mut u8, len: u32, read: *mut u32, available: *mut u32, left: *mut u32) -> i32;
    }
    let mut available = 0;
    if unsafe { PeekNamedPipe(pipe.as_raw_handle(), null_mut(), 0, null_mut(), &mut available, null_mut()) } == 0 {
        let e = io::Error::last_os_error();
        return if e.kind() == io::ErrorKind::BrokenPipe { Ok(0) } else { Err(e) };
    }
    if available == 0 { return Err(io::ErrorKind::WouldBlock.into()); }
    let len = dst.len().min(available as usize);
    pipe.read(&mut dst[..len])
}

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
/// Bytes kept queued on the device: three 1024-frame blocks (~64 ms).
const QUEUE_TARGET: u32 = 3 * 1024 * CHANNELS as u32 * 2;
/// Decoded samples buffered per stream before its pipe is left alone.
const PCM_HIGH: usize = 16_384;

/// Mixer categories. The option screen's four volume sliders map onto these:
/// `all` scales everything, the others scale one kind of sound.
pub const CAT_ALL: usize = 0;
pub const CAT_BGM: usize = 1;
pub const CAT_SE: usize = 2;
pub const CAT_VOICE: usize = 3;
pub const CAT_COUNT: usize = 4;

use std::sync::atomic::{AtomicU64, Ordering};
static PULLED: AtomicU64 = AtomicU64::new(0);
static QUEUED: AtomicU64 = AtomicU64::new(0);

/// Total PCM samples pulled from decoder subprocesses (diagnostic).
pub fn pulled_samples() -> u64 { PULLED.load(Ordering::Relaxed) }
/// Total bytes pushed to the SDL audio device (diagnostic).
pub fn queued_bytes() -> u64 { QUEUED.load(Ordering::Relaxed) }

/// One decoded audio stream (BGM, SE, voice, ...).
pub struct Stream {
    /// Source path, for diagnostics only.
    label: String,
    /// Which volume slider scales this stream.
    cat: usize,
    carry: Vec<u8>,
    child: Option<Child>,
    /// raw s16le frames not yet mixed
    pcm: VecDeque<i16>,
    pub volume: f32,
    pub looping: bool,
    eos: bool,
    ramp: Option<(f32, f32, std::time::Instant, std::time::Duration, bool)>,
}

impl Stream {
    /// Spawn `ffmpeg -i <in> -f s16le -ar 48000 -ac 2 -` and stream-decode it.
    pub fn spawn_ffmpeg(input: &str, looping: bool) -> Option<Stream> {
        let mut command = crate::platform::tool("ffmpeg");
        command.args(["-hide_banner", "-loglevel", "error"]);
        if looping { command.args(["-stream_loop", "-1"]); }
        let child = command.args(["-i", input, "-f", "s16le", "-ar", "48000", "-ac", "2", "-"])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        // O_NONBLOCK: no decoder may hold the mixer lock while waiting.
        #[cfg(unix)]
        {
        let fd = child.stdout.as_ref()?.as_raw_fd();
        unsafe { let flags = fcntl(fd, 3); if flags >= 0 { fcntl(fd, 4, flags | O_NONBLOCK); } }
        }
        Some(Stream { label: input.to_string(), cat: CAT_ALL, carry: Vec::new(),
            child: Some(child), pcm: VecDeque::new(), volume: 1.0, looping, eos: false,
            ramp: None })
    }
}

/// The mixer owns the SDL audio device and all active streams.
pub struct Mixer {
    inner: Arc<Mutex<MixerInner>>,
    worker: Option<thread::JoinHandle<()>>,
}

struct MixerInner {
    streams: Vec<Option<Stream>>,
    /// Generation of each slot. A handle is `gen << GEN_SHIFT | index`, so a
    /// slot freed after its stream finished can be reused without a stale
    /// handle (a voice line kept by the scene) reaching the new stream.
    gens: Vec<usize>,
    /// gains[CAT_ALL] * gains[category] scales every stream.
    gains: [f32; CAT_COUNT],
    quit: bool,
}

impl Mixer {
    /// Open the SDL audio device and start the mixing thread.
    /// Returns None if SDL audio could not be initialised.
    pub fn new(sdl: &crate::sdl2::Sdl) -> Option<Mixer> {
        let dev = crate::sdl2::sdl_open_audio(SAMPLE_RATE, CHANNELS);
        if dev == 0 {
            return None;
        }
        let inner = Arc::new(Mutex::new(MixerInner {
            streams: Vec::new(),
            gens: Vec::new(),
            gains: [1.0; CAT_COUNT],
            quit: false,
        }));
        let inner2 = Arc::clone(&inner);
        let worker = thread::spawn(move || {

            while !inner2.lock().unwrap().quit {
                // pull any available PCM from children
                {
                    let mut g = inner2.lock().unwrap();
                    for s in g.streams.iter_mut() {
                        if let Some(st) = s {
                            // Drain the pipe up to the high-water mark. One read per pass
                            // only ever matched one block of output, so a short read put
                            // the stream behind for good.
                            while !st.eos && st.pcm.len() < PCM_HIGH {
                                let mut buf = [0u8; 4096];
                                let Some(out) = st.child.as_mut().and_then(|c| c.stdout.as_mut()) else { break };
                                match read_ready(out, &mut buf) {
                                    Ok(0) => {
                                        st.eos = true;
                                        // Decoder exited on its own: reap it, or every
                                        // finished SE/voice line stays a zombie.
                                        if let Some(c) = st.child.as_mut() {
                                            if matches!(c.try_wait(), Ok(Some(_))) {
                                                st.child = None;
                                            }
                                        }
                                    }
                                    Ok(n) => {
                                        st.carry.extend_from_slice(&buf[..n]);
                                        let usable = st.carry.len() - (st.carry.len() % (CHANNELS as usize * 2));
                                        for ch in st.carry[..usable].chunks_exact(2) {
                                            st.pcm.push_back(i16::from_le_bytes([ch[0], ch[1]]));
                                        }
                                        PULLED.fetch_add((usable / 2) as u64, Ordering::Relaxed);
                                        st.carry.drain(..usable);
                                    }
                                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                                    Err(_) => st.eos = true,
                                }
                            }
                        }
                    }
                    // A decoder can exit a moment after EOF; collect those too so
                    // finished streams never linger as zombies.
                    for st in g.streams.iter_mut().flatten() {
                        if st.eos {
                            if let Some(c) = st.child.as_mut() {
                                if matches!(c.try_wait(), Ok(Some(_))) {
                                    st.child = None;
                                }
                            }
                        }
                    }
                    // Free a slot once its stream is fully played and its
                    // decoder reaped; play_cat reuses it. Before this every
                    // SE and voice line kept its slot for the whole session
                    // and both loops here walked all of them every 5 ms.
                    for slot in g.streams.iter_mut() {
                        let done = slot
                            .as_ref()
                            .map(|st| st.eos && st.pcm.is_empty() && st.child.is_none() && !st.looping)
                            .unwrap_or(false);
                        if done {
                            *slot = None;
                        }
                    }
                }
                // mix & push
                static LAST_DBG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                if std::env::var_os("WA2_DEBUG_AUDIO").is_some() {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    let prev = LAST_DBG.load(Ordering::Relaxed);
                    if now.saturating_sub(prev) < 1000 {
                        top_up(dev, &inner2);
                        thread::sleep(std::time::Duration::from_millis(5));
                        continue;
                    }
                    LAST_DBG.store(now, Ordering::Relaxed);
                    let g = inner2.lock().unwrap();
                    let live = g
                        .streams
                        .iter()
                        .filter(|s| s.as_ref().map(|st| !st.eos || !st.pcm.is_empty()).unwrap_or(false))
                        .count();
                    let gains = g.gains;
                    let names: Vec<String> = g
                        .streams
                        .iter()
                        .filter_map(|s| s.as_ref())
                        .filter(|st| !st.pcm.is_empty() && st.volume > 0.001)
                        .map(|st| {
                            let p = std::path::Path::new(&st.label);
                            let f = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                            let eff = st.volume * gains[0] * gains[st.cat];
                            if eff < 0.99 { format!("{}@{:.2}", f, eff) } else { f }
                        })
                        .collect();
                    let audible = names.len();
                    let slots = g.streams.len();
                    drop(g);
                    eprintln!("  audio: n={} slots={} [{}] queued={}B", audible, slots,
                              names.join(" + "), crate::sdl2::sdl_queued_audio(dev));
                }
                top_up(dev, &inner2);
                thread::sleep(std::time::Duration::from_millis(5));
            }
        });
        crate::sdl2::sdl_pause_audio(dev, false);
        Some(Mixer { inner, worker: Some(worker) })
    }

    /// Allocate a stream slot and start an ffmpeg decode into it.
    pub fn play(&self, input: &str, volume: f32, looping: bool) -> usize {
        self.play_cat(input, volume, looping, CAT_ALL)
    }

    /// Like [`Mixer::play`] but tags the stream with a volume category.
    pub fn play_cat(&self, input: &str, volume: f32, looping: bool, cat: usize) -> usize {
        let mut g = self.inner.lock().unwrap();
        let mut s = match Stream::spawn_ffmpeg(input, looping) {
            Some(s) => s, None => return usize::MAX,
        };
        s.volume = volume;
        s.looping = looping;
        s.cat = cat.min(CAT_COUNT - 1);
        match g.insert_stream(s) {
            Ok(handle) => handle,
            Err(mut stream) => {
                if let Some(mut child) = stream.child.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                usize::MAX
            }
        }
    }

    /// Set one of the option screen's volume sliders (linear gain, 1.0 = 100%).
    pub fn set_gain(&self, cat: usize, gain: f32) {
        if cat >= CAT_COUNT {
            return;
        }
        self.inner.lock().unwrap().gains[cat] = gain.clamp(0.0, 2.0);
    }

    pub fn gain(&self, cat: usize) -> f32 {
        if cat >= CAT_COUNT {
            return 1.0;
        }
        self.inner.lock().unwrap().gains[cat]
    }

    /// Script fades use frames at 60 Hz; nonpositive durations are immediate.
    pub fn fade(&self, idx: usize, target: f32, frames: i32, stop: bool) {
        if frames <= 0 && stop { self.stop(idx); return; }
        let mut g = self.inner.lock().unwrap();
        let Some(idx) = g.slot(idx) else { return };
        if let Some(Some(s)) = g.streams.get_mut(idx) {
            if frames <= 0 { s.volume = target; s.ramp = None; }
            else { s.ramp = Some((s.volume, target, std::time::Instant::now(),
                std::time::Duration::from_secs_f64(frames as f64 / 60.0), stop)); }
        }
    }

    pub fn settled(&self, idx: usize) -> bool {
        let g = self.inner.lock().unwrap();
        let Some(idx) = g.slot(idx) else { return true };
        g.streams.get(idx).and_then(|s| s.as_ref()).map(|s| s.ramp.is_none()).unwrap_or(true)
    }

    pub fn finished(&self, idx: usize) -> bool {
        let g = self.inner.lock().unwrap();
        let Some(idx) = g.slot(idx) else { return true };
        g.streams.get(idx).and_then(|s| s.as_ref())
            .map(|s| s.eos && s.pcm.is_empty()).unwrap_or(true)
    }

    pub fn stop(&self, idx: usize) {
        let mut g = self.inner.lock().unwrap();
        let Some(idx) = g.slot(idx) else { return };
        if idx < g.streams.len() {
            if let Some(mut s) = g.streams[idx].take() {
                if let Some(mut c) = s.child.take() { let _ = c.kill(); let _ = c.wait(); }
            }
        }
    }

    pub fn stop_all(&self) {
        let mut g = self.inner.lock().unwrap();
        for slot in g.streams.iter_mut() {
            if let Some(mut s) = slot.take() {
                if let Some(mut c) = s.child.take() { let _ = c.kill(); let _ = c.wait(); }
            }
        }
    }

    /// Stop every stream in one category, including streams owned by a modal
    /// screen rather than by the scene interpreter. This is used at the game
    /// boundary so title/music BGM cannot leak into the first game scene.
    pub fn stop_category(&self, cat: usize) {
        let mut g = self.inner.lock().unwrap();
        for stream in g.streams.iter_mut() {
            let matches = stream.as_ref().map(|s| s.cat == cat).unwrap_or(false);
            if !matches {
                continue;
            }
            if let Some(mut s) = stream.take() {
                if let Some(mut child) = s.child.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
    }
}

const GEN_SHIFT: u32 = 20;
const INDEX_MASK: usize = (1usize << GEN_SHIFT) - 1;
const GEN_MASK: usize = usize::MAX >> GEN_SHIFT;

impl MixerInner {
    /// Use all available generation bits and retire an exhausted slot rather
    /// than wrapping its generation back to a previously issued handle.
    fn insert_stream(&mut self, stream: Stream) -> Result<usize, Stream> {
        let reusable = self.streams.iter().enumerate().find_map(|(index, slot)| {
            if slot.is_some() {
                return None;
            }
            self.gens[index]
                .checked_add(1)
                .filter(|generation| *generation <= GEN_MASK)
                .filter(|generation| ((*generation << GEN_SHIFT) | index) != usize::MAX)
                .map(|generation| (index, generation))
        });
        if let Some((index, generation)) = reusable {
            self.gens[index] = generation;
            self.streams[index] = Some(stream);
            return Ok((generation << GEN_SHIFT) | index);
        }
        let index = self.streams.len();
        if index > INDEX_MASK {
            return Err(stream);
        }
        self.streams.push(Some(stream));
        self.gens.push(0);
        Ok(index)
    }

    /// Slot index of a handle from `play_cat`, if that stream still owns it.
    fn slot(&self, handle: usize) -> Option<usize> {
        if handle == usize::MAX {
            return None;
        }
        let idx = handle & INDEX_MASK;
        let gen = handle >> GEN_SHIFT;
        (idx < self.gens.len() && self.gens[idx] == gen).then_some(idx)
    }
}

#[cfg(test)]
mod handle_tests {
    use super::*;

    fn mixer_without_device() -> Mixer {
        Mixer {
            inner: Arc::new(Mutex::new(MixerInner {
                streams: Vec::new(),
                gens: Vec::new(),
                gains: [1.0; CAT_COUNT],
                quit: false,
            })),
            worker: None,
        }
    }

    fn insert_test_stream(mixer: &Mixer) -> usize {
        let stream = Stream {
            label: "test PCM".to_string(),
            cat: CAT_SE,
            carry: Vec::new(),
            child: None,
            pcm: VecDeque::from(vec![8192; 2048]),
            volume: 1.0,
            looping: false,
            eos: false,
            ramp: None,
        };
        mixer.inner.lock().unwrap().insert_stream(stream)
            .unwrap_or_else(|_| panic!("test stream allocation failed"))
    }

    #[test]
    fn a_stale_handle_does_not_reach_a_reused_slot() {
        let mut m = MixerInner { streams: vec![None], gens: vec![0], gains: [1.0; CAT_COUNT], quit: false };
        assert_eq!(m.slot(0), Some(0));
        m.gens[0] = 1; // slot reused
        assert_eq!(m.slot(0), None);
        assert_eq!(m.slot(1 << GEN_SHIFT), Some(0));
        assert_eq!(m.slot(usize::MAX), None);
        assert_eq!(m.slot(5), None);
    }

    #[test]
    fn stale_controls_do_not_reach_a_stream_after_2048_reuses() {
        let mixer = mixer_without_device();
        let old = insert_test_stream(&mixer);
        let mut current = old;
        for _ in 0..2048 {
            mixer.stop(current);
            current = insert_test_stream(&mixer);
        }
        assert_ne!(old, current);
        assert!(mixer.finished(old));
        assert!(mixer.settled(old));
        mixer.stop(old);
        mixer.fade(old, 0.0, 0, true);
        mixer.fade(old, 0.0, 60, false);
        assert!(!mixer.finished(current));
        let inner = mixer.inner.lock().unwrap();
        assert_eq!(inner.streams.len(), 1, "playback must keep reusing one slot");
        let stream = inner.streams[inner.slot(current).unwrap()].as_ref().unwrap();
        assert_eq!(stream.volume, 1.0);
        assert!(stream.ramp.is_none());
    }

    #[test]
    fn an_exhausted_generation_is_retired_without_aliasing() {
        let mixer = mixer_without_device();
        {
            let mut inner = mixer.inner.lock().unwrap();
            inner.streams.push(None);
            inner.gens.push(GEN_MASK - 1);
        }
        let old = insert_test_stream(&mixer);
        assert_eq!(old >> GEN_SHIFT, GEN_MASK);
        mixer.stop(old);
        let current = insert_test_stream(&mixer);
        assert_eq!(current & INDEX_MASK, 1);
        mixer.stop(old);
        assert!(!mixer.finished(current));
        mixer.stop(current);
        let next = insert_test_stream(&mixer);
        assert_eq!(next & INDEX_MASK, 1);
        assert_eq!(mixer.inner.lock().unwrap().streams.len(), 2);
    }

    #[test]
    fn stopping_a_reused_category_keeps_the_other_pcm_stream() {
        let mixer = mixer_without_device();
        let first = insert_test_stream(&mixer);
        mixer.stop(first);
        let se = insert_test_stream(&mixer);
        let voice = insert_test_stream(&mixer);
        {
            let mut inner = mixer.inner.lock().unwrap();
            let index = inner.slot(voice).unwrap();
            inner.streams[index].as_mut().unwrap().cat = CAT_VOICE;
        }
        mixer.stop_category(CAT_SE);
        assert!(mixer.finished(se));
        assert!(!mixer.finished(voice));
        assert!(mix_once(&mixer.inner).chunks_exact(2).any(|sample| sample != [0, 0]));
        mixer.stop_all();
        assert!(mixer.finished(voice));
        assert!(mix_once(&mixer.inner).iter().all(|byte| *byte == 0));
    }
}

impl Drop for Mixer {
    fn drop(&mut self) {
        self.inner.lock().unwrap().quit = true;
        if let Some(h) = self.worker.take() { let _ = h.join(); }
        self.stop_all();
    }
}

/// Top the device queue up to QUEUE_TARGET by what it actually holds. Pacing
/// by sleep alone produced 86% of real time on macOS (each 21.33 ms sleep ran
/// ~3 ms long), so the queue ran dry several times a second.
fn top_up(dev: u32, inner: &Arc<Mutex<MixerInner>>) {
    while crate::sdl2::sdl_queued_audio(dev) < QUEUE_TARGET {
        let block = mix_once(inner);
        QUEUED.fetch_add(block.len() as u64, Ordering::Relaxed);
        crate::sdl2::sdl_queue_audio(dev, &block);
    }
}

/// Mix one block (assume 1024 stereo frames) from all active streams.
fn mix_once(inner: &Arc<Mutex<MixerInner>>) -> Vec<u8> {
    const BLOCK: usize = 1024;
    let frames = BLOCK * CHANNELS as usize;
    let mut acc = vec![0i32; frames];
    {
        let mut g = inner.lock().unwrap();
        let g_gains = g.gains;
        for s in g.streams.iter_mut() {
            if let Some(st) = s {
                if let Some((from, to, start, duration, stop)) = st.ramp {
                    let fraction = (start.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.0);
                    st.volume = from + (to - from) * fraction;
                    if fraction >= 1.0 {
                        st.ramp = None;
                        if stop {
                            if let Some(mut c) = st.child.take() { let _ = c.kill(); let _ = c.wait(); }
                            st.looping = false;
                            st.eos = true;
                            st.pcm.clear();
                        }
                    }
                }
                let g = g_gains[0] * g_gains[st.cat];
                let vol = (st.volume * g * 65536.0) as i32;
                for i in 0..frames {
                    let v = match st.pcm.pop_front() {
                        Some(x) => x as i32,
                        None => {
                            if st.eos {
                                0
                            } else {
                                break;
                            }
                        }
                    };
                    acc[i] += (v * vol) >> 16;
                }
            }
        }
    }
    let mut out = Vec::with_capacity(frames * 2);
    for v in acc {
        let c = v.clamp(-32768, 32767) as i16;
        out.extend_from_slice(&c.to_le_bytes());
    }
    out
}
