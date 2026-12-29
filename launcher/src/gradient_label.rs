//! A label filled with the design's white-to-gray gradient. GTK's CSS can't clip a background to
//! text, so the text is drawn as a mask over the gradient.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, graphene, gsk};

glib::wrapper! {
    pub struct GradientLabel(ObjectSubclass<imp::GradientLabel>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl GradientLabel {
    pub fn new(text: &str) -> Self {
        let this: Self = glib::Object::new();
        this.imp().label.set_label(text);
        this.set_valign(gtk::Align::Center);
        this
    }

    /// Casts the design's soft drop shadow under the text.
    pub fn with_shadow(self) -> Self {
        self.imp().shadow.set(true);
        self
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct GradientLabel {
        pub label: gtk::Label,
        pub shadow: std::cell::Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GradientLabel {
        const NAME: &'static str = "GradientLabel";
        type Type = super::GradientLabel;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for GradientLabel {
        fn constructed(&self) {
            self.parent_constructed();
            self.label.set_parent(&*self.obj());
        }

        fn dispose(&self) {
            self.label.unparent();
        }
    }

    impl WidgetImpl for GradientLabel {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let widget: &gtk::Widget = obj.upcast_ref();
            let (width, height) = (widget.width() as f32, widget.height() as f32);
            let stop = |offset, color: &str| gsk::ColorStop::new(offset, gdk::RGBA::parse(color).expect("valid color"));
            if self.shadow.get() {
                // The shadow is cast by the plain text, which the gradient then covers.
                let shadow = gsk::Shadow::new(gdk::RGBA::new(0.0, 0.0, 0.0, 0.78), 0.0, 1.33, 1.33);
                snapshot.push_shadow(&[shadow]);
                widget.snapshot_child(&self.label, snapshot);
                snapshot.pop();
            }
            snapshot.push_mask(gsk::MaskMode::Alpha);
            widget.snapshot_child(&self.label, snapshot);
            snapshot.pop();
            snapshot.append_linear_gradient(
                &graphene::Rect::new(0.0, 0.0, width, height),
                &graphene::Point::new(0.0, 0.0),
                &graphene::Point::new(0.0, height),
                &[stop(0.0, "#ffffff"), stop(0.58, "#f5f7fa"), stop(1.0, "#c9d2de")],
            );
            snapshot.pop();
        }
    }
}
