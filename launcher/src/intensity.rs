//! Measures how intense a preview clip is, as calibrated in the spec (F6).

use projectm_inventory::IntensityMeasures;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};

const FPS: usize = 30;
/// The first second is skipped, while the preset settles.
const SKIPPED_FRAMES: usize = FPS;
/// A whole-frame brightness jump this large (of 255) is half of a flash.
const FLASH_JUMP: f32 = 25.5;
/// A jump and the opposite one within this many frames make a flash.
const FLASH_WINDOW: usize = FPS / 3;

/// Reads a clip of the given size with ffmpeg. Takes a fraction of a second.
pub fn measure(clip: &Path, size: (u32, u32)) -> io::Result<IntensityMeasures> {
    let (width, height) = measuring_size(size);
    let mut ffmpeg = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "quiet", "-i"])
        .arg(clip)
        .args(["-an", "-vf", &format!("fps={FPS},scale={width}:{height}:flags=area")])
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut frames = ffmpeg.stdout.take().expect("stdout is piped");
    let mut meter = Meter::default();
    let mut frame = vec![0; width * height * 3];
    let mut n = 0;
    while frames.read_exact(&mut frame).is_ok() {
        n += 1;
        if n > SKIPPED_FRAMES {
            meter.add(&frame);
        }
    }
    let status = ffmpeg.wait()?;
    match meter.finish() {
        Some(measures) if status.success() => Ok(measures),
        _ => Err(io::Error::other(format!("{}: the clip can't be read", clip.display()))),
    }
}

/// About as many pixels as the calibration's 160x90, in the clip's own shape.
fn measuring_size((width, height): (u32, u32)) -> (usize, usize) {
    let scale = (160.0 * 90.0 / (f64::from(width) * f64::from(height))).sqrt();
    let even = |side: u32| ((f64::from(side) * scale / 2.0).round() as usize * 2).max(2);
    (even(width), even(height))
}

#[derive(Default)]
struct Meter {
    previous_luma: Vec<f32>,
    previous_color: [f64; 3],
    brightness: Vec<f32>,
    color_change: f64,
    motion: f64,
}

impl Meter {
    fn add(&mut self, rgb: &[u8]) {
        let pixels = (rgb.len() / 3) as f64;
        let mut color = [0.0; 3];
        let luma: Vec<f32> = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[r, g, b]| {
                color[0] += f64::from(r);
                color[1] += f64::from(g);
                color[2] += f64::from(b);
                0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)
            })
            .collect();
        let color = color.map(|sum| sum / pixels);
        if !self.brightness.is_empty() {
            let distance = color.iter().zip(self.previous_color).map(|(a, b)| (a - b).powi(2)).sum::<f64>();
            self.color_change += distance.sqrt();
            let moved = luma.iter().zip(&self.previous_luma).map(|(a, b)| f64::from((a - b).abs())).sum::<f64>();
            self.motion += moved / pixels;
        }
        self.brightness.push((luma.iter().map(|&l| f64::from(l)).sum::<f64>() / pixels) as f32);
        self.previous_luma = luma;
        self.previous_color = color;
    }

    /// `None` with fewer than two frames.
    fn finish(self) -> Option<IntensityMeasures> {
        let frames = self.brightness.len();
        let changes = frames.checked_sub(1).filter(|&n| n > 0)? as f64;
        Some(IntensityMeasures {
            color_change: self.color_change / changes,
            motion: self.motion / changes,
            flashes_per_s: flashes(&self.brightness) as f64 / (frames as f64 / FPS as f64),
        })
    }
}

/// Counts pairs of opposite brightness jumps in quick succession.
fn flashes(brightness: &[f32]) -> usize {
    let mut jumps = Vec::new();
    let mut i = 0;
    while i < brightness.len() {
        let end = brightness.len().min(i + FLASH_WINDOW + 1);
        match (i + 1..end).find(|&j| (brightness[j] - brightness[i]).abs() >= FLASH_JUMP) {
            Some(j) => {
                jumps.push((j, brightness[j] > brightness[i]));
                i = j;
            }
            None => i += 1,
        }
    }
    let mut count = 0;
    let mut k = 0;
    while k + 1 < jumps.len() {
        let ((first, up), (second, up_again)) = (jumps[k], jumps[k + 1]);
        if up != up_again && second - first <= FLASH_WINDOW {
            count += 1;
            k += 2;
        } else {
            k += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measuring_sizes_match_the_spec() {
        assert_eq!(measuring_size((320, 180)), (160, 90));
        assert_eq!(measuring_size((600, 400)), (146, 98));
        assert_eq!(measuring_size((3600, 50)).1, 14);
    }

    #[test]
    fn counts_flashes() {
        let mut brightness = vec![10.0; 60];
        assert_eq!(flashes(&brightness), 0);
        for start in [5, 25, 45] {
            brightness[start..start + 3].fill(200.0);
        }
        assert_eq!(flashes(&brightness), 3);
        // Going up and staying there is no flash.
        assert_eq!(flashes(&[vec![10.0; 20], vec![200.0; 20]].concat()), 0);
    }

    #[test]
    fn measures_a_made_up_clip() {
        let mut meter = Meter::default();
        for level in [0u8, 10, 0, 10] {
            meter.add(&[level; 300]);
        }
        let m = meter.finish().unwrap();
        assert!((m.motion - 10.0).abs() < 1e-3, "{m:?}");
        assert!((m.color_change - 10.0 * 3f64.sqrt()).abs() < 1e-3, "{m:?}");
        assert_eq!(m.flashes_per_s, 0.0);
    }
}
