//! A slider with two handles that picks a range of named stops, e.g. Light to Medium. The handles
//! snap to the stops and may meet but not pass each other. Dragging or tapping moves the nearer
//! handle.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::rc::Rc;

glib::wrapper! {
    pub struct RangeSlider(ObjectSubclass<imp::RangeSlider>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl RangeSlider {
    /// Starts with the whole range selected.
    pub fn new(stops: &[&str]) -> Self {
        assert!(stops.len() >= 2, "a range needs two stops");
        let this: Self = glib::Object::new();
        this.add_css_class("range");
        let imp = this.imp();
        let part = |class: &str| {
            let part = gtk::Box::builder().css_classes([class]).can_target(false).build();
            part.set_parent(&this);
            part
        };
        imp.rail.replace(Some(part("rail")));
        imp.detents.replace(stops.iter().map(|_| part("detent")).collect());
        imp.fill.replace(Some(part("fill")));
        let labels = stops
            .iter()
            .map(|stop| {
                let label = gtk::Label::builder().label(*stop).css_classes(["stop-label"]).can_target(false).build();
                label.set_parent(&this);
                label
            })
            .collect();
        imp.labels.replace(labels);
        imp.handles.replace(
            [(); 2]
                .map(|_| {
                    let handle = part("handle");
                    let center = gtk::Box::builder().css_classes(["center"]).halign(gtk::Align::Center).valign(gtk::Align::Center).hexpand(true).build();
                    handle.append(&center);
                    handle
                })
                .into(),
        );
        imp.range.set((0, stops.len() - 1));
        this.connect_gestures();
        this
    }

    /// The selected stops, first and last, by index.
    pub fn range(&self) -> (usize, usize) {
        self.imp().range.get()
    }

    pub fn set_range(&self, (low, high): (usize, usize)) {
        let last = self.imp().labels.borrow().len() - 1;
        let range = (low.min(last), high.min(last).max(low.min(last)));
        if self.imp().range.replace(range) != range {
            self.queue_allocate();
            self.changed();
        }
    }

    pub fn is_all(&self) -> bool {
        self.range() == (0, self.imp().labels.borrow().len() - 1)
    }

    pub fn connect_changed(&self, f: impl Fn(&Self) + 'static) {
        self.imp().changed.borrow_mut().push(Rc::new(f));
    }

    fn changed(&self) {
        let handlers = self.imp().changed.borrow().clone();
        for handler in handlers {
            handler(self);
        }
    }

    /// Where each stop is across the widget.
    fn stop_positions(&self) -> Vec<f64> {
        let imp = self.imp();
        let count = imp.labels.borrow().len();
        let inset = f64::from(imp::handle_size(self).0) / 2.0;
        let span = (f64::from(self.width()) - 2.0 * inset).max(1.0);
        (0..count).map(|i| inset + span * i as f64 / (count - 1) as f64).collect()
    }

    fn nearest_stop(&self, x: f64) -> usize {
        let positions = self.stop_positions();
        let distance = |i: usize| (positions[i] - x).abs();
        (0..positions.len()).min_by(|&a, &b| distance(a).total_cmp(&distance(b))).unwrap_or(0)
    }

    fn connect_gestures(&self) {
        let drag = gtk::GestureDrag::new();
        // Which handle is moving: 0 the low one, 1 the high one.
        let moving = Rc::new(std::cell::Cell::new(0));
        drag.connect_drag_begin(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[strong]
            moving,
            move |_, x, _| {
                let stop = this.nearest_stop(x);
                let (low, high) = this.range();
                // When they meet, the side tapped on says which one moves.
                moving.set(match stop.cmp(&low) {
                    std::cmp::Ordering::Less => 0,
                    _ if stop > high => 1,
                    _ if stop.abs_diff(low) < stop.abs_diff(high) => 0,
                    _ if stop.abs_diff(low) > stop.abs_diff(high) => 1,
                    _ => usize::from(x > this.stop_positions()[low]),
                });
                this.move_handle(moving.get(), stop);
            }
        ));
        drag.connect_drag_update(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |drag, dx, _| {
                let Some((x, _)) = drag.start_point() else { return };
                this.move_handle(moving.get(), this.nearest_stop(x + dx));
            }
        ));
        self.add_controller(drag);
    }

    fn move_handle(&self, handle: usize, stop: usize) {
        let (low, high) = self.range();
        self.set_range(if handle == 0 { (stop.min(high), high) } else { (low, stop.max(low)) });
    }
}

mod imp {
    use gtk::subclass::prelude::*;
    use gtk::{glib, graphene, gsk, prelude::*};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    /// Space between the handles and the stop names.
    const LABEL_GAP: i32 = 4;

    type Handler = Rc<dyn Fn(&super::RangeSlider)>;

    #[derive(Default)]
    pub struct RangeSlider {
        pub rail: RefCell<Option<gtk::Box>>,
        pub fill: RefCell<Option<gtk::Box>>,
        pub detents: RefCell<Vec<gtk::Box>>,
        pub labels: RefCell<Vec<gtk::Label>>,
        pub handles: RefCell<Vec<gtk::Box>>,
        pub range: Cell<(usize, usize)>,
        pub changed: RefCell<Vec<Handler>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RangeSlider {
        const NAME: &'static str = "ProjectmRangeSlider";
        type Type = super::RangeSlider;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for RangeSlider {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    pub fn handle_size(slider: &super::RangeSlider) -> (i32, i32) {
        slider.imp().handles.borrow().first().map_or((24, 24), |h| natural(h))
    }

    fn natural(widget: &impl IsA<gtk::Widget>) -> (i32, i32) {
        let width = widget.measure(gtk::Orientation::Horizontal, -1).1;
        (width, widget.measure(gtk::Orientation::Vertical, width).1)
    }

    fn place(widget: &impl IsA<gtk::Widget>, x: f64, y: f64, width: i32, height: i32) {
        let at = gsk::Transform::new().translate(&graphene::Point::new(x as f32, y as f32));
        widget.allocate(width.max(0), height.max(0), -1, Some(at));
    }

    impl RangeSlider {
        fn label_height(&self) -> i32 {
            self.labels.borrow().iter().map(|l| natural(l).1).max().unwrap_or(0)
        }
    }

    impl WidgetImpl for RangeSlider {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let handle = handle_size(&self.obj());
            if orientation == gtk::Orientation::Horizontal {
                let labels: i32 = self.labels.borrow().iter().map(|l| natural(l).0).sum();
                return (handle.0 * 2, labels.max(handle.0 * 2) + handle.0, -1, -1);
            }
            let height = handle.1 + LABEL_GAP + self.label_height();
            (height, height, -1, -1)
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let obj = self.obj();
            let positions = obj.stop_positions();
            let (first, last) = (positions[0], positions[positions.len() - 1]);
            let handle = handle_size(&obj);
            let middle = f64::from(handle.1) / 2.0;

            if let Some(rail) = self.rail.borrow().as_ref() {
                let (_, h) = natural(rail);
                // A little past the first and last stops, so the handles sit on it.
                let reach = f64::from(handle.0) / 3.0;
                place(rail, first - reach, middle - f64::from(h) / 2.0, (last - first + 2.0 * reach).round() as i32, h);
            }
            for (detent, x) in self.detents.borrow().iter().zip(&positions) {
                let (w, h) = natural(detent);
                place(detent, x - f64::from(w) / 2.0, middle - f64::from(h) / 2.0, w, h);
            }
            let (low, high) = self.range.get();
            if let Some(fill) = self.fill.borrow().as_ref() {
                let (_, h) = natural(fill);
                let (from, to) = (positions[low], positions[high]);
                place(fill, from, middle - f64::from(h) / 2.0, (to - from).round() as i32, h);
            }
            let labels = self.labels.borrow();
            let count = labels.len();
            for (i, (label, x)) in labels.iter().zip(&positions).enumerate() {
                let (w, h) = natural(label);
                // The outer names line up with the ends, the others are centered on their stops.
                let left = match i {
                    0 => 0.0,
                    _ if i == count - 1 => f64::from(width - w),
                    _ => x - f64::from(w) / 2.0,
                };
                place(label, left, f64::from(handle.1 + LABEL_GAP), w, h);
            }
            for (handle_widget, stop) in self.handles.borrow().iter().zip([low, high]) {
                place(handle_widget, positions[stop] - f64::from(handle.0) / 2.0, 0.0, handle.0, handle.1);
            }
        }
    }
}
