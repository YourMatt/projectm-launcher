//! Removing steady background noise, such as fans and hum, from microphone sound before it reaches
//! projectM.
//!
//! The launcher learns the noise: a few seconds of a quiet room give a [`Profile`], the noise's
//! average strength at each frequency. The player's [`Reducer`] starts from it, follows the noise
//! as it changes (the tablet's own fan speeds up under load), takes that much out of every moment
//! of sound (spectral subtraction), and passes silence when nothing stands out from the noise.
//! That matters for projectM, which reads each band relative to its own long-term average: quieter
//! noise would still flicker against itself, while true silence leaves presets at rest.
//!
//! Both sides use the same frames: 1,024 samples, half overlapping, with a sine window for analysis
//! and again for resynthesis (the two windows' overlap adds up to exactly one).

use std::f32::consts::PI;

/// Samples per frame: about 23 ms at 44.1 kHz.
pub const FRAME: usize = 1024;
/// Frequency bins per frame, from 0 Hz to half the sample rate.
pub const BINS: usize = FRAME / 2 + 1;
/// Frames start every half frame.
const HOP: usize = FRAME / 2;
/// How much more than the learned noise is taken out, so the noise's ups and downs go too.
const OVERSUBTRACT: f32 = 1.5;
/// The least that is left of any frequency, so that what remains of music doesn't sound hollow.
const FLOOR: f32 = 0.03;
/// How fast a frequency's reduction may deepen from one frame to the next; quicker would leave
/// a twittering residue ("musical noise").
const RELEASE: f32 = 0.7;
/// A frame stands out from the noise when this share of its bins is over [`OVER`] times the
/// noise...
const STANDS_OUT_SHARE: f32 = 0.08;
const OVER: f32 = 3.0;
/// ...or when any one bin is over this many times the noise (a single clear note). Random noise
/// all but never reaches it.
const STANDS_OUT_ONE: f32 = 10.0;
/// Bins below this (86 Hz) don't count: some microphones pick up strong rumble and drift there,
/// which music hardly changes.
const FIRST_BIN: usize = 2;
/// The gate opens after two frames in a row stand out...
const GATE_OPEN_FRAMES: u32 = 2;
/// ...stays open this many frames after (about 0.25 s)...
const GATE_HOLD: u32 = 21;
/// ...and then closes by this much per frame.
const GATE_FALL: f32 = 0.6;
/// The noise is followed as it changes (a fan speeding up under load), in two ways, and each bin
/// takes the larger. While nothing stands out, the noise is the average of what is heard
/// ([`TRACK_AVERAGE`] per frame, about 0.4 s). And so that it can rise past what stands out, it
/// is never less than the lowest each bin's smoothed level has been over the last
/// [`TRACK_WINDOWS`] × [`TRACK_FRAMES`] frames (about 3.5 s): music seldom holds every bin up for
/// that long. Both start from the learned noise.
const TRACK_AVERAGE: f32 = 0.97;
const TRACK_FRAMES: u32 = 29;
const TRACK_WINDOWS: usize = 6;
/// Frames with less than this share of the learned noise's power are dropouts (a microphone
/// starting or glitching), not quieter noise, and are left out.
const DROPOUT: f32 = 0.1;
/// Smoothing of each bin's level before taking the lowest, per frame.
const TRACK_SMOOTHING: f32 = 0.85;
/// The lowest of a noisy level is below its average; this brings it back up.
const TRACK_BIAS: f32 = 1.5;

/// The background noise's average strength at each frequency bin, for raw microphone samples.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile(Vec<f32>);

impl Profile {
    /// Learns the noise from mono samples of a quiet room. `None` if there are fewer than four
    /// frames' worth.
    pub fn learn(samples: &[f32]) -> Option<Self> {
        if samples.len() < FRAME * 4 {
            return None;
        }
        let window = window();
        let mut sum = vec![0f32; BINS];
        let mut frames = 0;
        let (mut re, mut im) = (vec![0f32; FRAME], vec![0f32; FRAME]);
        for start in (0..=samples.len() - FRAME).step_by(HOP) {
            for i in 0..FRAME {
                re[i] = samples[start + i] * window[i];
                im[i] = 0.0;
            }
            fft(&mut re, &mut im, false);
            for (k, s) in sum.iter_mut().enumerate() {
                *s += re[k].hypot(im[k]);
            }
            frames += 1;
        }
        Some(Self(sum.into_iter().map(|s| s / frames as f32).collect()))
    }

    /// The share of frames of `samples` in which something stands out from this noise enough to
    /// open the gate. For the samples the profile was learned from, more than a little means the
    /// room wasn't quiet.
    pub fn unsteady(&self, samples: &[f32]) -> f32 {
        if samples.len() < FRAME {
            return 0.0;
        }
        let window = window();
        let (mut re, mut im) = (vec![0f32; FRAME], vec![0f32; FRAME]);
        let (mut frames, mut open, mut run) = (0, 0, 0);
        for start in (0..=samples.len() - FRAME).step_by(HOP) {
            for i in 0..FRAME {
                re[i] = samples[start + i] * window[i];
                im[i] = 0.0;
            }
            fft(&mut re, &mut im, false);
            let sizes: Vec<f32> = (0..BINS).map(|k| re[k].hypot(im[k])).collect();
            run = if stands_out(&sizes, &self.0) { run + 1 } else { 0 };
            frames += 1;
            if run >= GATE_OPEN_FRAMES {
                open += 1;
            }
        }
        open as f32 / frames as f32
    }

    /// The profile as bytes, for saving: each bin as a little-endian `f32`.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        (bytes.len() == BINS * 4).then(|| Self(bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()))
    }

    /// The profile as hexadecimal text, for passing to the player.
    pub fn to_hex(&self) -> String {
        self.to_bytes().iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn from_hex(text: &str) -> Option<Self> {
        let text = text.trim();
        if !text.is_ascii() || text.len() % 2 != 0 {
            return None;
        }
        let bytes: Option<Vec<u8>> = (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect();
        Self::from_bytes(&bytes?)
    }
}

/// Takes the learned noise out of a stream of interleaved samples. The sound comes out one frame
/// (about 23 ms) later than it went in.
pub struct Reducer {
    /// The noise now, per bin.
    noise: Vec<f32>,
    tracker: Tracker,
    channels: usize,
    window: Vec<f32>,
    /// Per channel: samples waiting to be framed, and the overlapping output being added up.
    input: Vec<Vec<f32>>,
    overlap: Vec<Vec<f32>>,
    gains: Vec<f32>,
    gate: f32,
    hold: u32,
    /// Frames in a row that stood out from the noise.
    run: u32,
    sizes: Vec<f32>,
    /// Interleaved samples ready to hand out.
    ready: Vec<f32>,
    re: Vec<Vec<f32>>,
    im: Vec<Vec<f32>>,
}

impl Reducer {
    pub fn new(profile: &Profile, channels: usize) -> Self {
        let channels = channels.max(1);
        Self {
            noise: profile.0.clone(),
            tracker: Tracker::new(&profile.0),
            channels,
            window: window(),
            // Half a frame of silence first, so every sample is covered by two frames.
            input: vec![vec![0.0; HOP]; channels],
            overlap: vec![vec![0.0; FRAME]; channels],
            gains: vec![1.0; BINS],
            gate: 0.0,
            hold: 0,
            run: 0,
            sizes: vec![0.0; BINS],
            ready: Vec::new(),
            re: vec![vec![0.0; FRAME]; channels],
            im: vec![vec![0.0; FRAME]; channels],
        }
    }

    /// The noise being taken out now, per bin: the learned noise, as followed since.
    pub fn noise(&self) -> &[f32] {
        &self.noise
    }

    /// Takes interleaved samples in, and returns those that are ready (as many as went in, over
    /// time).
    pub fn process(&mut self, samples: &[f32]) -> Vec<f32> {
        for frame in samples.chunks_exact(self.channels) {
            for (c, s) in frame.iter().enumerate() {
                self.input[c].push(*s);
            }
        }
        while self.input[0].len() >= FRAME {
            self.frame();
        }
        std::mem::take(&mut self.ready)
    }

    fn frame(&mut self) {
        let n = self.channels;
        for c in 0..n {
            for i in 0..FRAME {
                self.re[c][i] = self.input[c][i] * self.window[i];
                self.im[c][i] = 0.0;
            }
            fft(&mut self.re[c], &mut self.im[c], false);
        }
        // How much to keep of each frequency, from the channels' average against the noise.
        for k in 0..BINS {
            let (mut re, mut im) = (0f32, 0f32);
            for c in 0..n {
                re += self.re[c][k];
                im += self.im[c][k];
            }
            let size = re.hypot(im) / n as f32;
            let keep = (1.0 - OVERSUBTRACT * self.noise[k] / size.max(1e-9)).max(FLOOR);
            self.gains[k] = keep.max(self.gains[k] * RELEASE);
            self.sizes[k] = size;
        }
        // The gate: silence while only noise is left.
        let stood_out = stands_out(&self.sizes, &self.noise);
        self.run = if stood_out { self.run + 1 } else { 0 };
        self.tracker.add(&self.sizes, stood_out, &mut self.noise);
        if self.run >= GATE_OPEN_FRAMES {
            self.hold = GATE_HOLD;
        } else {
            self.hold = self.hold.saturating_sub(1);
        }
        self.gate = if self.hold > 0 { 1.0 } else { self.gate * GATE_FALL };

        for c in 0..n {
            let (re, im) = (&mut self.re[c], &mut self.im[c]);
            for k in 0..BINS {
                let g = self.gains[k] * self.gate;
                re[k] *= g;
                im[k] *= g;
                // The upper half mirrors the lower, as for any real signal.
                if k > 0 && k < FRAME - k {
                    re[FRAME - k] = re[k];
                    im[FRAME - k] = -im[k];
                }
            }
            fft(re, im, true);
            for i in 0..FRAME {
                self.overlap[c][i] += re[i] * self.window[i];
            }
        }
        for i in 0..HOP {
            for c in 0..n {
                self.ready.push(self.overlap[c][i]);
            }
        }
        for c in 0..n {
            self.overlap[c].copy_within(HOP.., 0);
            self.overlap[c][FRAME - HOP..].fill(0.0);
            self.input[c].drain(..HOP);
        }
    }
}

/// Follows each bin's noise: the lowest smoothed level over a sliding window, kept as the lowest
/// of each of several shorter windows.
struct Tracker {
    /// The learned noise's power, for spotting dropouts.
    learned_power: f32,
    average: Vec<f32>,
    smooth: Vec<f32>,
    lowest: Vec<f32>,
    windows: Vec<Vec<f32>>,
    frames: u32,
    next: usize,
}

impl Tracker {
    fn new(learned: &[f32]) -> Self {
        let start: Vec<f32> = learned.iter().map(|n| n / TRACK_BIAS).collect();
        Self {
            learned_power: power(learned),
            average: learned.to_vec(),
            smooth: learned.to_vec(),
            lowest: start.clone(),
            windows: vec![start; TRACK_WINDOWS],
            frames: 0,
            next: 0,
        }
    }

    /// Takes in a frame's bin sizes, and whether something in it stood out from the noise, and
    /// updates `noise`.
    fn add(&mut self, sizes: &[f32], stood_out: bool, noise: &mut [f32]) {
        if power(sizes) < DROPOUT * self.learned_power {
            return;
        }
        if !stood_out {
            for k in 0..BINS {
                self.average[k] = TRACK_AVERAGE * self.average[k] + (1.0 - TRACK_AVERAGE) * sizes[k];
            }
        }
        for k in 0..BINS {
            self.smooth[k] = TRACK_SMOOTHING * self.smooth[k] + (1.0 - TRACK_SMOOTHING) * sizes[k];
            self.lowest[k] = self.lowest[k].min(self.smooth[k]);
        }
        self.frames += 1;
        if self.frames == TRACK_FRAMES {
            self.windows[self.next].copy_from_slice(&self.lowest);
            self.next = (self.next + 1) % TRACK_WINDOWS;
            self.lowest.copy_from_slice(&self.smooth);
            self.frames = 0;
        }
        for k in 0..BINS {
            let lowest = self.windows.iter().map(|w| w[k]).fold(self.lowest[k], f32::min);
            noise[k] = self.average[k].max(TRACK_BIAS * lowest);
        }
    }
}

/// The power of the bins that count.
fn power(sizes: &[f32]) -> f32 {
    sizes[FIRST_BIN..].iter().map(|s| s * s).sum()
}

/// Whether a frame's bin sizes stand out from the noise: many bins clearly above it (music,
/// talking), or one far above it (a single note). Judged bin by bin, not by the frame's total, so
/// that strong noise in a few bins doesn't hide the rest.
fn stands_out(sizes: &[f32], noise: &[f32]) -> bool {
    let mut over = 0;
    for k in FIRST_BIN..BINS {
        if sizes[k] > STANDS_OUT_ONE * noise[k] {
            return true;
        }
        if sizes[k] > OVER * noise[k] {
            over += 1;
        }
    }
    over as f32 > STANDS_OUT_SHARE * (BINS - FIRST_BIN) as f32
}

/// The sine window: its square over two half-overlapping frames adds up to one.
fn window() -> Vec<f32> {
    (0..FRAME).map(|i| (PI * (i as f32 + 0.5) / FRAME as f32).sin()).collect()
}

/// In-place fast Fourier transform of a power-of-two length; `inverse` also divides by the length.
fn fft(re: &mut [f32], im: &mut [f32], inverse: bool) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2;
    while len <= n {
        let angle = sign * 2.0 * PI / len as f32;
        let (wr, wi) = (angle.cos(), angle.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1f32, 0f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                (cr, ci) = (cr * wr - ci * wi, cr * wi + ci * wr);
            }
        }
        len <<= 1;
    }
    if inverse {
        for (r, i) in re.iter_mut().zip(im.iter_mut()) {
            *r /= n as f32;
            *i /= n as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Repeatable noise, like a fan: random samples, smoothed a little.
    fn fan(len: usize, seed: u32, level: f32) -> Vec<f32> {
        let mut state = seed;
        let mut last = 0f32;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let white = (state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                last = 0.7 * last + 0.3 * white;
                last * level
            })
            .collect()
    }

    fn tone(len: usize, hz: f32, level: f32) -> Vec<f32> {
        (0..len).map(|i| (2.0 * PI * hz * i as f32 / 44_100.0).sin() * level).collect()
    }

    fn rms(v: &[f32]) -> f32 {
        (v.iter().map(|s| s * s).sum::<f32>() / v.len() as f32).sqrt()
    }

    #[test]
    fn the_transform_comes_back() {
        let original = fan(FRAME, 1, 1.0);
        let (mut re, mut im) = (original.clone(), vec![0.0; FRAME]);
        fft(&mut re, &mut im, false);
        fft(&mut re, &mut im, true);
        assert!(re.iter().zip(&original).all(|(a, b)| (a - b).abs() < 1e-4));
    }

    #[test]
    fn without_noise_the_sound_passes_unchanged() {
        let quiet = Profile(vec![0.0; BINS]);
        let mut reducer = Reducer::new(&quiet, 1);
        let sound = tone(44_100, 440.0, 0.5);
        let out = reducer.process(&sound);
        // Whole half-frames come out; the rest waits for the next samples.
        assert!(out.len() % HOP == 0 && out.len() + FRAME > sound.len() && out.len() <= sound.len() + HOP);
        // One frame later, the same samples (past the first frame, which starts from silence).
        let delay = HOP;
        for i in FRAME..out.len() {
            assert!((out[i] - sound[i - delay]).abs() < 1e-3, "sample {i}");
        }
    }

    #[test]
    fn the_noise_alone_becomes_silence() {
        let profile = Profile::learn(&fan(44_100 * 3, 1, 0.05)).unwrap();
        let mut reducer = Reducer::new(&profile, 1);
        // Different noise of the same kind, as later in the same room.
        let out = reducer.process(&fan(44_100 * 2, 7, 0.05));
        assert!(rms(&out[44_100..]) < 0.0005, "{}", rms(&out[44_100..]));
    }

    #[test]
    fn music_over_the_noise_comes_through() {
        let profile = Profile::learn(&fan(44_100 * 3, 1, 0.05)).unwrap();
        let mut reducer = Reducer::new(&profile, 2);
        let len = 44_100 * 2;
        let (noise, music) = (fan(len, 9, 0.05), tone(len, 440.0, 0.3));
        let stereo: Vec<f32> = noise.iter().zip(&music).flat_map(|(n, m)| [n + m, n + m]).collect();
        let out = reducer.process(&stereo);
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        // Most of the tone is kept, and far more of it than of the noise.
        let kept = rms(&left[44_100..]) / rms(&music[44_100..]);
        assert!((0.85..1.1).contains(&kept), "{kept}");
        let mut alone = Reducer::new(&profile, 1);
        let residue = rms(&alone.process(&noise)[44_100..]);
        assert!(residue < 0.05 * 0.1, "{residue}");
    }

    #[test]
    fn a_rumble_the_music_doesnt_change_doesnt_hide_it() {
        // Like this tablet's microphone: strong drift below 50 Hz, a fan, and quieter music.
        let len = 44_100 * 3;
        let rumble: Vec<f32> = tone(len, 20.0, 1.0).iter().zip(fan(len, 5, 0.05)).map(|(r, f)| r + f + 0.3).collect();
        let profile = Profile::learn(&rumble).unwrap();
        let music: Vec<f32> = tone(len, 880.0, 0.05).iter().zip(tone(len, 1320.0, 0.03)).map(|(a, b)| a + b).collect();
        let heard: Vec<f32> = tone(len, 20.0, 1.0).iter().zip(fan(len, 6, 0.05)).zip(&music).map(|((r, f), m)| r + f + 0.3 + m).collect();
        let out = Reducer::new(&profile, 1).process(&heard);
        let kept = rms(&out[44_100..]) / rms(&music[44_100..]);
        assert!(kept > 0.5, "{kept}");
    }

    #[test]
    fn music_while_learning_is_noticed() {
        let quiet = fan(44_100 * 3, 1, 0.05);
        let profile = Profile::learn(&quiet).unwrap();
        assert!(profile.unsteady(&quiet) < 0.05, "{}", profile.unsteady(&quiet));
        // Sounds coming and going over the fan: sixteen pitches 200 Hz apart (so they don't share
        // bins), a tenth of a second each.
        let mut busy = fan(44_100 * 3, 2, 0.05);
        for (i, s) in busy.iter_mut().enumerate() {
            let hz = 300.0 + 200.0 * ((i / 4_410) % 16) as f32;
            *s += (2.0 * PI * hz * i as f32 / 44_100.0).sin() * 0.3;
        }
        let profile = Profile::learn(&busy).unwrap();
        assert!(profile.unsteady(&busy) > 0.3, "{}", profile.unsteady(&busy));
    }

    #[test]
    fn profiles_keep_their_values() {
        let profile = Profile::learn(&fan(FRAME * 8, 3, 0.1)).unwrap();
        assert_eq!(Profile::from_bytes(&profile.to_bytes()), Some(profile.clone()));
        assert_eq!(Profile::from_hex(&profile.to_hex()), Some(profile.clone()));
        assert_eq!(Profile::from_hex("zz"), None);
        assert_eq!(Profile::learn(&[0.0; FRAME]), None);
    }
}
