//! The preset browser: every finished preset as a tile, with a search field and its filters popup
//! in the header, and a footer that shuffles the results, counts them and sets the number of
//! columns.
//!
//! Only presets that have been through the whole inventory are shown or counted (see
//! [`Inventory::browsable`]), so every tile has a thumbnail and a clip.

use crate::details::{self, Details, Facts};
use crate::estimate::thousands;
use crate::film::{Decoder, FRAME_TIME};
use crate::microphones;
use crate::player::{self, Screen};
use crate::preferences::{Closed, Preferences};
use crate::scroller::scroller;
use crate::stop_slider::StopSlider;
use crate::storage::data_dir;
use crate::tile_grid::TileGrid;
use crate::widgets::{app_title, column, divider, icon, label, text};
use adw::prelude::*;
use gtk::{gdk, gdk_pixbuf, gio, glib, graphene};
use projectm_inventory::{AudioSource, Cost, Error, Inventory, Preset, Settings};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Rows shown at first, and added by each "Load more".
const PAGE_ROWS: usize = 20;
/// The search field's width, which the filters popup shares.
const SEARCH_WIDTH: i32 = 433;
const HEADER_HEIGHT: i32 = 96;
/// Column choices: fewest, most and the default.
const PORTRAIT_COLUMNS: (usize, usize, usize) = (3, 10, 4);
const LANDSCAPE_COLUMNS: (usize, usize, usize) = (4, 16, 6);
/// Narrower tiles show only their picture.
const NAME_MIN_WIDTH: f64 = 150.0;
/// Most presets the Recents list shows.
const RECENTS: usize = 50;
/// The performance slider's stops: Any, then each [`Cost`] in order.
const LEVELS: [&str; 5] = ["Any", "Light", "Medium", "Heavy", "Extreme"];
/// The intensity slider's stops: Any, then intensities 1 to 5.
const INTENSITIES: [&str; 6] = ["Any", "1 Mellow", "2", "3", "4", "5 Intense"];
const COSTS: [Cost; 4] = [Cost::Light, Cost::Medium, Cost::Heavy, Cost::Extreme];
/// Typing is searched once it pauses for this long.
const SEARCH_DELAY: Duration = Duration::from_millis(250);

/// The browser. `rebuild` is called once preferences have been saved that need an inventory run,
/// which has been started.
pub fn screen(rebuild: impl Fn() + 'static) -> Result<gtk::Widget, Error> {
    let inventory = Inventory::open(&data_dir())?;
    let settings = inventory.settings()?;
    let browser = Browser::new(settings, inventory);
    browser.rebuild.replace(Some(Box::new(rebuild)));
    let root = gtk::Overlay::new();
    browser.lay_out(&root);
    browser.connect(&root);
    browser.load();
    // The screen keeps the browser for as long as it is shown.
    let keep = RefCell::new(Some(browser));
    root.connect_destroy(move |_| {
        if let Some(browser) = keep.take() {
            browser.stop_preview();
            browser.details.take();
            browser.preferences.take();
        }
    });
    Ok(root.upcast())
}

// ---- What is shown ----

/// A preset as the browser needs it.
struct Item {
    id: i64,
    name: String,
    /// Within the presets folder.
    path: String,
    /// Name and path in lower case, for the search.
    haystack: String,
    thumb: PathBuf,
    clip: PathBuf,
    cost: Option<Cost>,
    /// 1 (mellow) to 5 (intense).
    intensity: u8,
    flashing: bool,
    favorite: Cell<bool>,
    last_launched: Cell<Option<i64>>,
    about: About,
}

/// What the details pane shows beyond the tile's own.
#[derive(Debug, Clone, Copy, Default)]
struct About {
    /// The size the profile measured at.
    size: (u32, u32),
    est_fps: Option<f64>,
    cpu_ms: Option<f64>,
    gpu_ms: Option<f64>,
    score: f64,
    color_change_level: f64,
    motion_level: f64,
}

impl Item {
    /// `None` for a preset without a clip or a score, which the browser never shows.
    fn new(preset: Preset, fps: u32) -> Option<Self> {
        let preview = preset.preview?;
        let files = preview.files?;
        let intensity = preview.intensity?;
        let profile = preset.profile.as_ref();
        let about = About {
            size: profile.map_or((0, 0), |p| (p.width, p.height)),
            est_fps: profile.and_then(|p| p.est_fps),
            cpu_ms: profile.and_then(|p| p.cpu_ms).map(|ms| ms.avg),
            gpu_ms: profile.and_then(|p| p.gpu_ms).map(|ms| ms.avg),
            score: intensity.score,
            color_change_level: intensity.measures.color_change_level(),
            motion_level: intensity.measures.motion_level(),
        };
        Some(Self {
            id: preset.id,
            haystack: format!("{} {}", preset.name, preset.path).to_lowercase(),
            name: preset.name,
            thumb: files.thumb,
            clip: files.clip,
            cost: profile.and_then(|p| p.cost(fps)),
            about,
            intensity: intensity.score.round().clamp(1.0, 5.0) as u8,
            flashing: intensity.flashing_warning(),
            favorite: Cell::new(preset.favorite),
            last_launched: Cell::new(preset.last_launched_at),
            path: preset.path,
        })
    }

    /// Whether it has every word of the search, in any order.
    fn matches(&self, words: &[String]) -> bool {
        words.iter().all(|word| self.haystack.contains(word.as_str()))
    }
}

/// The words of a search, ready to match.
fn search_words(search: &str) -> Vec<String> {
    search.to_lowercase().split_whitespace().map(str::to_owned).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum List {
    Favorites,
    Recents,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Filters {
    /// Favorites or Recents instead of the filters below. The search still applies.
    list: Option<List>,
    /// `None` for any.
    performance: Option<Cost>,
    /// 1 to 5, or `None` for any.
    intensity: Option<u8>,
    no_flashing: bool,
}

impl Default for Filters {
    fn default() -> Self {
        Self { list: None, performance: None, intensity: None, no_flashing: false }
    }
}

impl Filters {
    /// The items let through, in order: by name, or most recently launched first for Recents. (The
    /// browser then shuffles all but Favorites and Recents.)
    fn select(&self, items: &[Rc<Item>]) -> Vec<Rc<Item>> {
        match self.list {
            Some(List::Favorites) => items.iter().filter(|i| i.favorite.get()).cloned().collect(),
            Some(List::Recents) => {
                let mut launched: Vec<_> = items.iter().filter(|i| i.last_launched.get().is_some()).cloned().collect();
                launched.sort_by_key(|i| std::cmp::Reverse(i.last_launched.get()));
                launched.truncate(RECENTS);
                launched
            }
            None => items.iter().filter(|i| self.admits(i)).cloned().collect(),
        }
    }

    fn admits(&self, item: &Item) -> bool {
        let performance = self.performance.is_none_or(|cost| item.cost == Some(cost));
        let intensity = self.intensity.is_none_or(|level| item.intensity == level);
        performance && intensity && !(self.no_flashing && item.flashing)
    }
}

/// A seed for a new random order.
fn new_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64
}

/// Puts items in a random order that `seed` decides.
fn shuffle<T>(items: &mut [T], seed: u64) {
    let mut state = seed | 1;
    for i in (1..items.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        items.swap(i, (state % (i as u64 + 1)) as usize);
    }
}

/// What a level slider's choice reads as.
fn describe_stop<'a>(stops: &[&'a str], stop: usize) -> &'a str {
    stops[stop].split_whitespace().next().unwrap_or_default()
}

/// The performance slider's stop for a filter, and back.
fn performance_stop(cost: Option<Cost>) -> usize {
    cost.and_then(|cost| COSTS.iter().position(|c| *c == cost)).map_or(0, |i| i + 1)
}

fn performance_at(stop: usize) -> Option<Cost> {
    stop.checked_sub(1).and_then(|i| COSTS.get(i).copied())
}

/// The intensity slider's stop for a filter, and back.
fn intensity_stop(level: Option<u8>) -> usize {
    level.map_or(0, usize::from)
}

fn intensity_at(stop: usize) -> Option<u8> {
    (stop > 0).then(|| stop as u8)
}

// ---- Thumbnails ----

struct ThumbRequest {
    path: PathBuf,
    width: i32,
    wanted: Arc<AtomicBool>,
    /// `None` if it was no longer wanted, `Some(None)` if it can't be read.
    reply: async_channel::Sender<Option<Option<gdk::Texture>>>,
}

/// Requests, newest last: those are the tiles just scrolled into view.
struct ThumbQueue {
    requests: Mutex<Vec<ThumbRequest>>,
    ready: Condvar,
}

/// Decodes thumbnails on two threads, at the size they are shown at, so they take little memory
/// and the scrolling doesn't wait for them.
fn thumb_queue() -> &'static ThumbQueue {
    static QUEUE: OnceLock<&'static ThumbQueue> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let queue: &'static ThumbQueue =
            Box::leak(Box::new(ThumbQueue { requests: Mutex::default(), ready: Condvar::new() }));
        for _ in 0..2 {
            std::thread::spawn(move || {
                loop {
                    let request = {
                        let mut requests = queue.requests.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            match requests.pop() {
                                Some(request) => break request,
                                None => requests = queue.ready.wait(requests).unwrap_or_else(|e| e.into_inner()),
                            }
                        }
                    };
                    let reply = request.wanted.load(Ordering::Relaxed).then(|| load_thumb(&request.path, request.width));
                    let _ = request.reply.send_blocking(reply);
                }
            });
        }
        queue
    })
}

fn request_thumb(request: ThumbRequest) {
    let queue = thumb_queue();
    queue.requests.lock().unwrap_or_else(|e| e.into_inner()).push(request);
    queue.ready.notify_one();
}

/// A thumbnail scaled to `width` pixels, keeping its shape.
fn load_thumb(path: &Path, width: i32) -> Option<gdk::Texture> {
    let pixbuf = gdk_pixbuf::Pixbuf::from_file_at_scale(path, width, -1, true).ok()?;
    let format = if pixbuf.has_alpha() { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    let bytes = pixbuf.read_pixel_bytes();
    let texture = gdk::MemoryTexture::new(pixbuf.width(), pixbuf.height(), format, &bytes, pixbuf.rowstride() as usize);
    Some(texture.upcast())
}

/// Physical pixels per logical one, e.g. 1.5 on the tablet.
fn surface_scale(widget: &impl IsA<gtk::Widget>) -> f64 {
    widget.native().and_then(|n| n.surface()).map_or(1.0, |s| s.scale())
}

// ---- Tiles ----

struct Tile {
    item: Rc<Item>,
    widget: gtk::Overlay,
    picture: gtk::Picture,
    /// The name and favorite button, along the bottom.
    bar: gtk::Box,
    heart: gtk::ToggleButton,
    /// The thumbnail, and the width it was decoded at.
    thumb: RefCell<Option<(gdk::Texture, i32)>>,
    /// The width of the thumbnail on its way.
    loading: Cell<Option<i32>>,
    /// Whether the tile is near enough to the view to need its thumbnail.
    wanted: Arc<AtomicBool>,
    playback: RefCell<Option<Playback>>,
}

/// A preview playing in a tile: its clip, without sound.
struct Playback {
    tick: gtk::TickCallbackId,
}

impl Tile {
    fn new(item: Rc<Item>) -> Rc<Self> {
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let name = label(&item.name, "tile-name");
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        name.set_max_width_chars(1);
        name.set_hexpand(true);
        name.set_valign(gtk::Align::End);
        name.set_tooltip_text(Some(&item.name));
        let heart = gtk::ToggleButton::builder()
            .active(item.favorite.get())
            .valign(gtk::Align::End)
            .focus_on_click(false)
            .tooltip_text("Favorite")
            .css_classes(["heart"])
            .build();
        heart.set_child(Some(&heart_icon(item.favorite.get())));
        let bar = gtk::Box::builder().spacing(6).valign(gtk::Align::End).css_classes(["name-bar"]).build();
        bar.append(&name);
        bar.append(&heart);

        let widget = gtk::Overlay::builder().child(&picture).overflow(gtk::Overflow::Hidden).css_classes(["tile"]).build();
        widget.add_overlay(&bar);
        Rc::new(Self {
            item,
            widget,
            picture,
            bar,
            heart,
            thumb: RefCell::default(),
            loading: Cell::default(),
            wanted: Arc::default(),
            playback: RefCell::default(),
        })
    }

    fn show_favorite(&self, favorite: bool) {
        self.heart.set_child(Some(&heart_icon(favorite)));
    }

    /// Makes sure the thumbnail is there at `width` pixels or more.
    fn want(self: &Rc<Self>, width: i32) {
        self.wanted.store(true, Ordering::Relaxed);
        let enough = |w: i32| w >= width;
        if self.thumb.borrow().as_ref().is_some_and(|(_, w)| enough(*w)) || self.loading.get().is_some_and(enough) {
            return;
        }
        self.loading.set(Some(width));
        let (reply, answer) = async_channel::bounded(1);
        request_thumb(ThumbRequest { path: self.item.thumb.clone(), width, wanted: self.wanted.clone(), reply });
        let tile = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(answer) = answer.recv().await else { return };
            let Some(tile) = tile.upgrade() else { return };
            if tile.loading.get() == Some(width) {
                tile.loading.set(None);
            }
            match answer {
                // It was wanted again after the request was passed over.
                None if tile.wanted.load(Ordering::Relaxed) => tile.want(width),
                Some(Some(texture)) if tile.wanted.load(Ordering::Relaxed) => {
                    if tile.playback.borrow().is_none() {
                        tile.picture.set_paintable(Some(&texture));
                    }
                    tile.thumb.replace(Some((texture, width)));
                }
                _ => {}
            }
        });
    }

    /// Lets go of the thumbnail, far out of view.
    fn release(&self) {
        self.wanted.store(false, Ordering::Relaxed);
        if self.thumb.take().is_some() && self.playback.borrow().is_none() {
            self.picture.set_paintable(None::<&gdk::Paintable>);
        }
    }

    fn play(&self) {
        if self.playback.borrow().is_some() {
            return;
        }
        let scale = surface_scale(&self.picture);
        let size = |side: i32| (f64::from(side) * scale).round() as usize;
        let Some(decoder) = Decoder::new(&self.item.clip, (size(self.picture.width()), size(self.picture.height())))
        else {
            return;
        };
        // As in the filmstrip: frames are only taken while the picture is drawn.
        let shown = Cell::new(None::<Instant>);
        let tick = self.picture.add_tick_callback(move |picture, _| {
            let now = Instant::now();
            if picture.is_mapped()
                && shown.get().is_none_or(|last| now - last >= FRAME_TIME)
                && let Some(frame) = decoder.next()
            {
                let on_time = shown.get().map(|last| last + FRAME_TIME).filter(|t| now - *t < FRAME_TIME);
                shown.set(Some(on_time.unwrap_or(now)));
                picture.set_paintable(Some(&frame));
            }
            glib::ControlFlow::Continue
        });
        self.playback.replace(Some(Playback { tick }));
    }

    fn stop(&self) {
        let Some(playback) = self.playback.take() else { return };
        playback.tick.remove();
        let thumb = self.thumb.borrow().as_ref().map(|(texture, _)| texture.clone());
        self.picture.set_paintable(thumb.as_ref());
    }
}

impl Drop for Tile {
    fn drop(&mut self) {
        self.stop();
    }
}

fn heart_icon(favorite: bool) -> gtk::Image {
    if favorite { icon!("heart-filled", 23) } else { icon!("heart", 23) }
}

/// Whether a controller's current event comes from a finger. Touch has no hover: holding a tile
/// plays its preview instead.
fn from_touch(controller: &impl IsA<gtk::EventController>) -> bool {
    controller.current_event_device().is_some_and(|d| d.source() == gdk::InputSource::Touchscreen)
}

// ---- The screen ----

struct Browser {
    /// Itself, for callbacks that mustn't keep it alive.
    this: std::rc::Weak<Browser>,
    settings: RefCell<Settings>,
    /// For saving favorites and the audio source.
    inventory: RefCell<Inventory>,
    /// Every browsable preset, by name; `None` until loaded.
    items: RefCell<Option<Vec<Rc<Item>>>>,
    filters: Cell<Filters>,
    words: RefCell<Vec<String>>,
    /// Set by shuffling, until the search or filters change.
    seed: Cell<Option<u64>>,
    results: RefCell<Vec<Rc<Item>>>,
    /// How many pages of [`PAGE_ROWS`] rows are shown.
    pages: Cell<usize>,
    /// The first results', in order.
    tiles: RefCell<Vec<Rc<Tile>>>,
    playing: RefCell<Option<Rc<Tile>>>,
    landscape: Cell<Option<bool>>,
    /// Columns chosen in portrait and in landscape.
    columns: Cell<(usize, usize)>,
    visible_queued: Cell<bool>,
    search_timer: RefCell<Option<glib::SourceId>>,
    /// Set while the popup's controls are being set to match the filters.
    syncing: Cell<bool>,
    /// Set once the screen is shown and GTK's own first focus has been undone.
    ready: Cell<bool>,
    /// The details pane, while open, and the preset it shows.
    details: RefCell<Option<(Rc<Details>, Rc<Item>)>>,
    /// The screen last chosen for the player.
    screen: Cell<Screen>,
    /// The preset the player shows, while it is open.
    now_playing: RefCell<Option<Rc<Item>>>,

    /// Not kept by the browser, so that the screen going away lets go of it.
    root: glib::WeakRef<gtk::Overlay>,
    header: gtk::CenterBox,
    /// The header's end while browsing: the audio switch and the preferences button.
    header_end: gtk::Box,
    preferences_button: gtk::Button,
    /// The results and the footer, which preferences take the place of.
    browse_page: gtk::Box,
    preferences_page: gtk::Box,
    /// Present while preferences are shown.
    preferences: RefCell<Option<Rc<Preferences>>>,
    rebuild: RefCell<Option<Box<dyn Fn()>>>,
    search: gtk::Text,
    system: gtk::ToggleButton,
    microphone: gtk::ToggleButton,
    content: gtk::Box,
    /// Below the results of Favorites or Recents, back to the filters.
    exit_list: gtk::Button,
    scrolled: gtk::ScrolledWindow,
    area: gtk::Widget,
    grid: TileGrid,
    more: gtk::Button,
    empty: gtk::Label,
    total: gtk::Label,
    noun: gtk::Label,
    shuffle: gtk::Button,
    /// The footer's middle, shown while the player is open: the preset's name and a stop button.
    now_playing_bar: gtk::Box,
    now_playing_name: gtk::Label,
    stop: gtk::Button,
    columns_scale: gtk::Scale,

    scrim: gtk::Box,
    popup: gtk::Box,
    favorites: gtk::ToggleButton,
    recents: gtk::ToggleButton,
    /// The filters that Favorites and Recents set aside.
    filter_controls: gtk::Box,
    performance: StopSlider,
    performance_readout: gtk::Label,
    intensity: StopSlider,
    intensity_readout: gtk::Label,
    no_flashing: gtk::Switch,
    apply: gtk::Button,
}

impl Browser {
    fn new(settings: Settings, inventory: Inventory) -> Rc<Self> {
        let segment = |icon: gtk::Image, name: &str| {
            let inside = column(2, "segment-inside");
            inside.set_valign(gtk::Align::Center);
            icon.set_halign(gtk::Align::Center);
            inside.append(&icon);
            let name = gtk::Label::new(Some(name));
            inside.append(&name);
            gtk::ToggleButton::builder().child(&inside).focus_on_click(false).css_classes(["segment"]).build()
        };
        let system = segment(icon!("speaker", 19), "System");
        let microphone = segment(icon!("microphone", 19), "Mic");
        microphone.set_group(Some(&system));
        match settings.audio_source {
            AudioSource::System => system.set_active(true),
            AudioSource::Microphone => microphone.set_active(true),
        }
        let quick = |icon: gtk::Image, name: &str| {
            let inside = gtk::Box::builder().spacing(9).halign(gtk::Align::Center).build();
            inside.append(&icon);
            inside.append(&gtk::Label::new(Some(name)));
            gtk::ToggleButton::builder()
                .child(&inside)
                .hexpand(true)
                .focus_on_click(false)
                .css_classes(["raised", "quick"])
                .build()
        };
        let content = column(0, "results");
        let scrolled_content = content.clone();
        let area = scroller(&scrolled_content);
        let scrolled = area
            .downcast_ref::<gtk::Overlay>()
            .and_then(|o| o.child())
            .and_downcast::<gtk::ScrolledWindow>()
            .expect("the scroller is an overlay on a scrolled window");
        let button = |label: &str, classes: &[&str]| {
            gtk::Button::builder().label(label).focus_on_click(false).css_classes(classes.to_vec()).build()
        };
        let this = Rc::new_cyclic(|this| Self {
            this: this.clone(),
            settings: RefCell::new(settings),
            inventory: RefCell::new(inventory),
            items: RefCell::default(),
            filters: Cell::default(),
            words: RefCell::default(),
            seed: Cell::default(),
            results: RefCell::default(),
            pages: Cell::new(1),
            tiles: RefCell::default(),
            playing: RefCell::default(),
            landscape: Cell::default(),
            columns: Cell::new((PORTRAIT_COLUMNS.2, LANDSCAPE_COLUMNS.2)),
            visible_queued: Cell::default(),
            search_timer: RefCell::default(),
            syncing: Cell::default(),
            ready: Cell::default(),
            details: RefCell::default(),
            screen: Cell::default(),
            now_playing: RefCell::default(),
            root: glib::WeakRef::new(),
            header: gtk::CenterBox::builder().css_classes(["app-header"]).build(),
            header_end: gtk::Box::builder().spacing(11).halign(gtk::Align::End).build(),
            preferences_button: gtk::Button::builder()
                .child(&icon!("gear", 31))
                .valign(gtk::Align::Center)
                .tooltip_text("Preferences")
                .focus_on_click(false)
                .css_classes(["raised", "square"])
                .build(),
            browse_page: gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).build(),
            preferences_page: gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).visible(false).build(),
            preferences: RefCell::default(),
            rebuild: RefCell::default(),
            search: gtk::Text::builder().placeholder_text("Search presets").hexpand(true).width_chars(1).max_width_chars(1).build(),
            system,
            microphone,
            content,
            scrolled,
            area,
            grid: TileGrid::default(),
            more: button("Load more", &["load-more"]),
            exit_list: button("", &["load-more"]),
            empty: text("Loading presets…", "empty"),
            total: label("", "result-total"),
            noun: label("", "result-noun"),
            shuffle: gtk::Button::builder()
                .child(&icon!("shuffle", 23))
                .tooltip_text("Shuffle")
                .valign(gtk::Align::Center)
                .focus_on_click(false)
                .css_classes(["raised", "square", "small"])
                .build(),
            now_playing_bar: gtk::Box::builder()
                .spacing(13)
                .valign(gtk::Align::Center)
                .visible(false)
                .css_classes(["now-playing"])
                .build(),
            now_playing_name: gtk::Label::builder()
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .width_chars(1)
                .max_width_chars(1)
                .width_request(220)
                .css_classes(["now-playing-name"])
                .build(),
            stop: gtk::Button::builder()
                .child(&icon!("stop-playback", 19))
                .tooltip_text("Stop playback")
                .valign(gtk::Align::Center)
                .focus_on_click(false)
                .css_classes(["raised", "square", "small"])
                .build(),
            columns_scale: gtk::Scale::builder()
                .orientation(gtk::Orientation::Horizontal)
                .draw_value(false)
                .round_digits(0)
                .has_origin(true)
                .focus_on_click(false)
                .css_classes(["columns"])
                .build(),
            scrim: gtk::Box::builder().css_classes(["scrim"]).margin_top(HEADER_HEIGHT).visible(false).build(),
            popup: column(18, "filters"),
            favorites: quick(icon!("heart", 21), "Favorites"),
            recents: quick(icon!("clock", 21), "Recents"),
            filter_controls: column(18, "filter-controls"),
            performance: StopSlider::new(&LEVELS),
            performance_readout: label("Any", "readout"),
            intensity: StopSlider::new(&INTENSITIES),
            intensity_readout: label("Any", "readout"),
            no_flashing: gtk::Switch::builder().valign(gtk::Align::Center).focus_on_click(false).build(),
            apply: button("Apply", &["raised", "accent", "apply"]),
        });
        this
    }

    // ---- Layout ----

    fn lay_out(&self, root: &gtk::Overlay) {
        self.root.set(Some(root));
        let title = app_title();

        let search = gtk::Box::builder()
            .spacing(11)
            .width_request(SEARCH_WIDTH)
            // Exactly that wide, however long the text, so that the popup lines up with it.
            .hexpand(false)
            .valign(gtk::Align::Center)
            .css_classes(["search"])
            .build();
        search.append(&icon!("search", 24));
        search.append(&self.search);

        let switch = gtk::Box::builder().spacing(5).valign(gtk::Align::Center).css_classes(["audio-switch"]).build();
        switch.append(&self.system);
        switch.append(&self.microphone);
        self.header_end.append(&switch);
        self.header_end.append(&self.preferences_button);
        let header = &self.header;
        header.set_start_widget(Some(&title));
        header.set_center_widget(Some(&search));
        header.set_end_widget(Some(&self.header_end));

        self.grid.set_valign(gtk::Align::Start);
        self.more.set_halign(gtk::Align::Center);
        self.more.set_visible(false);
        self.empty.set_halign(gtk::Align::Center);
        self.empty.set_justify(gtk::Justification::Center);
        self.content.append(&self.grid);
        self.content.append(&self.more);
        self.content.append(&self.empty);
        self.exit_list.set_halign(gtk::Align::Center);
        self.exit_list.set_visible(false);
        self.content.append(&self.exit_list);

        let count = gtk::Box::builder().spacing(7).valign(gtk::Align::Center).build();
        self.total.set_valign(gtk::Align::Baseline);
        self.noun.set_valign(gtk::Align::Baseline);
        count.append(&self.total);
        count.append(&self.noun);
        let columns = column(0, "columns-control");
        columns.set_valign(gtk::Align::Center);
        let columns_label = label("Columns", "columns-label");
        columns_label.set_xalign(0.5);
        columns.append(&columns_label);
        columns.append(&self.columns_scale);
        let summary = gtk::Box::builder().spacing(21).margin_end(21).build();
        summary.append(&self.shuffle);
        summary.append(&count);
        columns.set_margin_start(21);

        let caption = gtk::Box::builder().spacing(5).build();
        let dot = gtk::Box::builder().valign(gtk::Align::Center).css_classes(["now-playing-dot"]).build();
        caption.append(&dot);
        caption.append(&label("Now playing", "now-playing-caption"));
        let words = column(1, "now-playing-text");
        words.set_valign(gtk::Align::Center);
        words.append(&caption);
        words.append(&self.now_playing_name);
        self.now_playing_bar.append(&words);
        self.now_playing_bar.append(&self.stop);

        // The middle stays centered while it fits between the two sides.
        let footer = gtk::CenterBox::builder()
            .start_widget(&summary)
            .center_widget(&self.now_playing_bar)
            .end_widget(&columns)
            .css_classes(["browser-footer"])
            .build();

        let main = column(0, "screen");
        main.append(header);
        self.browse_page.append(&self.area);
        self.browse_page.append(&footer);
        main.append(&self.browse_page);
        main.append(&self.preferences_page);
        root.set_child(Some(&main));

        self.lay_out_popup();
        root.add_overlay(&self.scrim);
        root.add_overlay(&self.popup);
    }

    fn lay_out_popup(&self) {
        let popup = &self.popup;
        popup.set_halign(gtk::Align::Center);
        popup.set_valign(gtk::Align::Start);
        popup.set_width_request(SEARCH_WIDTH);
        popup.set_margin_top(HEADER_HEIGHT + 9);
        popup.set_visible(false);

        let section = |title: &str, readout: Option<&gtk::Label>| {
            let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let title = label(title, "section-title");
            title.set_hexpand(true);
            title.set_valign(gtk::Align::Baseline);
            heading.append(&title);
            if let Some(readout) = readout {
                readout.set_valign(gtk::Align::Baseline);
                heading.append(readout);
            }
            let section = column(9, "filter-section");
            section.append(&heading);
            section
        };

        let lists = section("Quick lists", None);
        let buttons = gtk::Box::builder().spacing(11).homogeneous(true).build();
        buttons.append(&self.favorites);
        buttons.append(&self.recents);
        lists.append(&buttons);
        lists.append(&text("Applies right away, with the keyword search only.", "filters-note"));
        popup.append(&lists);
        popup.append(&divider());

        let performance = section("Performance", Some(&self.performance_readout));
        performance.append(&self.performance);
        let intensity = section("Intensity", Some(&self.intensity_readout));
        intensity.append(&self.intensity);
        let flashing = gtk::Box::builder().spacing(11).build();
        let words = column(3, "toggle-text");
        words.set_hexpand(true);
        words.append(&label("Exclude flashy presets", "section-title"));
        words.append(&text("Hides presets with a flashing warning", "filters-note"));
        flashing.append(&words);
        flashing.append(&self.no_flashing);
        self.filter_controls.append(&performance);
        self.filter_controls.append(&intensity);
        self.filter_controls.append(&divider());
        self.filter_controls.append(&flashing);
        popup.append(&self.filter_controls);
        popup.append(&self.apply);
    }

    // ---- Behavior ----

    fn connect(self: &Rc<Self>, root: &gtk::Overlay) {
        let focus = gtk::EventControllerFocus::new();
        focus.connect_enter(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.open_popup()
        ));
        self.search.add_controller(focus);
        self.search.connect_changed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.search_soon()
        ));
        // Enter is done with the search, and with the popup.
        self.search.connect_activate(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                this.search_now();
                this.apply_filters();
            }
        ));
        // Tapping anywhere in the field is tapping the text.
        if let Some(field) = self.search.parent() {
            let tap = gtk::GestureClick::new();
            tap.connect_released(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_, _, _, _| {
                    this.search.grab_focus();
                }
            ));
            field.add_controller(tap);
        }

        let tap = gtk::GestureClick::new();
        tap.connect_released(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, _, _, _| this.close_popup()
        ));
        self.scrim.add_controller(tap);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                if key == gdk::Key::Escape && this.details.borrow().is_some() {
                    this.close_details();
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::Escape && this.popup.is_visible() {
                    this.close_popup();
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::Escape && this.preferences.borrow().is_some() {
                    this.dismiss_preferences();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        root.add_controller(keys);
        self.preferences_button.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.open_preferences()
        ));

        for (button, list) in [(&self.favorites, List::Favorites), (&self.recents, List::Recents)] {
            button.connect_toggled(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |button| {
                    if !this.syncing.get() {
                        this.choose_list(button.is_active().then_some(list));
                    }
                }
            ));
        }
        self.performance.connect_changed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |slider| this.performance_readout.set_label(describe_stop(&LEVELS, slider.selected()))
        ));
        self.intensity.connect_changed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |slider| this.intensity_readout.set_label(describe_stop(&INTENSITIES, slider.selected()))
        ));
        self.apply.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.apply_filters()
        ));

        self.exit_list.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.choose_list(None)
        ));
        self.more.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                this.pages.set(this.pages.get() + 1);
                this.sync_tiles(false);
            }
        ));
        self.shuffle.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.shuffle()
        ));
        self.stop.connect_clicked(|_| player::close());
        let this = self.this.clone();
        player::connect_stopped(move || {
            if let Some(this) = this.upgrade() {
                this.show_now_playing(None);
            }
        });
        let this = self.this.clone();
        player::connect_favorite(move |favorite| {
            let Some(this) = this.upgrade() else { return };
            let item = this.now_playing.borrow().clone();
            if let Some(item) = item {
                this.set_favorite(&item, favorite);
            }
        });
        self.columns_scale.connect_value_changed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |scale| this.choose_columns((-scale.value()).round() as usize)
        ));
        self.system.connect_toggled(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |button| {
                if button.is_active() {
                    this.save_audio_source(AudioSource::System);
                }
            }
        ));
        self.microphone.connect_toggled(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |button| {
                if button.is_active() {
                    this.save_audio_source(AudioSource::Microphone);
                }
            }
        ));

        // Which tiles are in view, and how big they are, change with the layout too.
        self.grid.connect_laid_out(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move || this.queue_visible()
        ));
        let position = self.scrolled.vadjustment();
        for signal in ["value-changed", "changed"] {
            position.connect_local(
                signal,
                false,
                glib::clone!(
                    #[weak(rename_to = this)]
                    self,
                    #[upgrade_or]
                    None,
                    move |_| {
                        this.queue_visible();
                        None
                    }
                ),
            );
        }
        // Follows the tablet turning: each way has its own column choices.
        root.add_tick_callback(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[upgrade_or]
            glib::ControlFlow::Break,
            move |root, _| {
                let (width, height) = (root.width(), root.height());
                if width > 0 && height > 0 {
                    this.set_landscape(width > height);
                }
                glib::ControlFlow::Continue
            }
        ));
        // GTK focuses the search field when the screen opens; only the user should open the popup.
        root.connect_map(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                let this = this.this.clone();
                glib::idle_add_local_once(move || {
                    if let Some(this) = this.upgrade() {
                        this.unfocus();
                        this.ready.set(true);
                    }
                });
            }
        ));
    }

    fn load(self: &Rc<Self>) {
        let fps = self.settings.borrow().fps;
        let this = self.clone();
        glib::spawn_future_local(async move {
            let presets = gio::spawn_blocking(|| Inventory::open(&data_dir())?.browsable()).await;
            match presets {
                Ok(Ok(presets)) => {
                    let items = presets.into_iter().filter_map(|p| Item::new(p, fps)).map(Rc::new).collect();
                    this.items.replace(Some(items));
                    this.refresh(false);
                }
                Ok(Err(e)) => this.empty.set_label(&format!("The presets can’t be read: {e}")),
                Err(_) => this.empty.set_label("The presets can’t be read."),
            }
        });
    }

    /// Works out the results again. Unless `keep_place`, they start over at the top in their usual
    /// order, with one page of rows: a new random order for a search or the filters, by name for
    /// Favorites, and most recent first for Recents.
    fn refresh(&self, keep_place: bool) {
        let Some(results) = self.items.borrow().as_ref().map(|items| {
            let words = self.words.borrow();
            let mut results = self.filters.get().select(items);
            results.retain(|item| item.matches(&words));
            results
        }) else {
            return;
        };
        if !keep_place {
            self.seed.set(self.filters.get().list.is_none().then(new_seed));
            self.pages.set(1);
            self.scrolled.vadjustment().set_value(0.0);
        }
        let mut results = results;
        if let Some(seed) = self.seed.get() {
            shuffle(&mut results, seed);
        }
        self.results.replace(results);
        self.sync_tiles(true);
    }

    /// A new random order, from the top.
    fn shuffle(&self) {
        self.pages.set(1);
        self.scrolled.vadjustment().set_value(0.0);
        self.seed.set(Some(new_seed()));
        self.refresh(true);
    }

    /// Shows a tile for each result on the pages shown. With `rebuild`, the tiles are made anew;
    /// otherwise only as many are added or taken off as the pages and columns need.
    fn sync_tiles(&self, rebuild: bool) {
        let results = self.results.borrow();
        let shown = results.len().min(self.pages.get() * PAGE_ROWS * self.grid.columns());
        let mut tiles = self.tiles.borrow_mut();
        if rebuild {
            self.stop_preview();
            tiles.clear();
            self.grid.truncate(0);
        }
        if tiles.len() > shown {
            if self.playing.borrow().as_ref().is_some_and(|p| tiles[shown..].iter().any(|t| Rc::ptr_eq(t, p))) {
                self.stop_preview();
            }
            tiles.truncate(shown);
            self.grid.truncate(shown);
        }
        let start = tiles.len();
        for item in &results[start..shown] {
            let tile = Tile::new(item.clone());
            if let Some(this) = self.this.upgrade() {
                this.connect_tile(&tile);
            }
            self.grid.append(&tile.widget);
            tiles.push(tile);
        }
        self.more.set_visible(results.len() > shown);
        self.show_count(results.len());
        drop(tiles);
        drop(results);
        self.queue_visible();
    }

    fn show_count(&self, count: usize) {
        self.total.set_label(&thousands(count as u64));
        self.noun.set_label(if count == 1 { "result" } else { "results" });
        let none = self.items.borrow().as_ref().is_some_and(|items| items.is_empty());
        let message = match self.filters.get().list {
            _ if none => "No presets are ready yet.",
            _ if !self.words.borrow().is_empty() => "No presets match the search.",
            Some(List::Favorites) => "No favorites yet. Tap a heart to add one.",
            Some(List::Recents) => "No presets have been launched yet.",
            None => "No presets match the filters.",
        };
        self.empty.set_label(message);
        self.empty.set_visible(count == 0);
        let exit = match self.filters.get().list {
            Some(List::Favorites) => Some("Exit favorites list"),
            Some(List::Recents) => Some("Exit recents list"),
            None => None,
        };
        if let Some(exit) = exit {
            self.exit_list.set_label(exit);
        }
        self.exit_list.set_visible(exit.is_some() && self.items.borrow().is_some());
    }

    fn connect_tile(self: &Rc<Self>, tile: &Rc<Tile>) {
        let weak_tile = Rc::downgrade(tile);
        tile.heart.connect_toggled(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[strong]
            weak_tile,
            move |heart| {
                if let Some(tile) = weak_tile.upgrade() {
                    this.set_favorite(&tile.item, heart.is_active());
                }
            }
        ));

        // A tap opens the details. The heart takes its own taps, and a hold that played the
        // preview claims the touch, so neither opens them.
        let tap = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
        tap.connect_released(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[strong]
            weak_tile,
            move |_, presses, _, _| {
                if presses == 1
                    && let Some(tile) = weak_tile.upgrade()
                {
                    this.open_details(tile.item.clone());
                }
            }
        ));
        tile.widget.add_controller(tap);

        let hover = gtk::EventControllerMotion::new();
        hover.connect_enter(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[strong]
            weak_tile,
            move |hover, _, _| {
                if !from_touch(hover)
                    && let Some(tile) = weak_tile.upgrade()
                {
                    this.preview(&tile);
                }
            }
        ));
        hover.connect_leave(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[strong]
            weak_tile,
            move |_| {
                if let Some(tile) = weak_tile.upgrade() {
                    this.stop_preview_of(&tile);
                }
            }
        ));
        tile.widget.add_controller(hover);

        // Holding plays the preview until the finger lifts. Moving it first cancels, so swiping
        // still scrolls.
        let hold = gtk::GestureLongPress::builder().touch_only(true).build();
        hold.connect_pressed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[strong]
            weak_tile,
            move |hold, _, _| {
                hold.set_state(gtk::EventSequenceState::Claimed);
                if let Some(tile) = weak_tile.upgrade() {
                    this.preview(&tile);
                }
            }
        ));
        let stop = glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[strong]
            weak_tile,
            move || {
                if let Some(tile) = weak_tile.upgrade() {
                    this.stop_preview_of(&tile);
                }
            }
        );
        let stop = Rc::new(stop);
        let on_end = stop.clone();
        hold.connect_end(move |_, _| on_end());
        hold.connect_cancelled(move |_| stop());
        tile.widget.add_controller(hold);
    }

    /// Saves a favorite, and shows it on the preset's tile and in the details pane.
    fn set_favorite(&self, item: &Rc<Item>, favorite: bool) {
        if item.favorite.get() == favorite {
            self.show_favorite_in_player(item);
            return;
        }
        let saved = self.inventory.borrow_mut().set_favorite(item.id, favorite);
        if let Err(e) = &saved {
            eprintln!("projectm-launcher: the favorite can’t be saved: {e}");
        } else {
            item.favorite.set(favorite);
        }
        // Either way the hearts show what is saved.
        let favorite = item.favorite.get();
        for tile in self.tiles.borrow().iter().filter(|t| Rc::ptr_eq(&t.item, item)) {
            tile.heart.set_active(favorite);
            tile.show_favorite(favorite);
        }
        if let Some((details, shown)) = self.details.borrow().as_ref()
            && Rc::ptr_eq(shown, item)
        {
            details.show_favorite(favorite);
        }
        self.show_favorite_in_player(item);
        if saved.is_err() {
            return;
        }
        // Un-favoriting takes it off the Favorites list.
        if self.filters.get().list == Some(List::Favorites) && !favorite {
            self.refresh(true);
        }
    }

    /// Keeps the player's heart showing what is saved, when it is showing `item`.
    fn show_favorite_in_player(&self, item: &Rc<Item>) {
        if self.now_playing.borrow().as_ref().is_some_and(|playing| Rc::ptr_eq(playing, item)) {
            player::show_favorite(item.favorite.get());
        }
    }

    fn preview(&self, tile: &Rc<Tile>) {
        let covered = self.popup.is_visible() || self.details.borrow().is_some();
        if self.playing.borrow().as_ref().is_some_and(|p| Rc::ptr_eq(p, tile)) || covered {
            return;
        }
        self.stop_preview();
        tile.play();
        self.playing.replace(Some(tile.clone()));
    }

    fn stop_preview_of(&self, tile: &Rc<Tile>) {
        if self.playing.borrow().as_ref().is_some_and(|p| Rc::ptr_eq(p, tile)) {
            self.stop_preview();
        }
    }

    fn stop_preview(&self) {
        if let Some(tile) = self.playing.take() {
            tile.stop();
        }
    }

    /// Loads the thumbnails of tiles in view or about to be, and lets go of those far away, once
    /// the current changes are done.
    fn queue_visible(&self) {
        if self.visible_queued.replace(true) {
            return;
        }
        let this = self.this.clone();
        glib::idle_add_local_once(move || {
            if let Some(this) = this.upgrade() {
                this.visible_queued.set(false);
                this.update_visible();
            }
        });
    }

    fn update_visible(&self) {
        let Some(geometry) = self.grid.geometry() else { return };
        let Some(origin) = self.grid.compute_point(&self.content, &graphene::Point::zero()) else { return };
        let position = self.scrolled.vadjustment();
        let page = position.page_size().max(1.0);
        let (top, bottom) = (position.value(), position.value() + page);
        let near = (top - page, bottom + page);
        let far = (top - 3.0 * page, bottom + 3.0 * page);
        // In steps, so a small change of size doesn't decode them all again.
        let width = ((geometry.tile.0 * surface_scale(&self.grid) / 100.0).ceil() * 100.0) as i32;
        let names = geometry.tile.0 >= NAME_MIN_WIDTH;
        for (i, tile) in self.tiles.borrow().iter().enumerate() {
            let y = f64::from(origin.y()) + geometry.row(i) as f64 * geometry.row_step;
            let end = y + geometry.tile.1;
            if end > near.0 && y < near.1 {
                tile.want(width);
            } else if end < far.0 || y > far.1 {
                tile.release();
            }
            tile.bar.set_visible(names);
        }
    }

    // ---- Details ----

    fn open_details(self: &Rc<Self>, item: Rc<Item>) {
        let Some(root) = self.root.upgrade() else { return };
        if self.details.borrow().is_some() {
            return;
        }
        self.close_popup();
        self.stop_preview();
        let fps = self.settings.borrow().fps;
        let about = item.about;
        let details = Rc::new(Details::new(Facts {
            name: item.name.clone(),
            file: item.path.replace('/', " / "),
            thumb: item.thumb.clone(),
            clip: item.clip.clone(),
            favorite: item.favorite.get(),
            cards: [
                details::load_card(item.cost, about.est_fps, about.cpu_ms, about.gpu_ms, fps),
                details::frame_rate_card(about.est_fps, about.size, fps),
                details::intensity_card(about.score, about.color_change_level, about.motion_level),
            ],
        }));
        details.arrange(self.landscape.get().unwrap_or(false));

        let close = glib::clone!(
            #[weak(rename_to = this)]
            self,
            move || this.close_details()
        );
        let tap = gtk::GestureClick::new();
        let on_tap = close.clone();
        let weak = Rc::downgrade(&details);
        tap.connect_released(move |_, _, x, y| {
            if weak.upgrade().is_some_and(|details| details.is_dim(x, y)) {
                on_tap();
            }
        });
        details.layer.add_controller(tap);
        details.close.connect_clicked(move |_| close());
        details.heart.connect_toggled(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[strong]
            item,
            move |heart| this.set_favorite(&item, heart.is_active())
        ));
        details.start.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[strong]
            item,
            move |_| this.start_preset(&item)
        ));
        let chosen = self.screen.get();
        details.this_screen.set_active(chosen == Screen::This);
        details.external.set_active(chosen == Screen::External);
        for (button, screen) in [(&details.this_screen, Screen::This), (&details.external, Screen::External)] {
            button.connect_toggled(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |button| {
                    if button.is_active() {
                        this.screen.set(screen);
                    }
                }
            ));
        }
        // The screen choice only means something with a second screen, which may come and go.
        if let Some(display) = gdk::Display::default() {
            let monitors = display.monitors();
            let screens = details.screens.downgrade();
            let show = move |monitors: &gio::ListModel| {
                if let Some(screens) = screens.upgrade() {
                    screens.set_visible(monitors.n_items() > 1);
                }
            };
            show(&monitors);
            let handler = Cell::new(Some(monitors.connect_items_changed(move |monitors, _, _, _| show(monitors))));
            let monitors = monitors.downgrade();
            details.layer.connect_destroy(move |_| {
                if let (Some(monitors), Some(handler)) = (monitors.upgrade(), handler.take()) {
                    monitors.disconnect(handler);
                }
            });
        }

        root.add_overlay(&details.layer);
        self.details.replace(Some((details, item)));
    }

    fn close_details(&self) {
        let Some((details, _)) = self.details.take() else { return };
        details.stop();
        // Otherwise GTK hands the focus on to the search field, which opens the filters.
        self.unfocus();
        if let Some(root) = self.root.upgrade() {
            root.remove_overlay(&details.layer);
        }
    }

    /// Starts the player on the preset, or switches the open player to it, and notes the launch
    /// for Recents.
    fn start_preset(&self, item: &Rc<Item>) {
        let settings = self.settings.borrow().clone();
        let screen = match self.details.borrow().as_ref() {
            Some((details, _)) if details.screens.is_visible() => self.screen.get(),
            _ => Screen::This,
        };
        let scale = self.root.upgrade().map_or(1.0, |root| surface_scale(&root));
        let preset = settings.presets_folder.join(&item.path);
        let gain = self.microphone_gain(&settings);
        if let Err(e) = player::play(&preset, &item.name, item.favorite.get(), &settings, gain, screen, scale) {
            eprintln!("projectm-launcher: the player can’t be started: {e}");
            if let Some((details, _)) = self.details.borrow().as_ref() {
                details.start.set_label("The player can’t be started");
                details.start.set_sensitive(false);
            }
            return;
        }
        match self.inventory.borrow_mut().record_launch(item.id) {
            Ok(()) => item.last_launched.set(Some(glib::real_time() / 1000)),
            Err(e) => eprintln!("projectm-launcher: the launch can’t be saved: {e}"),
        }
        self.close_details();
        self.show_now_playing(Some(item));
        if self.filters.get().list == Some(List::Recents) {
            self.refresh(false);
        }
    }

    /// Shows the playing preset in the footer, or hides it when the player has stopped.
    fn show_now_playing(&self, item: Option<&Rc<Item>>) {
        if let Some(item) = item {
            self.now_playing_name.set_label(&item.name);
        }
        self.now_playing_bar.set_visible(item.is_some());
        self.now_playing.replace(item.cloned());
    }

    // ---- Columns ----

    fn set_landscape(&self, landscape: bool) {
        if self.landscape.replace(Some(landscape)) == Some(landscape) {
            return;
        }
        let (fewest, most, _) = if landscape { LANDSCAPE_COLUMNS } else { PORTRAIT_COLUMNS };
        let (portrait_choice, landscape_choice) = self.columns.get();
        let columns = if landscape { landscape_choice } else { portrait_choice };
        // Left is more and smaller tiles, right fewer and bigger: the value is minus the columns,
        // so the scale fills from the left up to its handle.
        let scale = &self.columns_scale;
        scale.clear_marks();
        scale.set_range(-(most as f64), -(fewest as f64));
        scale.set_increments(1.0, 1.0);
        for count in fewest..=most {
            scale.add_mark(-(count as f64), gtk::PositionType::Bottom, Some(&count.to_string()));
        }
        scale.set_value(-(columns as f64));
        self.apply_columns(columns);
        if let Some((details, _)) = self.details.borrow().as_ref() {
            details.arrange(landscape);
        }
    }

    fn choose_columns(&self, columns: usize) {
        let Some(landscape) = self.landscape.get() else { return };
        let (portrait, landscape_choice) = self.columns.get();
        self.columns.set(if landscape { (portrait, columns) } else { (columns, landscape_choice) });
        self.apply_columns(columns);
    }

    fn apply_columns(&self, columns: usize) {
        if columns == self.grid.columns() && self.grid.geometry().is_some() {
            return;
        }
        let (width, height) = self.settings.borrow().preview_size;
        self.grid.set_layout(columns, f64::from(height) / f64::from(width));
        self.sync_tiles(false);
    }

    // ---- Search and filters ----

    fn search_soon(self: &Rc<Self>) {
        if let Some(timer) = self.search_timer.take() {
            timer.remove();
        }
        let this = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(SEARCH_DELAY, move || {
            if let Some(this) = this.upgrade() {
                this.search_timer.take();
                this.search_now();
            }
        });
        self.search_timer.replace(Some(timer));
    }

    fn search_now(&self) {
        if let Some(timer) = self.search_timer.take() {
            timer.remove();
        }
        let words = search_words(&self.search.text());
        if *self.words.borrow() != words {
            // Searching leaves preferences like Cancel does.
            self.dismiss_preferences();
            self.words.replace(words);
            self.refresh(false);
        }
    }

    /// Shows the popup with the filters as they are.
    fn open_popup(&self) {
        if self.popup.is_visible() || !self.ready.get() {
            return;
        }
        self.stop_preview();
        self.show_filters(self.filters.get());
        self.scrim.set_visible(true);
        self.popup.set_visible(true);
    }

    /// Closes the popup. Changes not applied are forgotten.
    fn close_popup(&self) {
        self.scrim.set_visible(false);
        self.popup.set_visible(false);
        // So that the next tap on the search field opens it again, and the on-screen keyboard goes.
        self.unfocus();
    }

    fn unfocus(&self) {
        let window = self.root.upgrade().and_then(|root| root.root()).and_downcast::<gtk::Window>();
        if let Some(window) = window {
            gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
        }
    }

    fn show_filters(&self, filters: Filters) {
        self.syncing.set(true);
        self.favorites.set_active(filters.list == Some(List::Favorites));
        self.recents.set_active(filters.list == Some(List::Recents));
        self.performance.set_selected(performance_stop(filters.performance));
        self.intensity.set_selected(intensity_stop(filters.intensity));
        self.no_flashing.set_active(filters.no_flashing);
        self.filter_controls.set_sensitive(filters.list.is_none());
        self.syncing.set(false);
    }

    /// Favorites or Recents, or neither, takes effect at once.
    fn choose_list(&self, list: Option<List>) {
        self.dismiss_preferences();
        let filters = Filters { list, ..self.filters.get() };
        self.show_filters(filters);
        self.filters.set(filters);
        self.close_popup();
        self.refresh(false);
    }

    fn apply_filters(&self) {
        let filters = Filters {
            list: self.filters.get().list,
            performance: performance_at(self.performance.selected()),
            intensity: intensity_at(self.intensity.selected()),
            no_flashing: self.no_flashing.is_active(),
        };
        // Filtering leaves preferences like Cancel does.
        self.dismiss_preferences();
        self.close_popup();
        if filters != self.filters.replace(filters) {
            self.refresh(false);
        }
    }

    // ---- Preferences ----

    /// Shows preferences in place of the results and footer, with Cancel and Save in the header.
    fn open_preferences(self: &Rc<Self>) {
        if self.preferences.borrow().is_some() {
            return;
        }
        self.close_popup();
        self.close_details();
        self.stop_preview();
        let this = Rc::downgrade(self);
        let preferences = Preferences::new(move |closed| {
            // Once the page's own handler is done with.
            let this = this.clone();
            glib::idle_add_local_once(move || {
                if let Some(this) = this.upgrade() {
                    this.preferences_closed(closed);
                }
            });
        });
        let preferences = match preferences {
            Ok(preferences) => preferences,
            Err(e) => return eprintln!("projectm-launcher: preferences can’t be opened: {e}"),
        };
        self.preferences_page.append(&preferences.page);
        self.preferences_page.set_visible(true);
        self.browse_page.set_visible(false);
        self.header.set_end_widget(Some(&preferences.actions));
        self.preferences.replace(Some(preferences));
    }

    /// Back to the results, with nothing saved.
    fn dismiss_preferences(&self) {
        let Some(preferences) = self.preferences.take() else { return };
        self.preferences_page.remove(&preferences.page);
        self.preferences_page.set_visible(false);
        self.browse_page.set_visible(true);
        self.header.set_end_widget(Some(&self.header_end));
    }

    fn preferences_closed(self: &Rc<Self>, closed: Closed) {
        self.dismiss_preferences();
        match closed {
            Closed::Canceled => {}
            Closed::Saved => self.reload_settings(),
            Closed::Rebuild => {
                // The player would skew the performance profiles.
                player::close();
                if let Some(rebuild) = self.rebuild.borrow().as_ref() {
                    rebuild();
                }
            }
        }
    }

    /// Takes in saved preferences: the open player gets the new gain, and a new frame rate changes
    /// the performance levels.
    fn reload_settings(self: &Rc<Self>) {
        let settings = match self.inventory.borrow().settings() {
            Ok(settings) => settings,
            Err(e) => return eprintln!("projectm-launcher: the settings can’t be read: {e}"),
        };
        let fps_changed = self.settings.borrow().fps != settings.fps;
        if settings.audio_source == AudioSource::Microphone {
            player::set_gain(self.microphone_gain(&settings));
        }
        self.settings.replace(settings);
        if fps_changed {
            self.load();
        }
    }

    /// The gain of the chosen microphone; 0 for System audio.
    fn microphone_gain(&self, settings: &Settings) -> f64 {
        if settings.audio_source != AudioSource::Microphone {
            return 0.0;
        }
        let key = microphones::gain_key(settings.microphone.as_deref());
        self.inventory.borrow().microphone_gain(key).unwrap_or_else(|e| {
            eprintln!("projectm-launcher: the microphone gain can’t be read: {e}");
            0.0
        })
    }

    fn save_audio_source(&self, source: AudioSource) {
        let mut settings = self.settings.borrow_mut();
        if settings.audio_source == source {
            return;
        }
        settings.audio_source = source;
        if let Err(e) = self.inventory.borrow_mut().save_settings(&settings) {
            eprintln!("projectm-launcher: the audio source can’t be saved: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, cost: Option<Cost>, intensity: u8, flashing: bool, favorite: bool, launched: Option<i64>) -> Rc<Item> {
        Rc::new(Item {
            id: 0,
            name: name.into(),
            haystack: format!("{name} folder/{name}.milk").to_lowercase(),
            thumb: PathBuf::new(),
            clip: PathBuf::new(),
            cost,
            intensity,
            flashing,
            favorite: Cell::new(favorite),
            last_launched: Cell::new(launched),
            path: format!("folder/{name}.milk"),
            about: About::default(),
        })
    }

    fn names(items: &[Rc<Item>]) -> Vec<&str> {
        items.iter().map(|i| i.name.as_str()).collect()
    }

    fn sample() -> Vec<Rc<Item>> {
        vec![
            item("Calm Lake", Some(Cost::Light), 1, false, true, Some(30)),
            item("Fire Storm", Some(Cost::Heavy), 5, true, false, Some(10)),
            item("Lake Fire", Some(Cost::Medium), 3, false, true, None),
            item("Old Spiral", Some(Cost::Extreme), 4, false, false, None),
            item("Unmeasured", None, 2, false, false, Some(20)),
        ]
    }

    #[test]
    fn filters_default_to_everything() {
        assert_eq!(names(&Filters::default().select(&sample())).len(), 5);
    }

    #[test]
    fn levels_and_flashing() {
        let items = sample();
        let level = |name: &str| {
            let stop = LEVELS.iter().position(|l| *l == name).unwrap();
            Filters { performance: performance_at(stop), ..Filters::default() }
        };
        assert_eq!(level("Any").select(&items).len(), 5);
        assert_eq!(names(&level("Light").select(&items)), ["Calm Lake"]);
        assert_eq!(names(&level("Medium").select(&items)), ["Lake Fire"]);
        assert_eq!(names(&level("Heavy").select(&items)), ["Fire Storm"]);
        assert_eq!(names(&level("Extreme").select(&items)), ["Old Spiral"]);
        let intensity = |stop: usize| Filters { intensity: intensity_at(stop), ..Filters::default() };
        assert_eq!(intensity(0).select(&items).len(), 5);
        assert_eq!(names(&intensity(5).select(&items)), ["Fire Storm"]);
        // Only that level, not the ones around it.
        assert_eq!(names(&intensity(3).select(&items)), ["Lake Fire"]);
        let calm = Filters { no_flashing: true, ..Filters::default() };
        assert_eq!(names(&calm.select(&items)), ["Calm Lake", "Lake Fire", "Old Spiral", "Unmeasured"]);
    }

    #[test]
    fn lists_set_the_filters_aside() {
        let items = sample();
        let favorites = Filters { list: Some(List::Favorites), performance: Some(Cost::Heavy), ..Filters::default() };
        assert_eq!(names(&favorites.select(&items)), ["Calm Lake", "Lake Fire"]);
        let recents = Filters { list: Some(List::Recents), no_flashing: true, ..Filters::default() };
        assert_eq!(names(&recents.select(&items)), ["Calm Lake", "Unmeasured", "Fire Storm"]);
    }

    #[test]
    fn search_needs_every_word_in_any_order() {
        let items = sample();
        let found = |search: &str| -> Vec<String> {
            let words = search_words(search);
            items.iter().filter(|i| i.matches(&words)).map(|i| i.name.clone()).collect()
        };
        assert_eq!(found("fire LAKE"), ["Lake Fire"]);
        assert_eq!(found("  lake "), ["Calm Lake", "Lake Fire"]);
        assert_eq!(found("folder"), ["Calm Lake", "Fire Storm", "Lake Fire", "Old Spiral", "Unmeasured"]);
        assert!(found("ocean").is_empty());
    }

    #[test]
    fn shuffling_keeps_every_item() {
        let mut numbers: Vec<u32> = (0..100).collect();
        shuffle(&mut numbers, 42);
        assert_ne!(numbers, (0..100).collect::<Vec<_>>());
        numbers.sort();
        assert_eq!(numbers, (0..100).collect::<Vec<_>>());
    }

    #[test]
    fn stop_readouts() {
        assert_eq!(describe_stop(&LEVELS, 0), "Any");
        assert_eq!(describe_stop(&LEVELS, 2), "Medium");
        assert_eq!(describe_stop(&INTENSITIES, 1), "1");
        assert_eq!(describe_stop(&INTENSITIES, 5), "5");
    }

    #[test]
    fn stops_and_filters_match() {
        for stop in 0..LEVELS.len() {
            assert_eq!(performance_stop(performance_at(stop)), stop);
        }
        for stop in 0..INTENSITIES.len() {
            assert_eq!(intensity_stop(intensity_at(stop)), stop);
        }
        assert_eq!(performance_at(0), None);
        assert_eq!(performance_at(1), Some(Cost::Light));
        assert_eq!(intensity_at(2), Some(2));
    }
}
