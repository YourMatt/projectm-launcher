//! The microphones that can be chosen, and a level meter for one of them.

use libpulse_binding::def::BufferAttr;
use libpulse_binding::sample::{Format, Spec};
use libpulse_binding::stream::Direction;
use libpulse_simple_binding::Simple;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// What gain is saved under when no particular microphone is chosen: the default input.
pub const DEFAULT_INPUT: &str = "@DEFAULT_SOURCE@";

/// The level meter's lowest reading, in dB below full scale.
pub const METER_FLOOR_DB: f64 = -50.0;
/// Below this the microphone picks up too little.
pub const QUIET_DB: f64 = -30.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Microphone {
    /// The PulseAudio source name, which the player is given.
    pub name: String,
    /// What the user sees.
    pub description: String,
}

/// The connected microphones, as PipeWire lists them. Empty if that can't be read.
pub fn list() -> Vec<Microphone> {
    Command::new("pw-dump")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| parse(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default()
}

fn parse(json: &str) -> Vec<Microphone> {
    let Ok(serde_json::Value::Array(objects)) = serde_json::from_str(json) else { return Vec::new() };
    objects
        .iter()
        .filter_map(|object| {
            let props = object.get("info")?.get("props")?;
            if props.get("media.class")?.as_str()? != "Audio/Source" {
                return None;
            }
            let name = props.get("node.name")?.as_str()?.to_owned();
            let description = ["node.description", "node.nick"]
                .iter()
                .find_map(|key| props.get(*key).and_then(|v| v.as_str()))
                .unwrap_or(&name)
                .to_owned();
            Some(Microphone { name, description })
        })
        .collect()
}

/// The key the gain of `microphone` (`None` for the default input) is saved under.
pub fn gain_key(microphone: Option<&str>) -> &str {
    microphone.unwrap_or(DEFAULT_INPUT)
}

/// The sample multiplier for a gain in dB.
pub fn gain_factor(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// A peak level in dB below full scale, never below the meter's floor.
pub fn level_db(peak: f64) -> f64 {
    if peak <= 0.0 { METER_FLOOR_DB } else { (20.0 * peak.log10()).max(METER_FLOOR_DB) }
}

/// Listens to a microphone on its own thread for as long as it is kept, and reports the loudest
/// sample since it was last asked.
pub struct Meter {
    stop: Arc<AtomicBool>,
    /// The bits of the loudest sample's size; positive floats order like their bits.
    peak: Arc<AtomicU32>,
    error: Arc<Mutex<Option<String>>>,
}

impl Meter {
    /// `source` is a PulseAudio source name; `None` for the default input.
    pub fn start(source: Option<String>) -> Self {
        let meter = Self {
            stop: Arc::default(),
            peak: Arc::default(),
            error: Arc::default(),
        };
        let (stop, peak, error) = (meter.stop.clone(), meter.peak.clone(), meter.error.clone());
        let started = std::thread::Builder::new().name("level-meter".into()).spawn(move || {
            if let Err(e) = listen(source.as_deref(), &stop, &peak) {
                *error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
            }
        });
        if let Err(e) = started {
            *meter.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e.to_string());
        }
        meter
    }

    /// The loudest sample since the last call, from 0 to 1 and beyond when clipping.
    pub fn take_peak(&self) -> f64 {
        f64::from(f32::from_bits(self.peak.swap(0, Ordering::Relaxed)))
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        // The thread notices after its next read, about 12 ms later.
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn listen(source: Option<&str>, stop: &AtomicBool, peak: &AtomicU32) -> Result<(), String> {
    const FRAMES: u32 = 512;
    let spec = Spec { format: Format::F32le, channels: 1, rate: 44_100 };
    let bytes = FRAMES * 4;
    let attr = BufferAttr { maxlength: u32::MAX, tlength: u32::MAX, prebuf: u32::MAX, minreq: u32::MAX, fragsize: bytes };
    let pa = Simple::new(None, "ProjectM Launcher", Direction::Record, source, "Level meter", &spec, None, Some(&attr))
        .map_err(|e| format!("{e}"))?;
    let mut buf = vec![0u8; bytes as usize];
    while !stop.load(Ordering::Relaxed) {
        pa.read(&mut buf).map_err(|e| format!("{e}"))?;
        let loudest = buf
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]).abs())
            .filter(|s| s.is_finite())
            .fold(0.0f32, f32::max);
        peak.fetch_max(loudest.to_bits(), Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_sources_from_pw_dump() {
        let json = r#"[
            {"id": 1, "type": "PipeWire:Interface:Node", "info": {"props": {
                "media.class": "Audio/Source", "node.name": "alsa_input.built_in", "node.description": "Built-in Audio"}}},
            {"id": 2, "info": {"props": {"media.class": "Audio/Sink", "node.name": "alsa_output", "node.description": "Speakers"}}},
            {"id": 3, "info": {"props": {"media.class": "Audio/Source", "node.name": "usb_mic", "node.nick": "USB Mic"}}},
            {"id": 4, "info": null},
            {"id": 5}
        ]"#;
        assert_eq!(parse(json), [
            Microphone { name: "alsa_input.built_in".into(), description: "Built-in Audio".into() },
            Microphone { name: "usb_mic".into(), description: "USB Mic".into() },
        ]);
        assert!(parse("not json").is_empty());
    }

    #[test]
    fn levels_and_gain() {
        assert_eq!(level_db(1.0), 0.0);
        assert!((level_db(0.1) + 20.0).abs() < 1e-9);
        assert_eq!(level_db(0.0), METER_FLOOR_DB);
        assert_eq!(level_db(1e-9), METER_FLOOR_DB);
        assert!((gain_factor(20.0) - 10.0).abs() < 1e-9);
        assert_eq!(gain_factor(0.0), 1.0);
        assert_eq!(gain_key(None), DEFAULT_INPUT);
        assert_eq!(gain_key(Some("usb_mic")), "usb_mic");
    }
}
