//! Tiles in rows of a set number of columns, each tile the shape of a preview. Takes the width it
//! is given and is as tall as its rows.

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// Gap between tiles at 4 columns, the portrait default; narrower with more columns.
const GAP: f64 = 22.67;
const MIN_GAP: f64 = 8.0;
/// Rows are further apart than columns, as in the design.
const ROW_GAP: f64 = 1.3;

glib::wrapper! {
    pub struct TileGrid(ObjectSubclass<imp::TileGrid>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// Where the tiles are, for a width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub columns: usize,
    pub tile: (f64, f64),
    pub gap: f64,
    /// From the top of one row to the top of the next.
    pub row_step: f64,
}

impl Geometry {
    fn new(width: f64, columns: usize, ratio: f64) -> Self {
        let columns = columns.max(1);
        let gap = (GAP * 4.0 / columns as f64).clamp(MIN_GAP, GAP);
        let tile_width = ((width - gap * (columns - 1) as f64) / columns as f64).max(1.0);
        let tile_height = (tile_width * ratio).max(1.0);
        Self { columns, tile: (tile_width, tile_height), gap, row_step: tile_height + gap * ROW_GAP }
    }

    fn height(&self, tiles: usize) -> f64 {
        let rows = tiles.div_ceil(self.columns);
        if rows == 0 { 0.0 } else { rows as f64 * self.row_step - self.gap * ROW_GAP }
    }

    pub fn row(&self, index: usize) -> usize {
        index / self.columns
    }

    fn position(&self, index: usize) -> (f64, f64) {
        let column = index % self.columns;
        (column as f64 * (self.tile.0 + self.gap), self.row(index) as f64 * self.row_step)
    }
}

impl Default for TileGrid {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl TileGrid {
    /// `ratio` is a tile's height over its width.
    pub fn set_layout(&self, columns: usize, ratio: f64) {
        let imp = self.imp();
        if imp.columns.replace(columns) != columns || imp.ratio.replace(ratio) != ratio {
            self.queue_resize();
        }
    }

    pub fn columns(&self) -> usize {
        self.imp().columns.get()
    }

    /// Where the tiles were put the last time the grid was laid out.
    pub fn geometry(&self) -> Option<Geometry> {
        self.imp().geometry.get()
    }

    /// Calls `f` after a layout in which the tiles changed size or the columns changed.
    pub fn connect_laid_out(&self, f: impl Fn() + 'static) {
        self.imp().laid_out.replace(Some(Box::new(f)));
    }

    pub fn append(&self, tile: &impl IsA<gtk::Widget>) {
        tile.set_parent(self);
    }

    /// Takes off every tile from `count` on.
    pub fn truncate(&self, count: usize) {
        let mut child = self.first_child();
        for _ in 0..count {
            child = child.and_then(|c| c.next_sibling());
        }
        while let Some(c) = child {
            child = c.next_sibling();
            c.unparent();
        }
    }
}

mod imp {
    use super::Geometry;
    use gtk::subclass::prelude::*;
    use gtk::{glib, graphene, gsk, prelude::*};
    use std::cell::{Cell, RefCell};

    pub struct TileGrid {
        pub columns: Cell<usize>,
        pub ratio: Cell<f64>,
        pub geometry: Cell<Option<Geometry>>,
        pub laid_out: RefCell<Option<Box<dyn Fn()>>>,
    }

    impl Default for TileGrid {
        fn default() -> Self {
            Self { columns: Cell::new(4), ratio: Cell::new(2.0 / 3.0), geometry: Cell::default(), laid_out: RefCell::default() }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TileGrid {
        const NAME: &'static str = "ProjectmTileGrid";
        type Type = super::TileGrid;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for TileGrid {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl TileGrid {
        fn tiles(&self) -> usize {
            let mut count = 0;
            let mut child = self.obj().first_child();
            while let Some(c) = child {
                count += 1;
                child = c.next_sibling();
            }
            count
        }
    }

    impl WidgetImpl for TileGrid {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk::Orientation::Horizontal || for_size < 0 {
                return (0, 0, -1, -1);
            }
            let geometry = Geometry::new(f64::from(for_size), self.columns.get(), self.ratio.get());
            let height = geometry.height(self.tiles()).ceil() as i32;
            (height, height, -1, -1)
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let geometry = Geometry::new(f64::from(width), self.columns.get(), self.ratio.get());
            let changed = self.geometry.replace(Some(geometry)) != Some(geometry);
            let (tile_width, tile_height) = (geometry.tile.0.floor() as i32, geometry.tile.1.floor() as i32);
            let mut child = self.obj().first_child();
            let mut index = 0;
            while let Some(c) = child {
                let (x, y) = geometry.position(index);
                let at = gsk::Transform::new().translate(&graphene::Point::new(x as f32, y as f32));
                c.allocate(tile_width, tile_height, -1, Some(at));
                index += 1;
                child = c.next_sibling();
            }
            if changed && let Some(laid_out) = self.laid_out.borrow().as_ref() {
                laid_out();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_fill_the_width_and_take_the_preview_shape() {
        let g = Geometry::new(884.0, 4, 2.0 / 3.0);
        assert!((g.tile.0 * 4.0 + g.gap * 3.0 - 884.0).abs() < 1e-9);
        assert!((g.tile.1 - g.tile.0 * 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(g.gap, GAP);
        assert_eq!(Geometry::new(884.0, 16, 0.5).gap, MIN_GAP);
    }

    #[test]
    fn height_counts_whole_rows() {
        let g = Geometry::new(400.0, 3, 1.0);
        assert_eq!(g.height(0), 0.0);
        assert!((g.height(4) - (2.0 * g.row_step - g.gap * ROW_GAP)).abs() < 1e-9);
        assert_eq!(g.row(5), 1);
        assert_eq!(g.position(4), (g.tile.0 + g.gap, g.row_step));
    }
}
