//! Building blocks the screens share.

use crate::gradient_label::GradientLabel;
use crate::scroller::scroller;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};

macro_rules! icon {
    ($name:literal, $size:literal) => {
        $crate::widgets::svg_icon(include_bytes!(concat!("../icons/", $name, ".svg")), $size)
    };
}
pub(crate) use icon;

/// A whole screen: the header with the app's name, and scrolling content in a centered column.
pub fn screen(header_end: Option<&gtk::Widget>, content: &gtk::Box) -> gtk::Box {
    let title = app_title();
    title.set_hexpand(true);

    let header = gtk::Box::builder().css_classes(["app-header"]).build();
    header.append(&title);
    if let Some(end) = header_end {
        header.append(end);
    }

    let screen = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["screen"]).build();
    screen.append(&header);
    screen.append(&scroller(
        &adw::Clamp::builder().maximum_size(960).tightening_threshold(960).child(content).build(),
    ));
    screen
}

/// The logo and the app's name, at the start of the header.
pub fn app_title() -> gtk::Box {
    let logo = gtk::Image::from_paintable(Some(
        &gdk::Texture::from_bytes(&glib::Bytes::from_static(include_bytes!("../icons/logo.png"))).expect("valid logo"),
    ));
    // About 62 px tall on screen; the width follows the picture.
    logo.set_pixel_size(51);
    logo.set_valign(gtk::Align::Center);
    logo.set_accessible_role(gtk::AccessibleRole::Presentation);
    logo.add_css_class("app-logo");

    let name = GradientLabel::new("Launcher").with_shadow();
    name.add_css_class("app-name");

    let title = gtk::Box::builder().halign(gtk::Align::Start).valign(gtk::Align::Center).css_classes(["app-title"]).build();
    title.append(&logo);
    title.append(&name);
    title
}

/// The large text at the top of a screen.
pub fn introduction(eyebrow: &str, title: &gtk::Label, lead: &gtk::Label) -> gtk::Box {
    let introduction = column(8, "introduction");
    introduction.append(&label(eyebrow, "eyebrow"));
    introduction.append(title);
    introduction.append(lead);
    introduction
}

/// Figures side by side, equally wide.
pub fn stats(stats: &[&Stat]) -> gtk::Box {
    let row = gtk::Box::builder().spacing(13).homogeneous(true).css_classes(["stats"]).build();
    for stat in stats {
        row.append(&stat.widget);
    }
    row
}

pub fn meter(bar: &gtk::ProgressBar, text: &gtk::Label) -> gtk::Box {
    let meter = column(8, "meter-area");
    meter.append(bar);
    meter.append(text);
    meter
}

/// A figure with its name and a note below.
pub struct Stat {
    pub widget: gtk::Box,
    pub value: gtk::Label,
    pub note: gtk::Label,
}

impl Stat {
    pub fn new(name: &str, accent: bool) -> Self {
        let widget = column(4, "stat");
        let value = label("—", "stat-value");
        set_class(&value, "accent", accent);
        let note = text("", "note");
        widget.append(&value);
        widget.append(&label(name, "stat-name"));
        widget.append(&note);
        Self { widget, value, note }
    }
}

pub fn say(label: &gtk::Label, text: &str, problem: bool) {
    label.set_label(text);
    set_class(label, "problem", problem);
}

pub fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

pub fn column(spacing: i32, class: &str) -> gtk::Box {
    gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(spacing).css_classes([class]).build()
}

/// A label on one line.
pub fn label(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes([class]).build()
}

/// A label that wraps.
pub fn text(text: &str, class: &str) -> gtk::Label {
    let label = label(text, class);
    label.set_wrap(true);
    label
}

pub fn button(label: &str, width: i32) -> gtk::Button {
    gtk::Button::builder().label(label).width_request(width).valign(gtk::Align::Center).css_classes(["raised"]).build()
}

pub fn svg_icon(svg: &'static [u8], size: i32) -> gtk::Image {
    let image = gtk::Image::from_gicon(&gio::BytesIcon::new(&glib::Bytes::from_static(svg)));
    image.set_pixel_size(size);
    image.set_accessible_role(gtk::AccessibleRole::Presentation);
    image
}

/// A picture in a frame of a fixed size, whatever size the picture itself has. Others can be laid
/// over it.
pub fn framed(picture: &impl IsA<gtk::Widget>, (width, height): (i32, i32)) -> gtk::Overlay {
    let frame = gtk::Overlay::builder()
        .child(&gtk::Box::builder().width_request(width).height_request(height).build())
        .halign(gtk::Align::Start)
        .valign(gtk::Align::Start)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["frame"])
        .build();
    frame.add_overlay(picture);
    frame
}

pub fn divider() -> gtk::Box {
    gtk::Box::builder().css_classes(["divider"]).build()
}

/// A card's heading, with room for something at its end.
pub fn heading(icon: gtk::Image, title: &str, description: Option<&gtk::Label>) -> gtk::Box {
    heading_row(icon, &label(title, "card-title"), description)
}

/// A card heading with `beside` just after the title, on its line.
pub fn heading_beside(icon: gtk::Image, title: &str, beside: &impl IsA<gtk::Widget>) -> gtk::Box {
    let title = label(title, "card-title");
    let line = gtk::Box::builder().spacing(10).build();
    for widget in [title.upcast_ref::<gtk::Widget>(), beside.upcast_ref()] {
        widget.set_valign(gtk::Align::BaselineFill);
        line.append(widget);
    }
    heading_row(icon, &line, None)
}

fn heading_row(icon: gtk::Image, title: &impl IsA<gtk::Widget>, description: Option<&gtk::Label>) -> gtk::Box {
    let well = gtk::Box::builder().valign(gtk::Align::Center).hexpand(false).css_classes(["icon-well"]).build();
    icon.set_hexpand(true);
    well.append(&icon);

    let copy = column(2, "copy");
    copy.set_hexpand(true);
    copy.set_valign(gtk::Align::Center);
    copy.append(title);
    if let Some(description) = description {
        copy.append(description);
    }

    let heading = gtk::Box::builder().spacing(15).css_classes(["card-heading"]).build();
    heading.append(&well);
    heading.append(&copy);
    heading
}
