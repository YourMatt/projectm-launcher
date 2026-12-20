//! A vertically scrolling area with the design's scrollbar: always visible while there is something
//! to scroll, and drawn over the content's edge, so that it doesn't push the content off center.

use gtk::glib;
use gtk::prelude::*;

pub fn scroller(content: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let area = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        // Scrolls, but leaves showing a scrollbar to us.
        .vscrollbar_policy(gtk::PolicyType::External)
        .child(content)
        .build();

    let position = area.vadjustment();
    let scrollbar = gtk::Scrollbar::builder()
        .orientation(gtk::Orientation::Vertical)
        .adjustment(&position)
        .halign(gtk::Align::End)
        .visible(false)
        .css_classes(["scroller"])
        .build();
    position.connect_changed(glib::clone!(
        #[weak]
        scrollbar,
        move |position| scrollbar.set_visible(position.upper() - position.lower() > position.page_size())
    ));

    let overlay = gtk::Overlay::builder().child(&area).vexpand(true).build();
    overlay.add_overlay(&scrollbar);
    overlay.upcast()
}
