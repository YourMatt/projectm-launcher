//! The filmstrip of finished presets, newest first. Tiles in view play their preview clips.

use crate::widgets::{column, framed, label};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib};
use projectm_inventory::Preset;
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
/// At rest, the first tile is this far in from the card's edge, in line with the card's heading.
const INSET: f64 = 21.33;
/// Tiles are cut off this far in from the card's edges. A new tile waits a gap's width before
/// the first one, so a tile at rest a little further in can have it wait there unseen.
const EDGE: f64 = INSET - GAP as f64;
/// Clips are decoded at the size they have on the tablet's screen.
const DECODED: (usize, usize) = (330, 220);
pub const FRAME_TIME: Duration = Duration::from_nanos(1_000_000_000 / 30);
/// The strip's speed is the distance still to go divided by this. So it keeps about this many
/// seconds' worth of presets in hand, and runs steadily between them.
const LAG: f64 = 16.0;
/// How slowly the speed follows: the time it takes to get most of the way to a new speed.
const EASE: f64 = 8.0;
/// Near the end of the distance it slows down to stop gently, over about this long.
const BRAKE: f64 = 3.0;
/// Pixels per second.
const MAX_SPEED: f64 = 150.0;

/// The filmstrip: newest preset first, moving to the right as new ones come in at the start,
/// and dropping those that have gone off the end. Presets finished meanwhile wait out of view
/// until there is room, so the strip never jumps. It can't be scrolled by hand.
pub struct Filmstrip {
    pub widget: Conveyor,
    tiles: RefCell<VecDeque<Rc<Tile>>>,
    /// Finished but not on the strip yet, oldest first.
    waiting: RefCell<VecDeque<Preset>>,
    /// Pixels per second, to the right.
    speed: Cell<f64>,
    playing: Cell<bool>,
}

impl Filmstrip {
    /// `finished` has the newest preset first.
    pub fn new(finished: &[Preset]) -> Rc<Self> {
        let widget: Conveyor = glib::Object::new();
        widget.add_css_class("film");
        let this = Rc::new(Self {
            widget,
            tiles: RefCell::default(),
            waiting: RefCell::default(),
            speed: Cell::default(),
            playing: Cell::new(true),
        });
        for preset in finished.iter().take(TILES).rev() {
            this.insert(preset);
        }
        this.widget.set_offset(0.0);

        let last = Cell::new(None::<i64>);
        let weak = Rc::downgrade(&this);
        this.widget.add_tick_callback(move |_, clock| {
            let Some(this) = weak.upgrade() else { return glib::ControlFlow::Break };
            let now = clock.frame_time();
            // Not more than a tenth of a second at once, after the window was hidden.
            let seconds = last.replace(Some(now)).map_or(0.0, |last| ((now - last) as f64 / 1e6).clamp(0.0, 0.1));
            this.advance(seconds);
            this.drop_passed();
            this.update_playing();
            glib::ControlFlow::Continue
        });
        this
    }

    /// Adds a finished preset. It comes into view at the start as the strip moves on.
    pub fn add(&self, preset: Preset) {
        let mut waiting = self.waiting.borrow_mut();
        waiting.push_back(preset);
        // More than fit on the strip would only pass through.
        while waiting.len() > TILES {
            waiting.pop_front();
        }
    }

    /// Whether clips may play at all.
    pub fn set_playing(&self, playing: bool) {
        if self.playing.replace(playing) != playing {
            self.update_playing();
        }
    }

    /// Moves the strip on by the time since the last frame.
    fn advance(&self, seconds: f64) {
        if seconds <= 0.0 {
            return;
        }
        // What is still to go: from where the first tile is to where it rests, and what is waiting.
        let hidden = self.widget.offset();
        let step = self.widget.step();
        let distance = hidden + self.waiting.borrow().len() as f64 * step;
        let target = (distance / LAG).min(MAX_SPEED);
        let mut speed = self.speed.get();
        speed += (target - speed) * (1.0 - (-seconds / EASE).exp());
        speed = speed.min(distance / BRAKE);
        self.speed.set(speed);
        if speed < 0.05 {
            return;
        }
        let mut offset = hidden - speed * seconds;
        // A new tile goes in once there is room for it before the first, out of view: when the
        // first passes its place at rest, the new one's right edge reaches `EDGE`.
        while offset < 0.0 {
            let Some(preset) = self.waiting.borrow_mut().pop_front() else { break };
            self.insert(&preset);
            offset += step;
        }
        self.widget.set_offset(offset.max(0.0));
    }

    fn insert(&self, preset: &Preset) {
        let tile = Tile::new(preset);
        self.widget.prepend(&tile.widget);
        let mut tiles = self.tiles.borrow_mut();
        tiles.push_front(tile);
        if tiles.len() > TILES
            && let Some(last) = tiles.pop_back()
        {
            last.set_playing(false);
            last.widget.unparent();
        }
    }

    /// Takes off the tiles that have gone past the end.
    fn drop_passed(&self) {
        let width = f64::from(self.widget.width());
        if width <= 0.0 {
            return;
        }
        let mut tiles = self.tiles.borrow_mut();
        while tiles.len() > 1 && self.widget.tile_x(tiles.len() - 1) >= width - EDGE {
            if let Some(last) = tiles.pop_back() {
                last.set_playing(false);
                last.widget.unparent();
            }
        }
    }

    /// Plays the tiles in view, and starts the one waiting out of view at the start too: ffmpeg
    /// takes a moment to start, and its first frames should be ready when it comes into view.
    /// While a tile is out of view it isn't drawn, so its decoder waits after a frame or two.
    fn update_playing(&self) {
        let step = self.widget.step();
        let (left, right) = (EDGE - step, f64::from(self.widget.width()) - EDGE);
        let playing = self.playing.get() && self.on_screen();
        for (i, tile) in self.tiles.borrow().iter().enumerate() {
            let x = self.widget.tile_x(i);
            let in_view = x < right && x + step - f64::from(GAP) > left;
            tile.set_playing(in_view && playing);
        }
    }

    /// Whether the page is scrolled to where any of the strip can be seen.
    fn on_screen(&self) -> bool {
        let Some(root) = self.widget.root() else { return false };
        self.widget.compute_bounds(&root).is_some_and(|b| b.y() < root.height() as f32 && b.y() + b.height() > 0.0)
    }
}

glib::wrapper! {
    /// A row of tiles that moves by `offset` pixels, which may be a fraction of a pixel so it
    /// moves smoothly. Takes no width of its own: it shows as much as it is given.
    pub struct Conveyor(ObjectSubclass<conveyor::Conveyor>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Conveyor {
    /// How far the first tile still has to go to its place at rest.
    fn offset(&self) -> f64 {
        self.imp().offset.get()
    }

    fn set_offset(&self, offset: f64) {
        if self.imp().offset.replace(offset) != offset {
            self.queue_allocate();
        }
    }

    /// From one tile to the next.
    fn step(&self) -> f64 {
        f64::from(conveyor::tile_width(self) + GAP)
    }

    /// Where the `i`th tile's left edge is.
    fn tile_x(&self, i: usize) -> f64 {
        INSET - self.offset() + i as f64 * self.step()
    }

    fn prepend(&self, child: &impl IsA<gtk::Widget>) {
        child.insert_after(self, None::<&gtk::Widget>);
    }
}

mod conveyor {
    use super::{EDGE, GAP, TILE};

    /// Tiles are a little wider than their picture, whose frame has a border.
    pub fn tile_width(conveyor: &super::Conveyor) -> i32 {
        conveyor.first_child().map_or(TILE.0, |tile| tile.measure(gtk::Orientation::Horizontal, -1).0.max(TILE.0))
    }
    use gtk::subclass::prelude::*;
    use gtk::{glib, graphene, gsk, prelude::*};
    use std::cell::Cell;

    #[derive(Default)]
    pub struct Conveyor {
        pub offset: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Conveyor {
        const NAME: &'static str = "ProjectmConveyor";
        type Type = super::Conveyor;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Conveyor {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Conveyor {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk::Orientation::Horizontal {
                return (0, 0, -1, -1);
            }
            let mut size = (0, 0);
            let mut child = self.obj().first_child();
            while let Some(c) = child {
                let (min, natural, _, _) = c.measure(orientation, tile_width(&self.obj()));
                size = (size.0.max(min), size.1.max(natural));
                child = c.next_sibling();
            }
            (size.0, size.1, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let tile = tile_width(&self.obj());
            let mut x = self.obj().tile_x(0);
            let mut child = self.obj().first_child();
            while let Some(c) = child {
                let shown = x + f64::from(tile) > EDGE && x < f64::from(width) - EDGE;
                // Those out of view aren't drawn.
                c.set_child_visible(shown);
                if shown {
                    let at = gsk::Transform::new().translate(&graphene::Point::new(x as f32, 0.0));
                    c.allocate(tile, height, -1, Some(at));
                }
                x += f64::from(tile + GAP);
                child = c.next_sibling();
            }
        }

        /// Cuts the tiles off a little in from the card's edges.
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let (width, height) = (obj.width() as f32, obj.height() as f32);
            snapshot.push_clip(&graphene::Rect::new(EDGE as f32, 0.0, width - 2.0 * EDGE as f32, height));
            let mut child = obj.first_child();
            while let Some(c) = child {
                obj.snapshot_child(&c, snapshot);
                child = c.next_sibling();
            }
            snapshot.pop();
        }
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
            && let Some(decoder) = Decoder::new(clip, DECODED)
        {
            // Frames are only taken while the picture is being drawn, and the decoder waits when
            // they aren't. So nothing is decoded while the window is hidden or the screen is off,
            // or while the tile is out of view: ticks still come then, but the picture isn't mapped.
            let shown = Cell::new(None::<Instant>);
            let playback = self.picture.add_tick_callback(move |picture, _| {
                let now = Instant::now();
                if picture.is_mapped()
                    && shown.get().is_none_or(|last| now - last >= FRAME_TIME)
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

/// Decodes a clip over and over with ffmpeg, a few frames ahead, scaled and cropped to fill a size.
///
/// GTK's own video player can't be used: see [`crate::audio::play`].
pub struct Decoder {
    ffmpeg: Child,
    frames: Receiver<Vec<u8>>,
    size: (usize, usize),
}

impl Decoder {
    /// `size` is in pixels; odd sides are rounded down to even ones.
    pub fn new(clip: &Path, size: (usize, usize)) -> Option<Self> {
        let size = ((size.0 & !1).max(2), (size.1 & !1).max(2));
        let (width, height) = size;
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
        Some(Self { ffmpeg, frames, size })
    }

    /// The next frame, if it is ready.
    pub fn next(&self) -> Option<gdk::MemoryTexture> {
        let frame = glib::Bytes::from_owned(self.frames.try_recv().ok()?);
        let (width, height) = self.size;
        Some(gdk::MemoryTexture::new(width as i32, height as i32, gdk::MemoryFormat::R8g8b8, &frame, width * 3))
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.ffmpeg.kill();
        let _ = self.ffmpeg.wait();
    }
}
