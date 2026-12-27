//! Holds one child at a fixed shape: as wide as it is given, and as tall as that width calls for.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

glib::wrapper! {
    pub struct RatioBin(ObjectSubclass<imp::RatioBin>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl RatioBin {
    /// `ratio` is the height over the width.
    pub fn new(child: &impl IsA<gtk::Widget>, ratio: f64) -> Self {
        let bin: Self = glib::Object::new();
        bin.imp().ratio.set(ratio);
        child.set_parent(&bin);
        bin
    }
}

mod imp {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    pub struct RatioBin {
        pub ratio: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RatioBin {
        const NAME: &'static str = "PlRatioBin";
        type Type = super::RatioBin;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for RatioBin {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RatioBin {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                // Takes any width; whoever holds it decides.
                gtk::Orientation::Horizontal => (1, 1, -1, -1),
                _ => {
                    let height = if for_size > 0 { (f64::from(for_size) * self.ratio.get()).round() as i32 } else { 1 };
                    (height, height, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.obj().first_child() {
                child.allocate(width, height, baseline, None);
            }
        }
    }
}
