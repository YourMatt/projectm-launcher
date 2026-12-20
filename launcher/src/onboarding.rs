//! First-time setup: the presets folder, how previews are made, and what that will take.

use crate::audio;
use crate::estimate::{self, Estimate, thousands};
use crate::gradient_label::GradientLabel;
use adw::prelude::*;
use gtk::{gio, glib};
use projectm_inventory::Count;
use std::cell::{Cell, RefCell};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const DEFAULT_FOLDER: &str = "/usr/share/projectM/presets";
const DEFAULT_SIZE: (u32, u32) = (600, 400);
const SIZE_RANGE: std::ops::RangeInclusive<u32> = 50..=3600;

const AUDIO_HINT: &str = "Drives every preview. Not used for live playback.";
const SIZE_HINT: &str =
    "Defines the fidelity of the previews in the launcher. This does not affect playback resolution.";

macro_rules! icon {
    ($name:literal, $size:literal) => {
        icon(include_bytes!(concat!("../icons/", $name, ".svg")), $size)
    };
}

pub fn screen() -> gtk::Widget {
    let title = GradientLabel::new("ProjectM Launcher");
    title.add_css_class("app-name");

    let header = gtk::Box::builder().css_classes(["app-header"]).build();
    header.append(&title);

    let setup = Setup::new();
    let content = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&adw::Clamp::builder().maximum_size(960).tightening_threshold(960).child(&setup.content()).build())
        .build();

    let screen = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["screen"]).build();
    screen.append(&header);
    screen.append(&content);
    setup.start_updating(&screen);
    screen.upcast()
}

/// What is known about the chosen folder.
enum Folder {
    Counting,
    Counted(Count),
    Unusable(&'static str),
}

struct Setup {
    folder: RefCell<PathBuf>,
    folder_state: RefCell<Folder>,
    /// Goes up with every folder change, so that a slow count of an earlier folder is ignored.
    folder_changes: Cell<u32>,
    audio: RefCell<PathBuf>,
    checking_audio: Cell<bool>,
    /// Present while the preview audio is playing.
    player: RefCell<Option<gio::Subprocess>>,

    badge: gtk::Label,
    folder_text: gtk::Label,
    folder_path: gtk::Label,
    change_folder: gtk::Button,
    audio_text: gtk::Label,
    audio_name: gtk::Label,
    play: gtk::Button,
    choose_audio: gtk::Button,
    size_text: gtk::Label,
    width: gtk::Entry,
    height: gtk::Entry,
    reset_size: gtk::Button,
    estimate_text: gtk::Label,
    time: Stat,
    disk: Stat,
    free: Stat,
    meter: gtk::ProgressBar,
    meter_text: gtk::Label,
    start: gtk::Button,
}

impl Setup {
    fn new() -> Rc<Self> {
        let this = Rc::new(Self {
            folder: RefCell::new(DEFAULT_FOLDER.into()),
            folder_state: RefCell::new(Folder::Counting),
            folder_changes: Cell::new(0),
            audio: RefCell::new(audio::default_track()),
            checking_audio: Cell::new(false),
            player: RefCell::new(None),
            badge: label("", "badge"),
            folder_text: text("", "card-text"),
            folder_path: label("", "field-text"),
            change_folder: button("Change…", 101),
            audio_text: text(AUDIO_HINT, "card-text"),
            audio_name: label("Default track", "field-text"),
            play: button("", 43),
            choose_audio: button("Choose file…", 117),
            size_text: text(SIZE_HINT, "card-text"),
            width: size_entry("Preview width"),
            height: size_entry("Preview height"),
            reset_size: button("Reset", 80),
            estimate_text: text("", "card-text"),
            time: Stat::new("Inventory time", true),
            disk: Stat::new("Disk space", true),
            free: Stat::new("Free on this device", false),
            meter: gtk::ProgressBar::builder().css_classes(["meter"]).build(),
            meter_text: text("", "note"),
            start: button("Start", 280),
        });
        this.folder_path.set_ellipsize(gtk::pango::EllipsizeMode::Start);
        this.audio_name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        this.start.add_css_class("start");
        this.show_playing(false);
        this.connect();
        this.set_size(DEFAULT_SIZE);
        this.set_folder(DEFAULT_FOLDER.into());
        this
    }

    // ---- Layout ----

    fn content(&self) -> gtk::Box {
        let content = column(28, "setup");

        let introduction = column(8, "introduction");
        introduction.append(&label("FIRST-TIME SETUP", "eyebrow"));
        introduction.append(&label("Welcome", "welcome"));
        introduction.append(&text(
            "Choose your presets and how their previews are made. Previews are analyzed for intensity and \
             performance, which will enable filtering in the launcher.",
            "lead",
        ));
        content.append(&introduction);

        let card = column(0, "card");
        let heading = heading(
            icon!("folder", 23),
            "Presets folder",
            &text("Where the launcher looks for presets, including subfolders.", "card-text"),
        );
        self.badge.set_valign(gtk::Align::Center);
        heading.append(&self.badge);
        card.append(&heading);
        card.append(&divider());
        let path = field(icon!("folder-small", 17), &self.folder_path);
        card.append(&setting("Location", &self.folder_text, 9, &[path.upcast_ref(), self.change_folder.upcast_ref()]));
        content.append(&card);

        let card = column(0, "card");
        card.append(&self::heading(
            icon!("wave", 23),
            "Previews",
            &text("Each preset gets a 10-second preview clip and a thumbnail.", "card-text"),
        ));
        card.append(&divider());
        let track = field(icon!("file", 17), &self.audio_name);
        track.set_width_request(168);
        card.append(&setting(
            "Preview audio",
            &self.audio_text,
            9,
            &[self.play.upcast_ref(), track.upcast_ref(), self.choose_audio.upcast_ref()],
        ));
        card.append(&divider());
        card.append(&setting(
            "Preview size",
            &self.size_text,
            8,
            &[
                self.width.upcast_ref(),
                label("×", "unit").upcast_ref(),
                self.height.upcast_ref(),
                label("px", "unit").upcast_ref(),
                self.reset_size.upcast_ref(),
            ],
        ));
        content.append(&card);

        let card = column(0, "card");
        card.append(&self::heading(icon!("clock", 23), "Estimate", &self.estimate_text));
        card.append(&divider());
        let stats = gtk::Box::builder().spacing(13).homogeneous(true).css_classes(["stats"]).build();
        for stat in [&self.time, &self.disk, &self.free] {
            stats.append(&stat.widget);
        }
        card.append(&stats);
        let meter = column(8, "meter-area");
        meter.append(&self.meter);
        meter.append(&self.meter_text);
        card.append(&meter);
        content.append(&card);

        self.start.set_halign(gtk::Align::Center);
        content.append(&self.start);
        content
    }

    // ---- Behavior ----

    fn connect(self: &Rc<Self>) {
        // TODO: `start` saves the settings and opens the progress screen, once there is one.
        self.change_folder.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.choose_folder()
        ));
        self.choose_audio.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.choose_audio_file()
        ));
        self.play.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.toggle_playing()
        ));
        self.reset_size.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.set_size(DEFAULT_SIZE)
        ));
        for entry in [&self.width, &self.height] {
            entry.connect_changed(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_| this.update()
            ));
            entry.connect_activate(round_up_to_even);
            let focus = gtk::EventControllerFocus::new();
            focus.connect_leave(glib::clone!(
                #[weak]
                entry,
                move |_| round_up_to_even(&entry)
            ));
            entry.add_controller(focus);
        }
    }

    /// Keeps the finish time and free space current for as long as the screen exists. The screen
    /// owns the setup through this timer; everything else refers to it weakly.
    fn start_updating(self: Rc<Self>, screen: &gtk::Box) {
        let timer = glib::timeout_add_seconds_local(
            30,
            glib::clone!(
                #[strong(rename_to = this)]
                self,
                move || {
                    this.update();
                    glib::ControlFlow::Continue
                }
            ),
        );
        let timer = Cell::new(Some(timer));
        screen.connect_destroy(move |_| {
            self.stop_playing();
            if let Some(timer) = timer.take() {
                timer.remove();
            }
        });
    }

    fn window(&self) -> Option<gtk::Window> {
        self.start.root().and_downcast()
    }

    fn choose_folder(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder()
            .title("Presets folder")
            .initial_folder(&gio::File::for_path(&*self.folder.borrow()))
            .build();
        let this = self.clone();
        glib::spawn_future_local(async move {
            // An error means the dialog was closed without choosing.
            if let Ok(file) = dialog.select_folder_future(this.window().as_ref()).await
                && let Some(path) = file.path()
            {
                this.set_folder(path);
            }
        });
    }

    fn set_folder(self: &Rc<Self>, folder: PathBuf) {
        let path = folder.display().to_string();
        // The field fits the path; only the end of a long one is shown.
        let long = path.chars().count() > 34;
        self.folder_path.set_width_chars(if long { 26 } else { -1 });
        self.folder_path.set_max_width_chars(if long { 34 } else { -1 });
        self.folder_path.set_tooltip_text(Some(&path));
        self.folder_path.set_label(&path);
        self.folder.replace(folder.clone());
        self.folder_state.replace(Folder::Counting);
        self.update();

        let change = self.folder_changes.get() + 1;
        self.folder_changes.set(change);
        let this = self.clone();
        glib::spawn_future_local(async move {
            let count = gio::spawn_blocking(move || projectm_inventory::count(&folder)).await;
            if this.folder_changes.get() != change {
                return;
            }
            this.folder_state.replace(match count {
                Ok(Ok(count)) if count.presets == 0 => Folder::Unusable("No presets found"),
                Ok(Ok(count)) => Folder::Counted(count),
                Ok(Err(e)) if e.kind() == io::ErrorKind::NotFound => Folder::Unusable("Folder not found"),
                _ => Folder::Unusable("Folder can’t be read"),
            });
            this.update();
        });
    }

    fn choose_audio_file(self: &Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Audio"));
        filter.add_mime_type("audio/*");
        let dialog = gtk::FileDialog::builder().title("Preview audio").default_filter(&filter).build();
        let this = self.clone();
        glib::spawn_future_local(async move {
            if let Ok(file) = dialog.open_future(this.window().as_ref()).await
                && let Some(path) = file.path()
            {
                this.check_audio(path).await;
            }
        });
    }

    /// Switches to a clip if it can be decoded; otherwise the current one stays.
    async fn check_audio(&self, path: PathBuf) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.stop_playing();
        self.checking_audio.set(true);
        self.choose_audio.set_sensitive(false);
        say(&self.audio_text, &format!("Checking {name}…"), false);
        self.update();

        let file = path.clone();
        let seconds = gio::spawn_blocking(move || audio::decodable_seconds(&file)).await.ok().flatten();
        match seconds {
            Some(seconds) => {
                self.audio.replace(path);
                self.audio_name.set_label(&name);
                self.audio_name.set_tooltip_text(Some(&name));
                // Resampling can drop a few samples from a clip of exactly the full length.
                let text = if seconds < audio::PREVIEW_SECONDS - 0.1 {
                    "Shorter than 10 seconds, so it repeats to fill each preview."
                } else {
                    AUDIO_HINT
                };
                say(&self.audio_text, text, false);
            }
            None => say(&self.audio_text, &format!("{name} can’t be played, so the audio wasn’t changed."), true),
        }
        self.checking_audio.set(false);
        self.choose_audio.set_sensitive(true);
        self.update();
    }

    fn toggle_playing(self: &Rc<Self>) {
        if self.player.borrow().is_some() {
            return self.stop_playing();
        }
        let Ok(player) = audio::play(&self.audio.borrow()) else {
            return say(&self.audio_text, "The audio can’t be played. Is ffmpeg installed?", true);
        };
        self.player.replace(Some(player.clone()));
        self.show_playing(true);
        let this = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let _ = player.wait_future().await;
            // Stopping and starting again may have replaced it in the meantime.
            if let Some(this) = this.upgrade()
                && this.player.borrow().as_ref() == Some(&player)
            {
                this.stop_playing();
            }
        });
    }

    fn stop_playing(&self) {
        if let Some(player) = self.player.take() {
            player.force_exit();
        }
        self.show_playing(false);
    }

    fn show_playing(&self, playing: bool) {
        self.play.set_child(Some(&if playing { icon!("stop", 15) } else { icon!("play", 15) }));
        let action = if playing { "Stop" } else { "Play preview audio" };
        self.play.update_property(&[gtk::accessible::Property::Label(action)]);
    }

    fn set_size(&self, (width, height): (u32, u32)) {
        self.width.set_text(&width.to_string());
        self.height.set_text(&height.to_string());
    }

    /// The preview size, if both fields are valid. Odd values count as the next even one, which the
    /// field changes to once the user leaves it.
    fn size(&self) -> Option<(u32, u32)> {
        let value = |entry| even_size(entry_value(entry)?);
        Some((value(&self.width)?, value(&self.height)?))
    }

    /// Brings every text, the estimate and the Start button in line with the current choices.
    fn update(&self) {
        let size = self.size();
        for entry in [&self.width, &self.height] {
            set_class(entry, "error", entry_value(entry).and_then(even_size).is_none());
        }
        if size.is_some() {
            say(&self.size_text, SIZE_HINT, false);
        } else {
            let (min, max) = (SIZE_RANGE.start(), thousands((*SIZE_RANGE.end()).into()));
            say(&self.size_text, &format!("Width and height can each be from {min} to {max} px."), true);
        }

        let count = match &*self.folder_state.borrow() {
            Folder::Counting => {
                say(&self.badge, "Counting presets…", false);
                say(&self.folder_text, "Looking for presets.", false);
                None
            }
            Folder::Unusable(problem) => {
                say(&self.badge, problem, true);
                say(&self.folder_text, "Choose a folder that contains presets (.milk files).", false);
                None
            }
            Folder::Counted(count) => {
                say(&self.badge, &format!("✓  {} found", counted(count.presets, "preset")), false);
                let which =
                    if *self.folder.borrow() == Path::new(DEFAULT_FOLDER) { "The projectM presets folder. " } else { "" };
                let found = match count.collections {
                    0 => "No collections; the presets are directly in it.".into(),
                    n => format!("Found {}.", counted(n, "collection")),
                };
                say(&self.folder_text, &format!("{which}{found}"), false);
                Some(count.presets)
            }
        };

        let fits = self.update_estimate(count, size);
        self.start.set_sensitive(fits && !self.checking_audio.get());
    }

    /// Returns whether there is an estimate and the previews fit on the drive.
    fn update_estimate(&self, presets: Option<u64>, size: Option<(u32, u32)>) -> bool {
        let free = free_space(&data_dir());
        self.free.value.set_label(&free.map_or("—".into(), estimate::size));

        let (Some(presets), Some((width, height))) = (presets, size) else {
            say(&self.estimate_text, "Updates as you change the settings.", false);
            for stat in [&self.time, &self.disk] {
                stat.value.set_label("—");
            }
            self.time.note.set_label("For all presets");
            self.disk.note.set_label("Clips and thumbnails");
            say(&self.free.note, "Where previews are stored", false);
            self.meter.set_fraction(0.0);
            say(&self.meter_text, "Start is turned on once the settings above are complete.", false);
            return false;
        };

        let estimate = Estimate::new(presets, (width, height));
        let text = format!(
            "For {} at {} × {}. Updates as you change the settings.",
            counted(presets, "preset"),
            thousands(width.into()),
            thousands(height.into())
        );
        say(&self.estimate_text, &text, false);
        self.time.value.set_label(&format!("About {}", estimate::duration(estimate.seconds)));
        let finish = glib::DateTime::now_local().ok().and_then(|now| estimate::finish(&now, estimate.seconds));
        self.time.note.set_label(&finish.map_or("For all presets".into(), |finish| format!("Done {finish}")));
        self.disk.value.set_label(&format!("About {}", estimate::size(estimate.bytes)));
        self.disk.note.set_label("Clips and thumbnails");

        let Some(free) = free else {
            say(&self.free.note, "Free space can’t be read", true);
            self.meter.set_fraction(0.0);
            say(&self.meter_text, "Start is turned off until it’s known whether the previews fit.", true);
            return false;
        };
        let missing = estimate.missing_bytes(free);
        let fits = missing == 0.0;
        let share = if free > 0.0 { estimate.bytes / free } else { 1.0 };
        self.meter.set_fraction(share.min(1.0));
        if fits {
            say(&self.free.note, "Room to spare", false);
            let percent = match (share * 100.0).round() {
                0.0 => "less than 1%".into(),
                percent => format!("{percent}%"),
            };
            let text =
                format!("Previews would use {percent} of the free space.");
            say(&self.meter_text, &text, false);
        } else {
            say(&self.free.note, "Not enough space", true);
            let text = format!(
                "Free up {} more or choose a smaller preview size. Some space is kept in reserve.",
                estimate::size(missing)
            );
            say(&self.meter_text, &text, true);
        }
        fits
    }
}

/// One of the figures in the estimate.
struct Stat {
    widget: gtk::Box,
    value: gtk::Label,
    note: gtk::Label,
}

impl Stat {
    fn new(name: &str, accent: bool) -> Self {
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

// ---- Values ----

/// The app's data folder. Previews go here rather than to a cache folder, which may be cleared.
fn data_dir() -> PathBuf {
    glib::user_data_dir().join("projectm-launcher")
}

/// Free space on the drive a folder is on, or will be on once it is created.
fn free_space(folder: &Path) -> Option<f64> {
    let existing = folder.ancestors().find(|p| p.exists())?;
    let info = gio::File::for_path(existing).query_filesystem_info("filesystem::free", gio::Cancellable::NONE).ok()?;
    info.has_attribute("filesystem::free").then(|| info.attribute_uint64("filesystem::free") as f64)
}

fn entry_value(entry: &gtk::Entry) -> Option<u32> {
    entry.text().trim().parse().ok()
}

/// A valid preview width or height, rounded up to even, which H.264 needs.
fn even_size(value: u32) -> Option<u32> {
    SIZE_RANGE.contains(&value).then(|| value.next_multiple_of(2))
}

fn round_up_to_even(entry: &gtk::Entry) {
    if let Some(value) = entry_value(entry).and_then(even_size)
        && entry.text() != value.to_string()
    {
        entry.set_text(&value.to_string());
    }
}

/// "1 preset", "13,984 presets".
fn counted(n: u64, noun: &str) -> String {
    format!("{} {noun}{}", thousands(n), if n == 1 { "" } else { "s" })
}

// ---- Widgets ----

fn say(label: &gtk::Label, text: &str, problem: bool) {
    label.set_label(text);
    set_class(label, "problem", problem);
}

fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

fn column(spacing: i32, class: &str) -> gtk::Box {
    gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(spacing).css_classes([class]).build()
}

/// A label on one line.
fn label(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes([class]).build()
}

/// A label that wraps.
fn text(text: &str, class: &str) -> gtk::Label {
    let label = label(text, class);
    label.set_wrap(true);
    label
}

fn button(label: &str, width: i32) -> gtk::Button {
    gtk::Button::builder().label(label).width_request(width).valign(gtk::Align::Center).css_classes(["raised"]).build()
}

fn size_entry(name: &str) -> gtk::Entry {
    let entry = gtk::Entry::builder()
        .input_purpose(gtk::InputPurpose::Digits)
        .max_length(4)
        .width_chars(4)
        .max_width_chars(4)
        .xalign(0.5)
        .width_request(77)
        .valign(gtk::Align::Center)
        .css_classes(["well", "size"])
        .build();
    entry.update_property(&[gtk::accessible::Property::Label(name)]);
    entry
}

fn icon(svg: &'static [u8], size: i32) -> gtk::Image {
    let image = gtk::Image::from_gicon(&gio::BytesIcon::new(&glib::Bytes::from_static(svg)));
    image.set_pixel_size(size);
    image.set_accessible_role(gtk::AccessibleRole::Presentation);
    image
}

fn divider() -> gtk::Box {
    gtk::Box::builder().css_classes(["divider"]).build()
}

/// A card's heading, with room for something at its end.
fn heading(icon: gtk::Image, title: &str, description: &gtk::Label) -> gtk::Box {
    let well = gtk::Box::builder().valign(gtk::Align::Center).hexpand(false).css_classes(["icon-well"]).build();
    icon.set_hexpand(true);
    well.append(&icon);

    let copy = column(2, "copy");
    copy.set_hexpand(true);
    copy.set_valign(gtk::Align::Center);
    copy.append(&label(title, "card-title"));
    copy.append(description);

    let heading = gtk::Box::builder().spacing(15).css_classes(["card-heading"]).build();
    heading.append(&well);
    heading.append(&copy);
    heading
}

/// A value shown in a recessed field. The user changes it with the button next to it.
fn field(icon: gtk::Image, value: &gtk::Label) -> gtk::Box {
    let field = gtk::Box::builder().spacing(7).valign(gtk::Align::Center).css_classes(["well"]).build();
    field.append(&icon);
    field.append(value);
    field
}

fn setting(title: &str, description: &gtk::Label, spacing: i32, controls: &[&gtk::Widget]) -> gtk::Box {
    let copy = column(4, "copy");
    copy.set_hexpand(true);
    copy.set_valign(gtk::Align::Center);
    copy.append(&label(title, "setting-title"));
    copy.append(description);

    let end = gtk::Box::builder().spacing(spacing).build();
    for control in controls {
        end.append(*control);
    }

    let setting = gtk::Box::builder().spacing(16).css_classes(["setting"]).build();
    setting.append(&copy);
    setting.append(&end);
    setting
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_sizes() {
        assert_eq!([49, 50, 51, 601, 3599, 3600, 3601].map(even_size), [
            None,
            Some(50),
            Some(52),
            Some(602),
            Some(3600),
            Some(3600),
            None
        ]);
    }

    #[test]
    fn counts_read_naturally() {
        assert_eq!([0, 1, 13_984].map(|n| counted(n, "preset")), ["0 presets", "1 preset", "13,984 presets"]);
    }

    #[test]
    fn free_space_of_a_folder_not_created_yet() {
        assert!(free_space(Path::new("/nonexistent/folder")).unwrap() > 0.0);
    }
}
