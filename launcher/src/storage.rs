//! Where the app keeps its data, and the space there.

use gtk::prelude::*;
use gtk::{gio, glib};
use std::path::{Path, PathBuf};

/// The app's data folder. Previews go here rather than to a cache folder, which may be cleared.
pub fn data_dir() -> PathBuf {
    glib::user_data_dir().join("projectm-launcher")
}

/// Free space on the drive a folder is on, or will be on once it is created.
pub fn free_space(folder: &Path) -> Option<f64> {
    let existing = folder.ancestors().find(|p| p.exists())?;
    let info = gio::File::for_path(existing).query_filesystem_info("filesystem::free", gio::Cancellable::NONE).ok()?;
    info.has_attribute("filesystem::free").then(|| info.attribute_uint64("filesystem::free") as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_space_of_a_folder_not_created_yet() {
        assert!(free_space(Path::new("/nonexistent/folder")).unwrap() > 0.0);
    }
}
