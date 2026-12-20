//! The filmstrip of finished presets, newest first. Tiles in view play their preview clips.

use crate::widgets::{column, framed, label};
use gtk::prelude::*;
use gtk::{gdk, glib};
use projectm_inventory::{Broken, Preset};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

const TILES: usize = 30;
/// Size and distance of the tiles, in the design's pixels divided by 1.5 (see style.css).
const TILE: (i32, i32) = (220, 147);
const GAP: i32 = 19;
/// Clips are decoded at the size they have on the tablet's screen.
const DECODED: (usize, usize) = (330, 220);
const FRAME_TIME: Duration = Duration::from_nanos(1_000_000_000 / 30);
/// The strip goes back to the newest preset once it hasn't been touched for this long.
const IDLE: Duration = Duration::from_secs(10);

pub struct Filmstrip {
    pub widget: gtk::ScrolledWindow,
    row: gtk::Box,
    tiles: RefCell<VecDeque<Rc<Tile>>>,
    /// Finished while the user was looking at older ones, oldest first.
    waiting: RefCell<Vec<Preset>>,
    touched: Cell<Option<Instant>>,
    playing: Cell<bool>,
}

impl Filmstrip {
    /// `finished` has the newest preset first.
    pub fn new(finished: &[Preset]) -> Rc<Self> {
        let row = gtk::Box::builder().spacing(GAP).css_classes(["film"]).build();
        let widget = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&row)
            .build();
        let this = Rc::new(Self {
            widget,
            row,
            tiles: RefCell::default(),
            waiting: RefCell::default(),
            touched: Cell::new(None),
            playing: Cell::new(true),
        });
        for preset in finished.iter().take(TILES).rev() {
            this.insert(preset);
        }
        let position = this.widget.hadjustment();
        position.connect_value_changed(glib::clone!(
            #[weak]
            this,
            move |_| {
                this.touched.set(Some(Instant::now()));
                this.update_playing();
            }
        ));
        position.connect_changed(glib::clone!(
            #[weak]
            this,
            move |_| this.update_playing()
        ));
        let weak = Rc::downgrade(&this);
        glib::timeout_add_seconds_local(1, move || {
            let Some(this) = weak.upgrade() else { return glib::ControlFlow::Break };
            this.show_waiting();
            this.update_playing();
            glib::ControlFlow::Continue
        });
        this
    }

    /// Adds a finished preset at the start, or a little later if the user is looking at others.
    pub fn add(&self, preset: Preset) {
        self.waiting.borrow_mut().push(preset);
        self.show_waiting();
    }

    /// Shows the presets that are waiting, unless the user is looking at others.
    fn show_waiting(&self) {
        let position = self.widget.hadjustment();
        let browsing = position.value() > 1.0 && self.touched.get().is_some_and(|t| t.elapsed() < IDLE);
        if browsing || self.waiting.borrow().is_empty() {
            return;
        }
        for preset in self.waiting.take() {
            self.insert(&preset);
        }
        position.set_value(0.0);
        self.update_playing();
    }

    /// Whether clips may play at all.
    pub fn set_playing(&self, playing: bool) {
        if self.playing.replace(playing) != playing {
            self.update_playing();
        }
    }

    fn insert(&self, preset: &Preset) {
        let tile = Tile::new(preset);
        self.row.prepend(&tile.widget);
        let mut tiles = self.tiles.borrow_mut();
        tiles.push_front(tile);
        if tiles.len() > TILES
            && let Some(last) = tiles.pop_back()
        {
            self.row.remove(&last.widget);
        }
    }

    fn update_playing(&self) {
        let position = self.widget.hadjustment();
        let (left, right) = (position.value(), position.value() + position.page_size());
        let playing = self.playing.get() && self.on_screen();
        for (i, tile) in self.tiles.borrow().iter().enumerate() {
            let x = f64::from(i as i32 * (TILE.0 + GAP));
            let in_view = x < right && x + f64::from(TILE.0) > left;
            tile.set_playing(in_view && playing);
        }
    }

    /// Whether the page is scrolled to where any of the strip can be seen.
    fn on_screen(&self) -> bool {
        let Some(root) = self.widget.root() else { return false };
        self.widget.compute_bounds(&root).is_some_and(|b| b.y() < root.height() as f32 && b.y() + b.height() > 0.0)
    }
}

struct Tile {
    widget: gtk::Box,
    picture: gtk::Picture,
    clip: Option<PathBuf>,
    playback: RefCell<Option<gtk::TickCallbackId>>,
}

impl Tile {
    fn new(preset: &Preset) -> Rc<Self> {
        let files = preset.preview.as_ref().and_then(|p| p.files.as_ref());
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        if let Some(files) = files {
            picture.set_paintable(gdk::Texture::from_filename(&files.thumb).ok().as_ref());
        }
        let frame = framed(&picture, TILE);
        if let Some(broken) = preset.broken() {
            let badge = label(broken_text(broken), "badge");
            badge.add_css_class("problem");
            badge.set_halign(gtk::Align::Start);
            badge.set_valign(gtk::Align::Start);
            frame.add_overlay(&badge);
        }

        let name = label(&preset.name, "film-name");
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        name.set_max_width_chars(1);
        let widget = column(9, "tile");
        widget.set_width_request(TILE.0);
        widget.append(&frame);
        widget.append(&name);
        Rc::new(Self { widget, picture, clip: files.map(|f| f.clip.clone()), playback: RefCell::default() })
    }

    fn set_playing(&self, playing: bool) {
        let Some(clip) = &self.clip else { return };
        if !playing {
            // Stays on the last frame shown.
            if let Some(playback) = self.playback.take() {
                playback.remove();
            }
        } else if self.playback.borrow().is_none()
            && let Some(decoder) = Decoder::new(clip)
        {
            // Frames are only taken while the picture is being drawn, and the decoder waits when
            // they aren't. So nothing is decoded while the window is hidden or the screen is off.
            let shown = Cell::new(None::<Instant>);
            let playback = self.picture.add_tick_callback(move |picture, _| {
                let now = Instant::now();
                if shown.get().is_none_or(|last| now - last >= FRAME_TIME)
                    && let Some(frame) = decoder.next()
                {
                    // Keeps the pace even, but doesn't catch up after a pause.
                    let on_time = shown.get().map(|last| last + FRAME_TIME).filter(|t| now - *t < FRAME_TIME);
                    shown.set(Some(on_time.unwrap_or(now)));
                    picture.set_paintable(Some(&frame));
                }
                glib::ControlFlow::Continue
            });
            self.playback.replace(Some(playback));
        }
    }
}

/// Decodes a clip over and over with ffmpeg, a few frames ahead.
///
/// GTK's own video player can't be used: see [`crate::audio::play`].
struct Decoder {
    ffmpeg: Child,
    frames: Receiver<Vec<u8>>,
}

impl Decoder {
    fn new(clip: &Path) -> Option<Self> {
        let (width, height) = DECODED;
        let fill = format!(
            "scale={width}:{height}:force_original_aspect_ratio=increase:flags=bilinear,crop={width}:{height}"
        );
        let mut ffmpeg = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "quiet", "-threads", "1", "-stream_loop", "-1", "-i"])
            .arg(clip)
            .args(["-an", "-vf", &fill, "-r", "30", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let mut output = ffmpeg.stdout.take()?;
        let (sender, frames) = sync_channel(2);
        thread::spawn(move || {
            let mut frame = vec![0; width * height * 3];
            while output.read_exact(&mut frame).is_ok() && sender.send(frame.clone()).is_ok() {}
        });
        Some(Self { ffmpeg, frames })
    }

    /// The next frame, if it is ready.
    fn next(&self) -> Option<gdk::MemoryTexture> {
        let frame = glib::Bytes::from_owned(self.frames.try_recv().ok()?);
        let (width, height) = DECODED;
        Some(gdk::MemoryTexture::new(width as i32, height as i32, gdk::MemoryFormat::R8g8b8, &frame, width * 3))
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.ffmpeg.kill();
        let _ = self.ffmpeg.wait();
    }
}

fn broken_text(broken: Broken) -> &'static str {
    match broken {
        Broken::LoadFailed => "Failed to load",
        Broken::Crashed => "Crashed",
        Broken::TimedOut => "Took too long",
        Broken::PresetError => "Has errors",
        Broken::Black => "Black",
    }
}
