//! The details pane: a preset's clip, how heavy and how intense it is, and the button that starts
//! it, in a modal over the dimmed browser.
//!
//! In portrait the clip runs across the top with the cards in a row below it. In landscape the
//! clip is on the left, with the cards, the screen choice and the start button in a column of fixed
//! width on its right.

use crate::film::{Decoder, FRAME_TIME};
use crate::ratio_bin::RatioBin;
use crate::widgets::{column, divider, icon, label};
use gtk::prelude::*;
use gtk::{gdk, glib};
use projectm_inventory::Cost;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The frame rate the frame-rate meter is full at: the screen's refresh rate.
const SMOOTH_FPS: f64 = 60.0;
/// The landscape column's width.
const COLUMN_WIDTH: i32 = 347;
/// Clips are 3:2.
const CLIP_RATIO: f64 = 2.0 / 3.0;

/// One of the cards: a word for how much, a meter, and the numbers behind it.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub name: &'static str,
    pub title: String,
    /// How full the meter is, from 0 to 1.
    pub fill: f64,
    /// The words at the meter's two ends.
    pub ends: (&'static str, &'static str),
    pub note: String,
}

/// How hard the preset works the tablet, from its profile at the chosen frame rate.
///
/// The meter shows the busier of CPU and GPU as a share of the time each frame has, from 0 to
/// 200%. The title is the performance filter's level for `cost`: roughly, up to 100% is Light (if
/// the GPU also stays under 60%), up to 150% Moderate, up to 300% Heavy, beyond that Extreme.
pub fn load_card(cost: Option<Cost>, est_fps: Option<f64>, cpu_ms: Option<f64>, gpu_ms: Option<f64>, fps: u32) -> Card {
    let title = match cost {
        Some(Cost::Light) => "Light",
        Some(Cost::Medium) => "Moderate",
        Some(Cost::Heavy) => "Heavy",
        Some(Cost::Extreme) => "Extreme",
        None => "Unknown",
    };
    let budget = 1000.0 / f64::from(fps.max(1));
    let share = |ms: f64| format!("{:.0}%", ms / budget * 100.0);
    let note = match (cpu_ms, gpu_ms) {
        (Some(cpu), Some(gpu)) => format!("CPU {} · GPU {}", share(cpu), share(gpu)),
        (Some(cpu), None) => format!("CPU {}", share(cpu)),
        (None, Some(gpu)) => format!("GPU {}", share(gpu)),
        (None, None) => String::new(),
    };
    let fill = est_fps.filter(|f| *f > 0.0).map_or(0.0, |f| (f64::from(fps) / f / 2.0).clamp(0.0, 1.0));
    Card { name: "System load", title: title.into(), fill, ends: ("Light", "Heavy"), note }
}

/// How fast the preset can play, measured at `size`: High with room to spare over the chosen frame
/// rate (half as much again), Medium if it just reaches it, Low below.
pub fn frame_rate_card(est_fps: Option<f64>, size: (u32, u32), fps: u32) -> Card {
    let target = f64::from(fps);
    let (title, fill, note) = match est_fps {
        Some(est) => {
            let title = if est >= target * 1.5 {
                "High"
            } else if est >= target {
                "Medium"
            } else {
                "Low"
            };
            (title, (est / SMOOTH_FPS).clamp(0.0, 1.0), format!("{est:.0} fps at {} × {}", size.0, size.1))
        }
        None => ("Unknown", 0.0, String::new()),
    };
    Card { name: "Frame rate", title: title.into(), fill, ends: ("Choppy", "Smooth"), note }
}

/// How intense the preset is, from its score of 1 to 5: Low for 1 and 2, Moderate for 3, High
/// for 4 and 5 (rounded, as with the intensity filter). The note says how its color change and
/// motion compare with presets in general.
pub fn intensity_card(score: f64, color_change_level: f64, motion_level: f64) -> Card {
    let title = match score.round() as i64 {
        ..=2 => "Low",
        3 => "Moderate",
        _ => "High",
    };
    let word = |level: f64| {
        if level < -0.5 {
            "low"
        } else if level > 0.5 {
            "high"
        } else {
            "medium"
        }
    };
    let note = format!("Color change {} · motion {}", word(color_change_level), word(motion_level));
    Card { name: "Intensity", title: title.into(), fill: (score / 5.0).clamp(0.0, 1.0), ends: ("Mellow", "Intense"), note }
}

/// What the pane shows.
pub struct Facts {
    pub name: String,
    /// The preset's place in the presets folder.
    pub file: String,
    pub thumb: PathBuf,
    pub clip: PathBuf,
    pub favorite: bool,
    pub cards: [Card; 3],
}

/// The pane. Its owner adds [`Self::layer`] over the browser and wires up the buttons.
pub struct Details {
    /// The dim, with the modal centered on it. Tapping the dim around the modal closes the pane
    /// (see [`Self::is_dim`]).
    pub layer: gtk::Box,
    modal: gtk::Box,
    pub heart: gtk::ToggleButton,
    pub close: gtk::Button,
    /// The screen choice, shown only with an external screen attached.
    pub screens: gtk::Box,
    pub this_screen: gtk::ToggleButton,
    pub external: gtk::ToggleButton,
    pub start: gtk::Button,
    body: gtk::Box,
    clip: RatioBin,
    picture: gtk::Picture,
    cards: gtk::Box,
    divider: gtk::Box,
    landscape: Cell<Option<bool>>,
    playback: RefCell<Option<gtk::TickCallbackId>>,
}

impl Details {
    pub fn new(facts: Facts) -> Self {
        let name = label(&facts.name, "details-title");
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        name.set_max_width_chars(1);
        name.set_tooltip_text(Some(&facts.name));
        let file = label(&facts.file, "details-file");
        file.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        file.set_max_width_chars(1);
        let names = column(5, "details-names");
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        names.append(&name);
        names.append(&file);
        let heart = gtk::ToggleButton::builder()
            .active(facts.favorite)
            .valign(gtk::Align::Center)
            .focus_on_click(false)
            .tooltip_text("Favorite")
            .css_classes(["details-heart"])
            .build();
        let close = gtk::Button::builder()
            .child(&icon!("close", 20))
            .valign(gtk::Align::Center)
            .focus_on_click(false)
            .tooltip_text("Close")
            .css_classes(["raised", "square", "details-close"])
            .build();
        let title_row = gtk::Box::builder().spacing(16).build();
        title_row.append(&names);
        title_row.append(&heart);
        title_row.append(&close);

        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        if let Ok(thumb) = gdk::Texture::from_filename(&facts.thumb) {
            picture.set_paintable(Some(&thumb));
        }
        let clip = RatioBin::new(&picture, CLIP_RATIO);
        clip.set_overflow(gtk::Overflow::Hidden);
        clip.add_css_class("details-clip");

        let cards = gtk::Box::builder().spacing(13).homogeneous(true).build();
        for card in &facts.cards {
            cards.append(&card_widget(card));
        }

        let segment = |image: gtk::Image, name: &str| {
            let inside = column(4, "segment-inside");
            inside.set_valign(gtk::Align::Center);
            image.set_halign(gtk::Align::Center);
            inside.append(&image);
            inside.append(&gtk::Label::new(Some(name)));
            gtk::ToggleButton::builder().child(&inside).focus_on_click(false).css_classes(["segment"]).build()
        };
        let this_screen = segment(icon!("screen-tablet", 21), "This screen");
        let external = segment(icon!("screen-external", 21), "External");
        let both = segment(icon!("screen-both", 21), "Both");
        external.set_group(Some(&this_screen));
        both.set_group(Some(&this_screen));
        // The player can't show on two screens at once yet.
        both.set_sensitive(false);
        both.set_tooltip_text(Some("Not available yet"));
        let screens = gtk::Box::builder().homogeneous(true).css_classes(["audio-switch", "screen-switch"]).build();
        screens.append(&this_screen);
        screens.append(&external);
        screens.append(&both);

        let start = gtk::Button::builder().label("Start preset").css_classes(["raised", "start", "details-start"]).build();

        let body = column(21, "details-body");
        let modal = column(21, "details");
        modal.set_valign(gtk::Align::Center);
        modal.set_vexpand(true);
        modal.append(&title_row);
        modal.append(&body);
        // A box rather than an overlay, so that the modal is measured at the width it gets: its
        // clip's height follows its width.
        let layer = column(0, "details-dim");
        layer.append(&modal);

        let details = Self {
            layer,
            modal,
            heart,
            close,
            screens,
            this_screen,
            external,
            start,
            body,
            clip,
            picture,
            cards,
            divider: divider(),
            landscape: Cell::default(),
            playback: RefCell::default(),
        };
        details.show_favorite(facts.favorite);
        details.playback.replace(Some(play_clip(&details.picture, facts.clip)));
        details
    }

    /// Whether a point on the layer is on the dim, not the modal.
    pub fn is_dim(&self, x: f64, y: f64) -> bool {
        self.layer.pick(x, y, gtk::PickFlags::DEFAULT).is_none_or(|w| !w.is_ancestor(&self.modal) && w != self.modal)
    }

    pub fn show_favorite(&self, favorite: bool) {
        if self.heart.is_active() != favorite {
            self.heart.set_active(favorite);
        }
        self.heart.set_child(Some(&if favorite { icon!("heart-raised-filled", 47) } else { icon!("heart-raised", 47) }));
    }

    /// Lays the pane out for the orientation.
    pub fn arrange(&self, landscape: bool) {
        if self.landscape.replace(Some(landscape)) == Some(landscape) {
            return;
        }
        for widget in [self.clip.upcast_ref::<gtk::Widget>(), self.cards.upcast_ref(), self.divider.upcast_ref()] {
            detach(widget);
        }
        detach(&self.screens);
        detach(&self.start);
        while let Some(child) = self.body.first_child() {
            self.body.remove(&child);
        }
        if landscape {
            self.cards.set_orientation(gtk::Orientation::Vertical);
            self.start.set_hexpand(false);
            let spacer = || gtk::Box::builder().vexpand(true).build();
            let side = column(13, "details-column");
            side.set_width_request(COLUMN_WIDTH);
            // Exactly that wide: its labels would otherwise give it a share of the spare width.
            side.set_hexpand(false);
            side.append(&self.cards);
            // The divider stays halfway between the cards and the screen choice, which keeps to
            // the bottom with the start button.
            side.append(&spacer());
            side.append(&self.divider);
            side.append(&spacer());
            side.append(&self.screens);
            side.append(&self.start);
            self.clip.set_hexpand(true);
            self.clip.set_valign(gtk::Align::Start);
            let row = gtk::Box::builder().spacing(27).build();
            row.append(&self.clip);
            row.append(&side);
            self.body.append(&row);
        } else {
            self.cards.set_orientation(gtk::Orientation::Horizontal);
            self.clip.set_valign(gtk::Align::Fill);
            self.start.set_hexpand(true);
            let actions = gtk::Box::builder().spacing(9).build();
            actions.append(&self.screens);
            actions.append(&self.start);
            self.body.append(&self.clip);
            self.body.append(&self.cards);
            self.body.append(&self.divider);
            self.body.append(&actions);
        }
    }

    /// Stops the clip.
    pub fn stop(&self) {
        if let Some(tick) = self.playback.take() {
            tick.remove();
        }
    }
}

impl Drop for Details {
    fn drop(&mut self) {
        self.stop();
    }
}

fn card_widget(card: &Card) -> gtk::Box {
    let widget = column(5, "stat");
    widget.add_css_class("detail-card");
    let title = label(&card.title, "stat-value");
    title.add_css_class("small");
    title.add_css_class("accent");
    widget.append(&title);
    widget.append(&label(card.name, "stat-name"));
    let meter = gtk::ProgressBar::builder().fraction(card.fill).css_classes(["meter", "thin"]).build();
    widget.append(&meter);
    let ends = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let low = label(card.ends.0, "meter-end");
    low.set_hexpand(true);
    let high = label(card.ends.1, "meter-end");
    high.set_xalign(1.0);
    ends.append(&low);
    ends.append(&high);
    widget.append(&ends);
    let note = label(&card.note, "note");
    note.set_ellipsize(gtk::pango::EllipsizeMode::End);
    note.set_max_width_chars(1);
    widget.append(&note);
    widget
}

fn detach(widget: &impl IsA<gtk::Widget>) {
    if let Some(parent) = widget.parent().and_downcast::<gtk::Box>() {
        parent.remove(widget);
    }
}

/// The decoder for a clip at one size, or `None` if it couldn't be started at that size.
struct Clip {
    size: (i32, i32),
    decoder: Option<Decoder>,
}

/// Plays `clip` in `picture` over and over, decoded at the picture's size in pixels, and again
/// whenever that size changes much, as on turning the tablet.
fn play_clip(picture: &gtk::Picture, clip: PathBuf) -> gtk::TickCallbackId {
    let current = RefCell::new(None::<Clip>);
    let shown = Cell::new(None::<Instant>);
    picture.add_tick_callback(move |picture, _| {
        if picture.is_mapped() {
            let scale = picture.native().and_then(|n| n.surface()).map_or(1.0, |s| s.scale());
            let pixels = |side: i32| (f64::from(side) * scale).round() as i32;
            let size = (pixels(picture.width()), pixels(picture.height()));
            if size.0 >= 2 && size.1 >= 2 {
                show_next_frame(picture, &clip, size, &current, &shown);
            }
        }
        glib::ControlFlow::Continue
    })
}

fn show_next_frame(
    picture: &gtk::Picture,
    clip: &Path,
    size: (i32, i32),
    current: &RefCell<Option<Clip>>,
    shown: &Cell<Option<Instant>>,
) {
    let far = |a: i32, b: i32| (a - b).abs() * 10 > b;
    let stale = current.borrow().as_ref().is_none_or(|c| far(c.size.0, size.0) || far(c.size.1, size.1));
    if stale {
        let decoder = Decoder::new(clip, (size.0 as usize, size.1 as usize));
        current.replace(Some(Clip { size, decoder }));
        shown.set(None);
    }
    let now = Instant::now();
    if shown.get().is_some_and(|last| now - last < FRAME_TIME) {
        return;
    }
    let frame = current.borrow().as_ref().and_then(|c| c.decoder.as_ref()).and_then(Decoder::next);
    if let Some(frame) = frame {
        let on_time = shown.get().map(|last| last + FRAME_TIME).filter(|t| now - *t < FRAME_TIME);
        shown.set(Some(on_time.unwrap_or(now)));
        picture.set_paintable(Some(&frame));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_follows_the_cost_and_the_busier_side() {
        // 18.9 ms of CPU and 9.8 ms of GPU at 30 fps, as in the design.
        let card = load_card(Some(Cost::Light), Some(52.0), Some(18.9), Some(9.8), 30);
        assert_eq!(card.title, "Light");
        assert_eq!(card.note, "CPU 57% · GPU 29%");
        assert!((card.fill - 30.0 / 52.0 / 2.0).abs() < 1e-9);
        assert_eq!(load_card(Some(Cost::Medium), Some(25.0), None, None, 30).title, "Moderate");
        // Far too heavy still only fills the meter.
        assert_eq!(load_card(Some(Cost::Extreme), Some(5.0), None, Some(90.0), 30).fill, 1.0);
        assert_eq!(load_card(Some(Cost::Extreme), Some(5.0), None, Some(90.0), 30).note, "GPU 270%");
        assert_eq!(load_card(Some(Cost::Extreme), Some(5.0), None, None, 30).title, "Extreme");
    }

    #[test]
    fn frame_rate_compares_with_the_chosen_rate() {
        let card = frame_rate_card(Some(52.4), (2160, 1440), 30);
        assert_eq!((card.title.as_str(), card.note.as_str()), ("High", "52 fps at 2160 × 1440"));
        assert_eq!(frame_rate_card(Some(40.0), (1, 1), 30).title, "Medium");
        assert_eq!(frame_rate_card(Some(29.0), (1, 1), 30).title, "Low");
        assert_eq!(frame_rate_card(Some(90.0), (1, 1), 30).fill, 1.0);
        assert_eq!(frame_rate_card(None, (1, 1), 30).title, "Unknown");
    }

    #[test]
    fn intensity_words() {
        assert_eq!(intensity_card(2.4, 0.0, 0.0).title, "Low");
        let card = intensity_card(3.0, -0.8, 0.9);
        assert_eq!((card.title.as_str(), card.note.as_str()), ("Moderate", "Color change low · motion high"));
        assert_eq!(intensity_card(3.5, 0.0, 0.0).title, "High");
        assert!((intensity_card(3.0, 0.0, 0.0).fill - 0.6).abs() < 1e-9);
    }
}
