//! Reads the standard WAV into interleaved stereo f32 (-1..1) at its native sample rate.

use std::path::Path;

pub struct Audio {
    /// Interleaved left/right samples.
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

impl Audio {
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }
    pub fn duration(&self) -> f64 {
        self.frames() as f64 / self.sample_rate as f64
    }
}

pub fn read_wav(path: &Path) -> Result<Audio, String> {
    let mut reader = hound::WavReader::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    if channels == 0 {
        return Err(format!("{}: no audio channels", path.display()));
    }
    let mono: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>()
        }
    }
    .map_err(|e| format!("{}: {e}", path.display()))?;

    // Mono is duplicated to both sides; beyond two channels, only the first two are used.
    let samples = mono
        .chunks_exact(channels)
        .flat_map(|frame| [frame[0], *frame.get(1).unwrap_or(&frame[0])])
        .collect();
    Ok(Audio { samples, sample_rate: spec.sample_rate })
}
