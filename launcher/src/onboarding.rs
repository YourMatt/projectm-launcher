//! First-time setup.

use crate::gradient_label::GradientLabel;
use gtk::prelude::*;

pub fn screen() -> gtk::Widget {
    let title = GradientLabel::new("ProjectM Launcher");
    title.add_css_class("app-name");

    let header = gtk::Box::builder().css_classes(["app-header"]).build();
    header.append(&title);

    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).build();

    let screen = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["screen"]).build();
    screen.append(&header);
    screen.append(&content);
    screen.upcast()
}
