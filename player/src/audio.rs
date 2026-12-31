//! Live audio capture from a PulseAudio source (PipeWire's PulseAudio interface), on its own
//! thread. Samples are handed to the render loop through a small shared buffer, after any learned
//! background noise has been taken out (see projectm-noise).

use libpulse_binding::def::BufferAttr;
use libpulse_binding::sample::{Format, Spec};
use libpulse_binding::stream::Direction;
use libpulse_simple_binding::Simple;
use projectm_noise::{Profile, Reducer};
use std::sync::{Arc, Mutex};

pub const RATE: u32 = 44_100;
const CHANNELS: u8 = 2;
/// Capture chunk: 512 stereo frames (~12 ms). Requested explicitly, so no PipeWire rule is
/// needed (projectM-pulseaudio left it unset and got 2 s chunks).
const CHUNK_FRAMES: usize = 512;
/// Never keep more than half a second; while paused the render loop discards samples anyway.
const MAX_BUFFERED: usize = RATE as usize / 2 * CHANNELS as usize;

#[derive(Clone, Default)]
pub struct Shared {
    samples: Arc<Mutex<Vec<f32>>>,
    error: Arc<Mutex<Option<String>>>,
    noise: Arc<Mutex<Option<Reducer>>>,
}

impl Shared {
    /// Takes all samples captured since the last call (interleaved stereo, -1..1).
    pub fn take(&self) -> Vec<f32> {
        self.samples.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default()
    }
    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }

    /// Takes this background noise out of the sound from now on; `None` stops.
    pub fn set_noise(&self, profile: Option<&Profile>) {
        if let Ok(mut noise) = self.noise.lock() {
            *noise = profile.map(|p| Reducer::new(p, CHANNELS as usize));
        }
    }
}

/// Starts capturing from `source` (a PulseAudio source name; `None` = the default source), taking
/// out `noise` if given.
pub fn start(source: Option<String>, noise: Option<&Profile>) -> Shared {
    let shared = Shared::default();
    shared.set_noise(noise);
    let s = shared.clone();
    std::thread::Builder::new()
        .name("audio-capture".into())
        .spawn(move || {
            if let Err(e) = capture(source.as_deref(), &s) {
                *s.error.lock().unwrap() = Some(e);
            }
        })
        .expect("spawn audio thread");
    shared
}

fn capture(source: Option<&str>, shared: &Shared) -> Result<(), String> {
    let spec = Spec { format: Format::F32le, channels: CHANNELS, rate: RATE };
    let bytes = (CHUNK_FRAMES * CHANNELS as usize * 4) as u32;
    let attr = BufferAttr { maxlength: u32::MAX, tlength: u32::MAX, prebuf: u32::MAX, minreq: u32::MAX, fragsize: bytes };
    let pa = Simple::new(None, "ProjectM Player", Direction::Record, source, "Visualizer input", &spec, None, Some(&attr))
        .map_err(|e| format!("audio source {}: {e}", source.unwrap_or("(default)")))?;
    let mut buf = vec![0u8; bytes as usize];
    loop {
        pa.read(&mut buf).map_err(|e| format!("audio read: {e}"))?;
        let mut frames: Vec<f32> = buf.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        if let Some(reducer) = shared.noise.lock().unwrap().as_mut() {
            frames = reducer.process(&frames);
        }
        let mut s = shared.samples.lock().unwrap();
        s.extend(frames);
        if s.len() > MAX_BUFFERED {
            let excess = s.len() - MAX_BUFFERED;
            s.drain(..excess);
        }
    }
}
