//! How long an inventory will take and how much space it needs, and how to word it.

use gtk::glib;

/// Measured on the tablet: pixels per frame, seconds to render a preview, and bytes of its clip and
/// thumbnail together. Time grows faster than the pixel count, so no single rate fits.
const MEASURED: [(f64, f64, f64); 5] = [
    (320.0 * 180.0, 2.2, 350e3),
    (600.0 * 400.0, 3.6, 970e3),
    (1200.0 * 800.0, 9.0, 2.9e6),
    (1920.0 * 1280.0, 30.0, 6.8e6),
    (3600.0 * 3600.0, 210.0, 11e6),
];

/// The performance profile is always measured at full resolution.
const PROFILE_SECONDS: f64 = 3.5;

/// Kept free on the drive, on top of a 10% margin.
const RESERVE_BYTES: f64 = 1e9;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    pub seconds: f64,
    pub bytes: f64,
}

impl Estimate {
    pub fn new(presets: u64, (width, height): (u32, u32)) -> Self {
        let (seconds, bytes) = per_preview(f64::from(width) * f64::from(height));
        let presets = presets as f64;
        Self { seconds: presets * (seconds + PROFILE_SECONDS), bytes: presets * bytes }
    }

    /// Rendering the previews again: the performance profiles are kept, since they don't depend on
    /// the preview size or audio.
    pub fn previews_only(presets: u64, (width, height): (u32, u32)) -> Self {
        let (seconds, bytes) = per_preview(f64::from(width) * f64::from(height));
        let presets = presets as f64;
        Self { seconds: presets * seconds, bytes: presets * bytes }
    }

    /// How much more free space is needed before the previews fit; 0 if they do.
    pub fn missing_bytes(&self, free: f64) -> f64 {
        (self.bytes * 1.1 + RESERVE_BYTES - free).max(0.0)
    }
}

/// Interpolates between the measured sizes. Smaller ones count as the smallest measured, since
/// starting the renderer takes most of the time there.
fn per_preview(pixels: f64) -> (f64, f64) {
    let pixels = pixels.clamp(MEASURED[0].0, MEASURED[MEASURED.len() - 1].0);
    let i = MEASURED.iter().rposition(|m| m.0 <= pixels).unwrap_or(0).min(MEASURED.len() - 2);
    let (a, b) = (MEASURED[i], MEASURED[i + 1]);
    let t = (pixels / a.0).ln() / (b.0 / a.0).ln();
    let between = |a: f64, b: f64| a * (b / a).powf(t);
    (between(a.1, b.1), between(a.2, b.2))
}

/// "40 min", "28 h" or "5 days".
pub fn duration(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round().max(1.0);
    let hours = (seconds / 3600.0).round();
    if minutes < 60.0 {
        format!("{minutes} min")
    } else if hours < 48.0 {
        format!("{hours} h")
    } else {
        format!("{} days", (seconds / 86400.0).round())
    }
}

/// "350 MB", "5.2 GB" or "14 GB".
pub fn size(bytes: f64) -> String {
    let gb = bytes / 1e9;
    if bytes < 999.5e6 {
        format!("{} MB", (bytes / 1e6).ceil())
    } else if gb < 9.95 {
        format!("{gb:.1} GB")
    } else {
        format!("{gb:.0} GB")
    }
}

/// When something ends: "at 7:11am" (today), "tomorrow at 7:11am", "Thursday at 7:11am", or
/// "January 22 at 7:11am" once the day of the week would be ambiguous.
pub fn finish(now: &glib::DateTime, seconds: f64) -> Option<String> {
    let moment = moment(now, &now.add_seconds(seconds).ok()?)?;
    Some(moment.strip_prefix("today ").map(Into::into).unwrap_or(moment))
}

/// "today at 7:11am", and likewise for other days in the past or future.
pub fn moment(now: &glib::DateTime, time: &glib::DateTime) -> Option<String> {
    let midnight = |t: &glib::DateTime| glib::DateTime::from_utc(t.year(), t.month(), t.day_of_month(), 0, 0, 0.0).ok();
    let days = midnight(time)?.difference(&midnight(now)?).as_days();
    let day = match days {
        0 => "today".into(),
        1 => "tomorrow".into(),
        -1 => "yesterday".into(),
        -6..=6 => time.format("%A").ok()?,
        _ => time.format("%B %-e").ok()?,
    };
    let hour = (time.hour() + 11) % 12 + 1;
    Some(format!("{day} at {hour}:{:02}{}", time.minute(), if time.hour() < 12 { "am" } else { "pm" }))
}

/// Makes the first letter a capital.
pub fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |first| first.to_uppercase().chain(chars).collect())
}

/// "13,984".
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "1 preset", "13,984 presets".
pub fn counted(n: u64, noun: &str) -> String {
    format!("{} {noun}{}", thousands(n), if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_read_naturally() {
        assert_eq!([0, 1, 13_984].map(|n| counted(n, "preset")), ["0 presets", "1 preset", "13,984 presets"]);
    }

    #[test]
    fn matches_the_measurements() {
        let e = Estimate::new(13_984, (600, 400));
        assert_eq!((duration(e.seconds), size(e.bytes)), ("28 h".into(), "14 GB".into()));
        for (pixels, seconds, bytes) in MEASURED {
            let (s, b) = per_preview(pixels);
            assert!((s - seconds).abs() < 1e-6 && (b - bytes).abs() < 1.0, "{pixels}");
        }
        let (s, _) = per_preview(500_000.0);
        assert!(3.6 < s && s < 9.0);
        assert_eq!(per_preview(2500.0), (2.2, 350e3));
    }

    #[test]
    fn leaves_room_on_the_drive() {
        let e = Estimate { seconds: 0.0, bytes: 10e9 };
        assert_eq!(e.missing_bytes(12e9), 0.0);
        assert!((e.missing_bytes(11e9) - 1e9).abs() < 1.0);
    }

    #[test]
    fn wording() {
        assert_eq!([10.0, 3000.0, 3600.0, 5.2 * 86400.0].map(duration), ["1 min", "50 min", "1 h", "5 days"]);
        assert_eq!([0.2e6, 350e6, 5.21e9, 77.4e9].map(size), ["1 MB", "350 MB", "5.2 GB", "77 GB"]);
        assert_eq!([0, 999, 1000, 13_984, 1_000_000].map(thousands), ["0", "999", "1,000", "13,984", "1,000,000"]);
    }

    #[test]
    fn finish_times() {
        // A Saturday.
        let now = glib::DateTime::from_utc(2026, 12, 19, 9, 5, 0.0).unwrap();
        let at = |hours: f64| finish(&now, hours * 3600.0).unwrap();
        assert_eq!(at(1.0), "at 10:05am");
        assert_eq!(at(3.0), "at 12:05pm");
        assert_eq!(at(15.0), "tomorrow at 12:05am");
        assert_eq!(at(28.0), "tomorrow at 1:05pm");
        assert_eq!(at(48.0), "Monday at 9:05am");
        assert_eq!(at(24.0 * 14.0), "January 2 at 9:05am");
        let past = |hours: f64| moment(&now, &now.add_seconds(-hours * 3600.0).unwrap()).unwrap();
        assert_eq!(past(1.0), "today at 8:05am");
        assert_eq!(past(10.0), "yesterday at 11:05pm");
        assert_eq!(past(48.0), "Thursday at 9:05am");
        assert_eq!(capitalized("tomorrow"), "Tomorrow");
    }
}
