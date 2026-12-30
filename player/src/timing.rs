//! Live frame timings for the performance footer: frames per second, the CPU time projectM's
//! frame takes on this thread, and the GPU time it takes, measured the same way as the
//! renderer's cost profiles (so the numbers can be compared with the details card).
//!
//! GPU times come from timestamp queries read a few frames later, once the GPU has finished
//! them, so measuring never makes the player wait for the GPU.

use glow::HasContext;
use std::time::{Duration, Instant};

/// Query pairs in flight: a result is read about this many frames after it was recorded.
const IN_FLIGHT: usize = 4;
/// How often the averages shown are renewed.
pub const SHOW_EVERY: Duration = Duration::from_millis(500);

/// This thread's CPU time in seconds.
pub fn thread_cpu_seconds() -> f64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    ts.tv_sec as f64 + ts.tv_nsec as f64 * 1e-9
}

/// Averages over the last period, `None` where there was nothing to measure.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    pub fps: Option<f64>,
    pub cpu_ms: Option<f64>,
    pub gpu_ms: Option<f64>,
}

pub struct Timings {
    /// Start and end timestamp queries, used in turn; `pending` marks those awaiting a result.
    queries: Vec<(glow::Query, glow::Query)>,
    pending: Vec<bool>,
    next: usize,
    cpu_start: f64,
    since: Instant,
    frames: u32,
    cpu: (f64, u32),
    gpu: (f64, u32),
    shown: Shown,
}

impl Timings {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        let mut queries = Vec::with_capacity(IN_FLIGHT);
        for _ in 0..IN_FLIGHT {
            queries.push(unsafe { (gl.create_query()?, gl.create_query()?) });
        }
        Ok(Self {
            queries,
            pending: vec![false; IN_FLIGHT],
            next: 0,
            cpu_start: 0.0,
            since: Instant::now(),
            frames: 0,
            cpu: (0.0, 0),
            gpu: (0.0, 0),
            shown: Shown::default(),
        })
    }

    /// Before projectM's frame.
    pub fn begin(&mut self, gl: &glow::Context) {
        // The oldest pair is reused; if its result still isn't in, it's dropped.
        self.collect(gl);
        self.pending[self.next] = false;
        unsafe { gl.query_counter(self.queries[self.next].0, glow::TIMESTAMP) };
        self.cpu_start = thread_cpu_seconds();
    }

    /// After projectM's frame.
    pub fn end(&mut self, gl: &glow::Context) {
        self.cpu.0 += (thread_cpu_seconds() - self.cpu_start) * 1e3;
        self.cpu.1 += 1;
        unsafe { gl.query_counter(self.queries[self.next].1, glow::TIMESTAMP) };
        self.pending[self.next] = true;
        self.next = (self.next + 1) % IN_FLIGHT;
    }

    /// After each frame is shown.
    pub fn frame_shown(&mut self) {
        self.frames += 1;
    }

    /// Forgets the current period, after a pause, so the time spent paused isn't counted.
    pub fn restart(&mut self) {
        self.since = Instant::now();
        self.frames = 0;
        self.cpu = (0.0, 0);
        self.gpu = (0.0, 0);
    }

    /// The averages to show, renewed every `SHOW_EVERY`.
    pub fn shown(&mut self) -> Shown {
        let elapsed = self.since.elapsed();
        if elapsed >= SHOW_EVERY {
            let average = |(sum, n): (f64, u32)| (n > 0).then(|| sum / n as f64);
            self.shown = Shown {
                fps: (self.frames > 0).then(|| self.frames as f64 / elapsed.as_secs_f64()),
                cpu_ms: average(self.cpu),
                gpu_ms: average(self.gpu),
            };
            self.restart();
        }
        self.shown
    }

    /// Reads every finished query pair.
    fn collect(&mut self, gl: &glow::Context) {
        for i in 0..IN_FLIGHT {
            if !self.pending[i] {
                continue;
            }
            let (start, end) = self.queries[i];
            let ready = unsafe { gl.get_query_parameter_u32(end, glow::QUERY_RESULT_AVAILABLE) } != 0;
            if !ready {
                continue;
            }
            let read = |q| {
                let mut t = 0u64;
                unsafe { gl.get_query_parameter_u64_with_offset(q, glow::QUERY_RESULT, &mut t as *mut u64 as usize) };
                t
            };
            let (t0, t1) = (read(start), read(end));
            self.pending[i] = false;
            // This GPU occasionally reports an implausible value; leave those out.
            if t1 >= t0 && t1 - t0 < 10_000_000_000 {
                self.gpu.0 += (t1 - t0) as f64 / 1e6;
                self.gpu.1 += 1;
            }
        }
    }

    pub fn delete(self, gl: &glow::Context) {
        for (a, b) in self.queries {
            unsafe {
                gl.delete_query(a);
                gl.delete_query(b);
            }
        }
    }
}

/// The footer's values: whole frames per second, and milliseconds to one decimal.
pub fn format(shown: &Shown) -> [String; 3] {
    let ms = |v: Option<f64>| v.map_or("–".to_string(), |v| format!("{v:.1} ms"));
    [shown.fps.map_or("–".to_string(), |v| format!("{}", v.round() as i64)), ms(shown.cpu_ms), ms(shown.gpu_ms)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_footer() {
        let s = Shown { fps: Some(59.6), cpu_ms: Some(4.24), gpu_ms: None };
        assert_eq!(format(&s), ["60", "4.2 ms", "–"]);
        assert_eq!(format(&Shown::default()), ["–", "–", "–"]);
    }
}
