//! Preferences: a page of the browser screen, in place of the results and footer, with Cancel and
//! Save in the header. Nothing takes effect until Save. Changes that make previews out of date
//! (the presets folder, the preview audio or size) are confirmed first, and then the inventory runs.

use crate::audio;
use crate::estimate::{self, Estimate, counted, thousands};
use crate::microphones::{self, LEARN_SECONDS, Learned, METER_FLOOR_DB, Meter, QUIET_DB};
use crate::onboarding::{DEFAULT_SIZE, SIZE_RANGE, entry_value, even_size, field, round_up_to_even, setting, size_entry};
use crate::scroller::scroller;
use crate::storage::{data_dir, free_space};
use crate::widgets::{self, *};
use adw::prelude::*;
use gtk::{gio, glib};
use projectm_inventory::{Error, Inventory, Performance, Settings};
use projectm_noise::Profile;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

const FPS_RANGE: std::ops::RangeInclusive<u32> = 10..=60;
const MESH_RANGE: std::ops::RangeInclusive<u32> = 8..=256;
const RENDER_SCALES: &[(f64, &str)] = &[(0.5, "50%"), (0.75, "75%"), (1.0, "100%")];
/// Eco mode goes lower still.
const ECO_RENDER_SCALES: &[(f64, &str)] = &[(0.25, "25%"), (0.5, "50%"), (0.75, "75%"), (1.0, "100%")];
const GAIN_RANGE: (f64, f64) = (-20.0, 20.0);
/// How often the level meter is redrawn.
const METER_INTERVAL: Duration = Duration::from_millis(50);
/// How fast the meter falls back after a peak, in dB per redraw.
const METER_FALL_DB: f64 = 1.5;
/// Where clipping starts on the meter, as a share of its length; full scale is there.
const METER_CLIP_AT: f64 = 0.9;

const FOLDER_HINT: &str = "Browse and launch presets from this folder.";
const AUDIO_HINT: &str = "Drives every preview. Shorter than 10 s loops.";
const SIZE_HINT: &str = "50 to 3,600 px per side. Changing it re-renders every preview.";
const GAIN_HINT: &str = "Saved for each microphone. Talk or play music nearby and keep the meter in Good.";
const NOISE_HINT: &str =
    "Fans and other steady sounds are taken out of the microphone. Learn them in a quiet moment, with no music playing.";
const FPS_HINT: &str = "The player’s target. The performance levels in the filters follow it.";
const MESH_HINT: &str = "Detail of each preset’s motion grid. Lower is faster.";
const ECO_FPS_HINT: &str = "The player’s target while Eco mode is on.";
const ECO_MESH_HINT: &str = "Detail of each preset’s motion grid while Eco mode is on.";

/// How the page was left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    Canceled,
    /// Saved; nothing needs rendering.
    Saved,
    /// Saved, and an inventory run has been started for what changed.
    Rebuild,
}

/// What makes previews out of date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Folder,
    Audio,
    Size,
}

/// What is known about the chosen folder.
enum Folder {
    Counting,
    Counted(u64),
    Unusable(&'static str),
}

pub struct Preferences {
    this: Weak<Self>,
    /// The settings as they were when the page opened.
    saved: Settings,
    inventory: RefCell<Inventory>,
    custom_audio: PathBuf,
    closed: Box<dyn Fn(Closed)>,
    saving: Cell<bool>,
    /// The size of all clips and thumbnails now; rendering them again replaces them.
    preview_bytes: u64,

    folder: RefCell<PathBuf>,
    folder_state: RefCell<Folder>,
    /// Goes up with every folder change, so that a slow count of an earlier folder is ignored.
    folder_changes: Cell<u32>,
    audio: RefCell<PathBuf>,
    /// The name of the user's own clip; `None` for the default track.
    chosen_audio: RefCell<Option<String>>,
    audio_changed: Cell<bool>,
    checking_audio: Cell<bool>,
    /// Present while the preview audio is playing.
    audio_player: RefCell<Option<gio::Subprocess>>,
    /// The microphone choices in the order shown: `None` for the default input.
    microphone_choices: RefCell<Vec<Option<String>>>,
    microphone: RefCell<Option<String>>,
    /// Gains by microphone, as set on this page or saved before.
    gains: RefCell<HashMap<String, f64>>,
    meter: RefCell<Option<Meter>>,
    level_db: Cell<f64>,
    /// Background noise learned on this page, by microphone, with when (ms since the epoch). `None`
    /// is noise forgotten on this page.
    learned: RefCell<HashMap<String, Option<(Profile, i64)>>>,
    learning: Cell<bool>,
    meter_timer: RefCell<Option<glib::SourceId>>,
    syncing: Cell<bool>,

    /// The page, with its own scrolling.
    pub page: gtk::Widget,
    /// Cancel and Save, for the header.
    pub actions: gtk::Box,
    lead: gtk::Label,
    cancel: gtk::Button,
    save: gtk::Button,
    badge: gtk::Label,
    folder_text: gtk::Label,
    folder_path: gtk::Label,
    change_folder: gtk::Button,
    inactive: gtk::Box,
    inactive_text: gtk::Label,
    remove: gtk::Button,
    audio_text: gtk::Label,
    audio_name: gtk::Label,
    play: gtk::Button,
    choose_audio: gtk::Button,
    size_text: gtk::Label,
    width: gtk::Entry,
    height: gtk::Entry,
    reset_size: gtk::Button,
    microphone_row: gtk::Box,
    microphone_choice: gtk::DropDown,
    gain_text: gtk::Label,
    gain: gtk::Scale,
    noise_text: gtk::Label,
    learn: gtk::Button,
    forget: gtk::Button,
    level: gtk::DrawingArea,
    performance: PerformanceRows,
    eco: PerformanceRows,
}

impl Preferences {
    /// The page, filled in with the saved settings. `closed` is called when it is left.
    pub fn new(closed: impl Fn(Closed) + 'static) -> Result<Rc<Self>, Error> {
        let inventory = Inventory::open(&data_dir())?;
        let saved = inventory.settings()?;
        let custom_audio = inventory.custom_audio_file();
        let inactive = inventory.inactive_totals()?;
        let (_, preview_bytes) = inventory.preview_totals()?;
        let chosen_audio = saved.preview_audio.clone().filter(|_| custom_audio.exists());
        let audio = if chosen_audio.is_some() { custom_audio.clone() } else { audio::default_track() };

        let normal = Performance { fps: saved.fps, mesh: saved.mesh, render_scale: saved.render_scale };
        let performance = PerformanceRows::new("", FPS_HINT, MESH_HINT, RENDER_SCALES, normal);
        let eco = PerformanceRows::new("Eco mode ", ECO_FPS_HINT, ECO_MESH_HINT, ECO_RENDER_SCALES, saved.eco);
        let gain = gtk::Scale::builder()
            .orientation(gtk::Orientation::Horizontal)
            .draw_value(false)
            .round_digits(0)
            .has_origin(true)
            .focus_on_click(false)
            .css_classes(["columns", "gain"])
            .build();
        gain.set_range(GAIN_RANGE.0, GAIN_RANGE.1);
        gain.set_increments(1.0, 5.0);
        for (value, name) in [(GAIN_RANGE.0, "−20 dB"), (0.0, "0"), (GAIN_RANGE.1, "+20 dB")] {
            gain.add_mark(value, gtk::PositionType::Bottom, Some(name));
        }
        let cancel = gtk::Button::builder().label("Cancel").focus_on_click(false).css_classes(["text-button"]).build();
        let save = button("Save", 87);
        save.add_css_class("accent");
        save.set_focus_on_click(false);
        let actions = gtk::Box::builder().spacing(11).halign(gtk::Align::End).valign(gtk::Align::Center).build();
        actions.append(&cancel);
        actions.append(&save);

        let this = Rc::new_cyclic(|this| Self {
            this: this.clone(),
            inventory: RefCell::new(inventory),
            custom_audio,
            closed: Box::new(closed),
            saving: Cell::default(),
            preview_bytes,
            folder: RefCell::new(saved.presets_folder.clone()),
            folder_state: RefCell::new(Folder::Counting),
            folder_changes: Cell::default(),
            audio: RefCell::new(audio),
            audio_name: label(chosen_audio.as_deref().unwrap_or("Default track"), "field-text"),
            chosen_audio: RefCell::new(chosen_audio),
            audio_changed: Cell::default(),
            checking_audio: Cell::default(),
            audio_player: RefCell::default(),
            microphone_choices: RefCell::new(vec![saved.microphone.clone()]),
            microphone: RefCell::new(saved.microphone.clone()),
            gains: RefCell::default(),
            meter: RefCell::default(),
            level_db: Cell::new(METER_FLOOR_DB),
            learned: RefCell::default(),
            learning: Cell::default(),
            meter_timer: RefCell::default(),
            syncing: Cell::default(),
            page: gtk::Box::new(gtk::Orientation::Vertical, 0).upcast(),
            actions,
            lead: text("Manage your preset library, previews, audio input, performance and Eco mode.", "lead"),
            cancel,
            save,
            badge: label("", "badge"),
            folder_text: text(FOLDER_HINT, "card-text"),
            folder_path: label("", "field-text"),
            change_folder: button("Change…", 101),
            inactive: column(0, "setting-group"),
            inactive_text: text("", "card-text"),
            remove: button("Remove…", 107),
            audio_text: text(AUDIO_HINT, "card-text"),
            play: button("", 43),
            choose_audio: button("Choose file…", 117),
            size_text: text("", "card-text"),
            width: size_entry("Preview width"),
            height: size_entry("Preview height"),
            reset_size: button("Reset", 80),
            microphone_row: column(0, "setting-group"),
            microphone_choice: gtk::DropDown::from_strings(&["Default input"]),
            gain_text: text(GAIN_HINT, "card-text"),
            gain,
            noise_text: text(NOISE_HINT, "card-text"),
            learn: button("Learn", 100),
            forget: button("Forget", 100),
            level: gtk::DrawingArea::builder().content_height(13).hexpand(true).css_classes(["level"]).build(),
            performance,
            eco,
            saved,
        });
        this.remove.add_css_class("destructive");
        this.forget.add_css_class("destructive");
        this.folder_path.set_ellipsize(gtk::pango::EllipsizeMode::Start);
        this.audio_name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        this.microphone_choice.set_valign(gtk::Align::Center);
        this.microphone_choice.set_width_request(227);
        this.microphone_choice.add_css_class("choice");
        this.show_playing(false);
        if inactive.presets > 0 {
            let text = format!(
                "{} no longer in the folder · {}.",
                counted(inactive.presets, "preset"),
                estimate::size(inactive.bytes as f64)
            );
            this.inactive_text.set_label(&text);
        } else {
            this.inactive.set_visible(false);
        }
        this.microphone_row.set_visible(false);
        this.lay_out();
        this.fill_in();
        this.connect();
        this.set_folder(this.saved.presets_folder.clone());
        this.find_microphones();
        this.show_microphone();
        this.start_meter();
        Ok(this)
    }

    // ---- Layout ----

    fn lay_out(&self) {
        let content = column(28, "setup");
        content.append(&widgets::introduction("LAUNCHER SETTINGS", &label("Preferences", "welcome"), &self.lead));

        let card = column(0, "card");
        let library = heading(
            icon!("folder", 23),
            "Preset library",
            Some(&text("Choose where the launcher looks for presets.", "card-text")),
        );
        self.badge.set_valign(gtk::Align::Center);
        library.append(&self.badge);
        card.append(&library);
        card.append(&divider());
        let path = field(icon!("folder-small", 17), &self.folder_path);
        card.append(&setting("Presets folder", &self.folder_text, 9, &[path.upcast_ref(), self.change_folder.upcast_ref()]));
        self.inactive.append(&divider());
        self.inactive.append(&setting("Inactive presets", &self.inactive_text, 9, &[self.remove.upcast_ref()]));
        card.append(&self.inactive);
        content.append(&card);

        let card = column(0, "card");
        card.append(&heading(
            icon!("wave", 23),
            "Preview rendering",
            Some(&text("The audio and size used to render preview clips and thumbnails.", "card-text")),
        ));
        card.append(&divider());
        let track = field(icon!("file", 17), &self.audio_name);
        track.set_width_request(168);
        card.append(&setting(
            "Preview audio",
            &self.audio_text,
            9,
            &[track.upcast_ref(), self.play.upcast_ref(), self.choose_audio.upcast_ref()],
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
                self.reset_size.upcast_ref(),
            ],
        ));
        content.append(&card);

        let card = column(0, "card");
        card.append(&heading(
            icon!("microphone-accent", 23),
            "Audio input",
            Some(&text("The microphone used when Mic is chosen in the header.", "card-text")),
        ));
        self.microphone_row.append(&divider());
        let microphone_hint = text("Shown when more than one microphone is connected.", "card-text");
        self.microphone_row.append(&setting("Microphone", &microphone_hint, 9, &[self.microphone_choice.upcast_ref()]));
        card.append(&self.microphone_row);
        card.append(&divider());
        let ends = gtk::Box::builder().css_classes(["level-labels"]).build();
        let quiet = label("Quiet", "level-label");
        quiet.set_hexpand(true);
        let clipping = label("Clipping", "level-label");
        clipping.set_hexpand(true);
        clipping.set_xalign(1.0);
        ends.append(&quiet);
        ends.append(&label("Good", "level-label"));
        ends.append(&clipping);
        let gain = column(6, "gain-control");
        gain.set_valign(gtk::Align::Center);
        gain.set_width_request(280);
        gain.append(&self.gain);
        gain.append(&self.level);
        gain.append(&ends);
        card.append(&setting("Microphone gain", &self.gain_text, 9, &[gain.upcast_ref()]));
        card.append(&divider());
        card.append(&setting("Background noise", &self.noise_text, 9, &[self.forget.upcast_ref(), self.learn.upcast_ref()]));
        content.append(&card);

        content.append(&self.performance.card(
            icon!("gauge", 23),
            "Performance",
            "How the player renders. Lighter settings keep heavy presets smooth.",
            "Renders below screen resolution and scales up. 50% keeps the heaviest presets near 30 fps.",
        ));
        content.append(&self.eco.card(
            icon!("leaf", 23),
            "Eco mode performance",
            "Used instead while Eco mode is on in the player. Saves battery and keeps the tablet cool.",
            "Renders below screen resolution and scales up. 25% is the lightest, for long sessions on battery.",
        ));

        let page = self.page.downcast_ref::<gtk::Box>().expect("the page is a box");
        page.set_vexpand(true);
        page.append(&scroller(
            &adw::Clamp::builder().maximum_size(960).tightening_threshold(960).child(&content).build(),
        ));

        let this = self.this.clone();
        self.level.set_draw_func(move |_, cr, width, height| {
            if let Some(this) = this.upgrade() {
                draw_level(cr, f64::from(width), f64::from(height), this.level_db.get());
            }
        });
    }

    /// Puts the saved values in the fields.
    fn fill_in(&self) {
        let s = &self.saved;
        self.width.set_text(&s.preview_size.0.to_string());
        self.height.set_text(&s.preview_size.1.to_string());
        self.performance.fill_in();
        self.eco.fill_in();
    }

    // ---- Behavior ----

    fn connect(self: &Rc<Self>) {
        let on = |button: &gtk::Button, f: fn(&Rc<Self>)| {
            let this = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(this) = this.upgrade() {
                    f(&this);
                }
            });
        };
        on(&self.cancel, |this| this.leave(Closed::Canceled));
        on(&self.save, |this| this.save_clicked());
        on(&self.change_folder, |this| this.choose_folder());
        on(&self.remove, |this| this.confirm_remove());
        on(&self.choose_audio, |this| this.choose_audio_file());
        on(&self.play, |this| this.toggle_playing());
        on(&self.learn, |this| this.learn_noise());
        on(&self.forget, |this| this.forget_noise());
        on(&self.reset_size, |this| {
            this.width.set_text(&DEFAULT_SIZE.0.to_string());
            this.height.set_text(&DEFAULT_SIZE.1.to_string());
        });
        for entry in [&self.width, &self.height] {
            entry.connect_activate(round_up_to_even);
            let focus = gtk::EventControllerFocus::new();
            focus.connect_leave(glib::clone!(
                #[weak]
                entry,
                move |_| round_up_to_even(&entry)
            ));
            entry.add_controller(focus);
        }
        let entries = [&self.width, &self.height].into_iter().chain(self.performance.entries()).chain(self.eco.entries());
        for entry in entries {
            entry.connect_changed(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_| this.update()
            ));
        }
        self.microphone_choice.connect_selected_notify(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |choice| {
                if this.syncing.get() {
                    return;
                }
                let chosen = this.microphone_choices.borrow().get(choice.selected() as usize).cloned().flatten();
                this.microphone.replace(chosen);
                this.show_microphone();
                this.start_meter();
            }
        ));
        self.gain.connect_value_changed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |scale| {
                if this.syncing.get() {
                    return;
                }
                let key = microphones::gain_key(this.microphone.borrow().as_deref()).to_owned();
                this.gains.borrow_mut().insert(key, scale.value());
            }
        ));
        self.update();
    }

    /// Leaves the page. Called once; afterwards the page is let go of.
    fn leave(&self, how: Closed) {
        self.stop_playing();
        self.meter.take();
        (self.closed)(how);
    }

    fn window(&self) -> Option<gtk::Window> {
        self.save.root().and_downcast()
    }

    // ---- Presets folder ----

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

    fn set_folder(&self, folder: PathBuf) {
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
        let this = self.this.clone();
        glib::spawn_future_local(async move {
            let count = gio::spawn_blocking(move || projectm_inventory::count(&folder)).await;
            let Some(this) = this.upgrade() else { return };
            if this.folder_changes.get() != change {
                return;
            }
            this.folder_state.replace(match count {
                Ok(Ok(count)) if count.presets == 0 => Folder::Unusable("No presets found"),
                Ok(Ok(count)) => Folder::Counted(count.presets),
                Ok(Err(e)) if e.kind() == io::ErrorKind::NotFound => Folder::Unusable("Folder not found"),
                _ => Folder::Unusable("Folder can’t be read"),
            });
            this.update();
        });
    }

    fn confirm_remove(self: &Rc<Self>) {
        let this = self.clone();
        confirm(
            &self.remove,
            "Remove inactive presets?",
            "Their previews, favorites and history are deleted. If they come back to the folder, they are rendered \
             again.",
            ("Keep them", "Remove"),
            true,
            move || {
                this.remove.set_sensitive(false);
                let this = this.clone();
                glib::spawn_future_local(async move {
                    let removed = gio::spawn_blocking(|| Inventory::open(&data_dir())?.remove_inactive()).await;
                    match removed {
                        Ok(Ok(())) => this.inactive.set_visible(false),
                        Ok(Err(e)) => say(&this.inactive_text, &format!("They couldn’t all be removed: {e}"), true),
                        Err(_) => say(&this.inactive_text, "They couldn’t be removed.", true),
                    }
                    this.remove.set_sensitive(true);
                });
            },
        );
    }

    // ---- Preview audio ----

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
                self.chosen_audio.replace(Some(name.clone()));
                self.audio_changed.set(true);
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
        if self.audio_player.borrow().is_some() {
            return self.stop_playing();
        }
        let Ok(player) = audio::play(&self.audio.borrow()) else {
            return say(&self.audio_text, "The audio can’t be played. Is ffmpeg installed?", true);
        };
        self.audio_player.replace(Some(player.clone()));
        self.show_playing(true);
        let this = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let _ = player.wait_future().await;
            // Stopping and starting again may have replaced it in the meantime.
            if let Some(this) = this.upgrade()
                && this.audio_player.borrow().as_ref() == Some(&player)
            {
                this.stop_playing();
            }
        });
    }

    fn stop_playing(&self) {
        if let Some(player) = self.audio_player.take() {
            player.force_exit();
        }
        self.show_playing(false);
    }

    fn show_playing(&self, playing: bool) {
        self.play.set_child(Some(&if playing { icon!("stop", 15) } else { icon!("play", 15) }));
        let action = if playing { "Stop" } else { "Play preview audio" };
        self.play.update_property(&[gtk::accessible::Property::Label(action)]);
    }

    // ---- Microphone ----

    fn find_microphones(&self) {
        let this = self.this.clone();
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(microphones::list).await.unwrap_or_default();
            let Some(this) = this.upgrade() else { return };
            let current = this.microphone.borrow().clone();
            let mut choices: Vec<Option<String>> = vec![None];
            let mut names = vec!["Default input".to_owned()];
            for microphone in &found {
                choices.push(Some(microphone.name.clone()));
                names.push(microphone.description.clone());
            }
            if let Some(current) = &current
                && !found.iter().any(|m| &m.name == current)
            {
                choices.push(Some(current.clone()));
                names.push(format!("{current} (not connected)"));
            }
            let selected = choices.iter().position(|c| *c == current).unwrap_or(0);
            this.syncing.set(true);
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            this.microphone_choice.set_model(Some(&gtk::StringList::new(&names)));
            this.microphone_choice.set_selected(selected as u32);
            this.syncing.set(false);
            this.microphone_choices.replace(choices);
            // The default input and at least two others to choose from.
            this.microphone_row.set_visible(this.microphone_choices.borrow().len() > 2);
        });
    }

    /// Shows the chosen microphone's gain.
    fn show_microphone(&self) {
        let key = microphones::gain_key(self.microphone.borrow().as_deref()).to_owned();
        let gain = self.gains.borrow().get(&key).copied();
        let gain = gain.unwrap_or_else(|| self.inventory.borrow().microphone_gain(&key).unwrap_or(0.0));
        self.syncing.set(true);
        self.gain.set_value(gain);
        self.syncing.set(false);
        self.show_noise();
    }

    /// The chosen microphone's background noise, as learned on this page or saved before.
    fn noise(&self) -> Option<(Profile, i64)> {
        let key = microphones::gain_key(self.microphone.borrow().as_deref()).to_owned();
        if let Some(learned) = self.learned.borrow().get(&key) {
            return learned.clone();
        }
        let saved = self.inventory.borrow().microphone_noise(&key).ok().flatten()?;
        Some((Profile::from_bytes(&saved.0)?, saved.1))
    }

    fn show_noise(&self) {
        let learned = self.noise().and_then(|(_, at)| {
            let now = glib::DateTime::now_local().ok()?;
            let then = glib::DateTime::from_unix_local(at / 1000).ok()?;
            estimate::moment(&now, &then)
        });
        let text = match learned {
            Some(when) => format!("{NOISE_HINT} Learned {when}."),
            None => NOISE_HINT.to_owned(),
        };
        say(&self.noise_text, &text, false);
        self.show_forget();
    }

    /// Forget is offered while the chosen microphone has background noise learned.
    fn show_forget(&self) {
        self.forget.set_visible(self.noise().is_some());
        self.forget.set_sensitive(!self.learning.get());
    }

    /// Forgets the chosen microphone's background noise. Kept only on Save.
    fn forget_noise(&self) {
        if self.learning.get() {
            return;
        }
        let key = microphones::gain_key(self.microphone.borrow().as_deref()).to_owned();
        self.learned.borrow_mut().insert(key, None);
        self.show_noise();
        self.start_meter();
    }

    /// Listens to the chosen microphone for a few seconds and learns the room's background noise.
    fn learn_noise(self: &Rc<Self>) {
        if self.learning.replace(true) {
            return;
        }
        self.learn.set_sensitive(false);
        self.learn.set_label("Listening");
        self.show_forget();
        self.update();
        let left = Rc::new(Cell::new(LEARN_SECONDS));
        let countdown = |this: &Self, left: u32| {
            say(&this.noise_text, &format!("Listening… keep the room quiet, with no music playing. {left}"), false);
        };
        countdown(self, LEARN_SECONDS);
        let this = self.this.clone();
        glib::timeout_add_local(Duration::from_secs(1), move || {
            let Some(this) = this.upgrade() else { return glib::ControlFlow::Break };
            if !this.learning.get() || left.get() <= 1 {
                return glib::ControlFlow::Break;
            }
            left.set(left.get() - 1);
            countdown(&this, left.get());
            glib::ControlFlow::Continue
        });

        let source = self.microphone.borrow().clone();
        let key = microphones::gain_key(source.as_deref()).to_owned();
        let this = self.this.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || microphones::learn_noise(source.as_deref())).await;
            let Some(this) = this.upgrade() else { return };
            this.learning.set(false);
            this.learn.set_label("Learn");
            this.learn.set_sensitive(true);
            this.show_forget();
            match result {
                Ok(Ok(Learned::Noise(profile))) => {
                    this.learned.borrow_mut().insert(key, Some((profile, glib::real_time() / 1000)));
                    this.show_noise();
                    this.start_meter();
                }
                Ok(Ok(Learned::NotQuiet)) => say(
                    &this.noise_text,
                    "Other sounds were heard, such as music or talking. Try again in a quiet moment.",
                    true,
                ),
                Ok(Err(e)) => say(&this.noise_text, &format!("The microphone can’t be heard: {e}"), true),
                Err(_) => say(&this.noise_text, "The background noise couldn’t be learned.", true),
            }
            this.update();
        });
    }

    /// Listens to the chosen microphone for the level meter, for as long as the page is open.
    fn start_meter(&self) {
        let noise = self.noise().map(|(profile, _)| profile);
        self.meter.replace(Some(Meter::start(self.microphone.borrow().clone(), noise)));
        self.level_db.set(METER_FLOOR_DB);
        say(&self.gain_text, GAIN_HINT, false);
        if self.meter_timer.borrow().is_some() {
            return;
        }
        let this = self.this.clone();
        let timer = glib::timeout_add_local(METER_INTERVAL, move || {
            let Some(this) = this.upgrade() else { return glib::ControlFlow::Break };
            let reading = this.meter.borrow().as_ref().map(|meter| (meter.take_peak(), meter.error()));
            let Some((peak, error)) = reading else { return glib::ControlFlow::Continue };
            if let Some(error) = error {
                say(&this.gain_text, &format!("The microphone can’t be heard: {error}"), true);
                this.meter.take();
            }
            let level = microphones::level_db(peak * microphones::gain_factor(this.gain.value()));
            this.level_db.set(level.max(this.level_db.get() - METER_FALL_DB));
            this.level.queue_draw();
            glib::ControlFlow::Continue
        });
        self.meter_timer.replace(Some(timer));
    }

    // ---- Checking and saving ----

    fn size(&self) -> Option<(u32, u32)> {
        let value = |entry| even_size(entry_value(entry)?);
        Some((value(&self.width)?, value(&self.height)?))
    }

    fn changes(&self) -> Vec<Change> {
        rebuild_changes(&self.saved, &self.folder.borrow(), self.audio_changed.get(), self.size())
    }

    fn presets(&self) -> Option<u64> {
        match *self.folder_state.borrow() {
            Folder::Counted(presets) => Some(presets),
            _ => None,
        }
    }

    /// Brings the texts and Save in line with the values.
    fn update(&self) {
        let size = self.size();
        for entry in [&self.width, &self.height] {
            set_class(entry, "error", entry_value(entry).and_then(even_size).is_none());
        }
        let performance_ok = self.performance.update();
        let eco_ok = self.eco.update();

        match &*self.folder_state.borrow() {
            Folder::Counting => {
                say(&self.badge, "Counting presets…", false);
                say(&self.folder_text, FOLDER_HINT, false);
            }
            Folder::Unusable(problem) => {
                say(&self.badge, problem, true);
                say(&self.folder_text, "Choose a folder that contains presets (.milk files).", true);
            }
            Folder::Counted(presets) => {
                say(&self.badge, &counted(*presets, "preset"), false);
                say(&self.folder_text, FOLDER_HINT, false);
            }
        }

        let fits = self.update_estimate(size);
        let ready = size.is_some()
            && performance_ok
            && eco_ok
            && self.presets().is_some()
            && !self.checking_audio.get()
            && !self.learning.get();
        self.save.set_sensitive(ready && fits && !self.saving.get());
    }

    /// Shows the estimate under the preview size. Returns whether the previews to be made fit on
    /// the drive.
    fn update_estimate(&self, size: Option<(u32, u32)>) -> bool {
        let Some(size) = size else {
            let (min, max) = (SIZE_RANGE.start(), thousands((*SIZE_RANGE.end()).into()));
            say(&self.size_text, &format!("Width and height can each be from {min} to {max} px."), true);
            return false;
        };
        let Some(presets) = self.presets() else {
            say(&self.size_text, SIZE_HINT, false);
            return true;
        };
        let whole = Estimate::new(presets, size);
        let line = format!(
            "{SIZE_HINT}\nEstimate: about {} and {} for {}.",
            estimate::duration(whole.seconds),
            estimate::size(whole.bytes),
            counted(presets, "preset")
        );
        let changes = self.changes();
        if changes.is_empty() {
            say(&self.size_text, &line, false);
            return true;
        }
        let (needed, free) = self.rebuild_estimate(presets, size, &changes);
        let Some(free) = free else {
            say(&self.size_text, &format!("{line}\nFree space can’t be read, so it’s unknown whether they fit."), true);
            return false;
        };
        let missing = needed.missing_bytes(free);
        if missing > 0.0 {
            let text =
                format!("{line}\nNot enough free space: free up {} more or choose a smaller size.", estimate::size(missing));
            say(&self.size_text, &text, true);
            return false;
        }
        say(&self.size_text, &line, false);
        true
    }

    /// What the run for `changes` takes, and the space it may use: the current previews count as
    /// free when they are all made again, since each is replaced.
    fn rebuild_estimate(&self, presets: u64, size: (u32, u32), changes: &[Change]) -> (Estimate, Option<f64>) {
        let free = free_space(&data_dir());
        if changes.contains(&Change::Audio) || changes.contains(&Change::Size) {
            (Estimate::previews_only(presets, size), free.map(|f| f + self.preview_bytes as f64))
        } else {
            (Estimate::new(presets, size), free)
        }
    }

    fn save_clicked(&self) {
        let changes = self.changes();
        if changes.is_empty() {
            return self.save_now(false);
        }
        let (Some(presets), Some(size)) = (self.presets(), self.size()) else { return };
        let (estimate, _) = self.rebuild_estimate(presets, size, &changes);
        let this = self.this.clone();
        confirm(
            &self.save,
            "Rebuild previews?",
            &rebuild_text(&changes, presets, &estimate),
            ("Keep editing", "Save and rebuild"),
            false,
            move || {
                if let Some(this) = this.upgrade() {
                    this.save_now(true);
                }
            },
        );
    }

    /// Saves, and with `rebuild` starts an inventory run, then leaves the page.
    fn save_now(&self, rebuild: bool) {
        self.saving.set(true);
        self.update();
        self.cancel.set_sensitive(false);
        self.stop_playing();
        let folder = self.folder.borrow().clone();
        let audio = self.audio.borrow().clone();
        let convert = self.audio_changed.get() && self.chosen_audio.borrow().is_some();
        let custom_audio = self.custom_audio.clone();
        let gains: Vec<(String, f64)> = self.gains.borrow().iter().map(|(k, v)| (k.clone(), *v)).collect();
        let noises: Vec<(String, Option<(Vec<u8>, i64)>)> = self
            .learned
            .borrow()
            .iter()
            .map(|(k, noise)| (k.clone(), noise.as_ref().map(|(profile, at)| (profile.to_bytes(), *at))))
            .collect();
        let page = (self.size(), self.performance.values(), self.eco.values(), self.microphone.borrow().clone());
        let chosen_audio = self.chosen_audio.borrow().clone();
        let this = self.this.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || -> Result<(), String> {
                let text = |e: Error| e.to_string();
                let mut inventory = Inventory::open(&data_dir()).map_err(text)?;
                let (Some(preview_size), Some(performance), Some(eco), microphone) = page else {
                    return Err("a value isn’t valid".into());
                };
                if convert {
                    audio::convert(&audio, &custom_audio).map_err(|e| e.to_string())?;
                }
                // The audio source may have been changed in the header meanwhile, and Eco mode in
                // the player.
                let current = inventory.settings().map_err(text)?;
                let settings = Settings {
                    presets_folder: folder,
                    audio_source: current.audio_source,
                    microphone,
                    preview_audio: chosen_audio,
                    preview_size,
                    fps: performance.fps,
                    mesh: performance.mesh,
                    render_scale: performance.render_scale,
                    eco_mode: current.eco_mode,
                    eco,
                };
                inventory.save_settings(&settings).map_err(text)?;
                for (key, gain) in gains {
                    inventory.set_microphone_gain(&key, gain).map_err(text)?;
                }
                for (key, noise) in noises {
                    match noise {
                        Some((profile, at)) => inventory.set_microphone_noise(&key, &profile, at),
                        None => inventory.clear_microphone_noise(&key),
                    }
                    .map_err(text)?;
                }
                if rebuild {
                    inventory.start_run().map_err(text)?;
                }
                Ok(())
            });
            let problem = match result.await {
                Ok(Ok(())) => {
                    if let Some(this) = this.upgrade() {
                        this.leave(if rebuild { Closed::Rebuild } else { Closed::Saved });
                    }
                    return;
                }
                Ok(Err(e)) => e,
                Err(_) => "unexpected error".into(),
            };
            let Some(this) = this.upgrade() else { return };
            this.saving.set(false);
            this.cancel.set_sensitive(true);
            this.update();
            say(&this.lead, &format!("The preferences couldn’t be saved: {problem}"), true);
        });
    }
}

impl Drop for Preferences {
    fn drop(&mut self) {
        if let Some(timer) = self.meter_timer.take() {
            timer.remove();
        }
        if let Some(player) = self.audio_player.take() {
            player.force_exit();
        }
    }
}

// ---- Values ----

/// What makes previews out of date, between the saved settings and the page.
fn rebuild_changes(saved: &Settings, folder: &std::path::Path, audio_changed: bool, size: Option<(u32, u32)>) -> Vec<Change> {
    let mut changes = Vec::new();
    if folder != saved.presets_folder {
        changes.push(Change::Folder);
    }
    if audio_changed {
        changes.push(Change::Audio);
    }
    if size.is_some_and(|size| size != saved.preview_size) {
        changes.push(Change::Size);
    }
    changes
}

/// What the rebuild confirmation says.
fn rebuild_text(changes: &[Change], presets: u64, estimate: &Estimate) -> String {
    let all = changes.contains(&Change::Audio) || changes.contains(&Change::Size);
    let what = match (changes.contains(&Change::Audio), changes.contains(&Change::Size)) {
        (true, true) => "preview audio and size",
        (true, false) => "preview audio",
        _ => "preview size",
    };
    let time = estimate::duration(estimate.seconds);
    let space = estimate::size(estimate.bytes);
    let first = if all {
        let folder = if changes.contains(&Change::Folder) { " The new presets folder is scanned first." } else { "" };
        format!(
            "With the new {what}, every preview is made again: about {time} and {space} for {}.{folder}",
            counted(presets, "preset")
        )
    } else {
        format!(
            "The new presets folder is scanned, and previews are made for its presets that don’t have one yet: up to \
             about {time} and {space} for {}.",
            counted(presets, "preset")
        )
    };
    format!(
        "{first} The launcher shows the progress until it’s done. You can skip ahead once some are ready; previews \
         already made stay until each is replaced."
    )
}

/// The render scale choice closest to `scale`.
fn nearest_scale(scales: &[(f64, &str)], scale: f64) -> usize {
    let distance = |i: usize| (scales[i].0 - scale).abs();
    (0..scales.len()).min_by(|&a, &b| distance(a).total_cmp(&distance(b))).unwrap_or(scales.len() - 1)
}

/// The rows for one set of performance values: the player's usual ones, or Eco mode's.
struct PerformanceRows {
    fps_hint: &'static str,
    mesh_hint: &'static str,
    fps_text: gtk::Label,
    fps: gtk::Entry,
    mesh_text: gtk::Label,
    mesh_width: gtk::Entry,
    mesh_height: gtk::Entry,
    scales: &'static [(f64, &'static str)],
    scale_buttons: Vec<gtk::ToggleButton>,
    saved: Performance,
}

impl PerformanceRows {
    /// `name` starts the entries' accessible names, to tell the two sets apart.
    fn new(
        name: &str,
        fps_hint: &'static str,
        mesh_hint: &'static str,
        scales: &'static [(f64, &'static str)],
        saved: Performance,
    ) -> Self {
        let scale_buttons: Vec<_> = scales
            .iter()
            .map(|(_, name)| gtk::ToggleButton::builder().label(*name).focus_on_click(false).css_classes(["segment"]).build())
            .collect();
        for button in &scale_buttons[1..] {
            button.set_group(Some(&scale_buttons[0]));
        }
        let capitalized = |words: &str| if name.is_empty() { words.to_owned() } else { format!("{name}{}", words.to_lowercase()) };
        Self {
            fps_hint,
            mesh_hint,
            fps_text: text(fps_hint, "card-text"),
            fps: number_entry(&capitalized("Frame rate"), 3),
            mesh_text: text(mesh_hint, "card-text"),
            mesh_width: number_entry(&capitalized("Mesh width"), 3),
            mesh_height: number_entry(&capitalized("Mesh height"), 3),
            scales,
            scale_buttons,
            saved,
        }
    }

    fn card(&self, icon: gtk::Image, title: &str, description: &str, scale_hint: &str) -> gtk::Box {
        let card = column(0, "card");
        card.append(&heading(icon, title, Some(&text(description, "card-text"))));
        card.append(&divider());
        card.append(&setting("Frame rate", &self.fps_text, 8, &[self.fps.upcast_ref(), label("fps", "unit").upcast_ref()]));
        card.append(&divider());
        card.append(&setting(
            "Mesh size",
            &self.mesh_text,
            8,
            &[self.mesh_width.upcast_ref(), label("×", "unit").upcast_ref(), self.mesh_height.upcast_ref()],
        ));
        card.append(&divider());
        let scales = gtk::Box::builder()
            .homogeneous(true)
            .valign(gtk::Align::Center)
            .css_classes(["audio-switch", "choice-switch"])
            .build();
        for button in &self.scale_buttons {
            scales.append(button);
        }
        card.append(&setting("Render scale", &text(scale_hint, "card-text"), 9, &[scales.upcast_ref()]));
        card
    }

    fn fill_in(&self) {
        self.fps.set_text(&self.saved.fps.to_string());
        self.mesh_width.set_text(&self.saved.mesh.0.to_string());
        self.mesh_height.set_text(&self.saved.mesh.1.to_string());
        self.scale_buttons[nearest_scale(self.scales, self.saved.render_scale)].set_active(true);
    }

    fn entries(&self) -> [&gtk::Entry; 3] {
        [&self.fps, &self.mesh_width, &self.mesh_height]
    }

    fn fps(&self) -> Option<u32> {
        entry_value(&self.fps).filter(|fps| FPS_RANGE.contains(fps))
    }

    fn mesh(&self) -> Option<(u32, u32)> {
        let value = |entry| entry_value(entry).filter(|side| MESH_RANGE.contains(side));
        Some((value(&self.mesh_width)?, value(&self.mesh_height)?))
    }

    fn render_scale(&self) -> f64 {
        let chosen = self.scale_buttons.iter().position(|b| b.is_active()).unwrap_or(self.scales.len() - 1);
        // An unchanged choice keeps the saved value, which may lie between the choices.
        if chosen == nearest_scale(self.scales, self.saved.render_scale) { self.saved.render_scale } else { self.scales[chosen].0 }
    }

    /// The values, if they're all valid.
    fn values(&self) -> Option<Performance> {
        Some(Performance { fps: self.fps()?, mesh: self.mesh()?, render_scale: self.render_scale() })
    }

    /// Marks invalid values and explains them. Returns whether all are valid.
    fn update(&self) -> bool {
        let fps_ok = self.fps().is_some();
        set_class(&self.fps, "error", !fps_ok);
        say(&self.fps_text, if fps_ok { self.fps_hint } else { "The frame rate can be from 10 to 60 fps." }, !fps_ok);
        for entry in [&self.mesh_width, &self.mesh_height] {
            set_class(entry, "error", entry_value(entry).filter(|side| MESH_RANGE.contains(side)).is_none());
        }
        let mesh_ok = self.mesh().is_some();
        say(&self.mesh_text, if mesh_ok { self.mesh_hint } else { "Each side can be from 8 to 256." }, !mesh_ok);
        fps_ok && mesh_ok
    }
}

/// Where a level in dB is along the meter, from 0 to 1. Full scale is where clipping starts.
fn level_position(db: f64) -> f64 {
    if db >= 0.0 { 1.0 } else { ((db - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0) * METER_CLIP_AT }
}

// ---- Widgets ----

fn number_entry(name: &str, chars: i32) -> gtk::Entry {
    let entry = size_entry(name);
    entry.set_max_length(chars);
    entry.set_width_request(60);
    entry
}

/// The level meter: a recessed rail with its zones tinted, filled up to the level.
fn draw_level(cr: &gtk::cairo::Context, width: f64, height: f64, db: f64) {
    let rounded = |x: f64, y: f64, w: f64, h: f64| {
        let r = (h / 2.0).min(w / 2.0);
        cr.new_sub_path();
        cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2);
        cr.arc(x + r, y + r, r, std::f64::consts::FRAC_PI_2, 3.0 * std::f64::consts::FRAC_PI_2);
        cr.close_path();
    };
    let rail = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, height);
    rail.add_color_stop_rgb(0.0, 0.071, 0.090, 0.114);
    rail.add_color_stop_rgb(1.0, 0.157, 0.184, 0.216);
    rounded(0.0, 0.0, width, height);
    let _ = cr.set_source(&rail);
    let _ = cr.fill();

    let inset = 2.67;
    let (x0, inner, y, h) = (inset, width - 2.0 * inset, inset, height - 2.0 * inset);
    let quiet = level_position(QUIET_DB);
    let zones = [
        (0.0, quiet, (0.55, 0.60, 0.65, 0.35)),
        (quiet, METER_CLIP_AT, (0.55, 0.85, 0.83, 0.25)),
        (METER_CLIP_AT, 1.0, (0.85, 0.42, 0.45, 0.45)),
    ];
    for (from, to, (r, g, b, a)) in zones {
        cr.set_source_rgba(r, g, b, a);
        cr.rectangle(x0 + inner * from, y, inner * (to - from), h);
        let _ = cr.fill();
    }
    let level = level_position(db);
    if level > 0.0 {
        let fill = gtk::cairo::LinearGradient::new(0.0, y, 0.0, y + h);
        if db >= 0.0 {
            fill.add_color_stop_rgb(0.0, 0.95, 0.76, 0.80);
            fill.add_color_stop_rgb(1.0, 0.70, 0.36, 0.42);
        } else {
            fill.add_color_stop_rgb(0.0, 0.63, 0.84, 0.85);
            fill.add_color_stop_rgb(1.0, 0.31, 0.55, 0.57);
        }
        rounded(x0, y, (inner * level).max(h), h);
        let _ = cr.set_source(&fill);
        let _ = cr.fill();
    }
}

/// A floating confirmation with its buttons at the top, within reach. `act` runs on the second
/// button.
fn confirm(
    near: &impl IsA<gtk::Widget>,
    title: &str,
    body: &str,
    (keep, go): (&str, &str),
    destructive: bool,
    act: impl Fn() + 'static,
) {
    let keep = button(keep, 150);
    let go = button(go, 170);
    go.add_css_class(if destructive { "destructive" } else { "accent" });
    go.set_hexpand(true);
    go.set_halign(gtk::Align::End);
    let buttons = gtk::Box::builder().spacing(16).build();
    buttons.append(&keep);
    buttons.append(&go);
    let content = column(16, "dialog");
    content.append(&buttons);
    content.append(&text(title, "card-title"));
    content.append(&text(body, "card-text"));
    let dialog = adw::Dialog::builder()
        .title(title)
        .presentation_mode(adw::DialogPresentationMode::Floating)
        .content_width(480)
        .child(&content)
        .default_widget(&keep)
        .focus_widget(&keep)
        .css_classes(["confirm"])
        .build();
    keep.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    go.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
            act();
        }
    ));
    dialog.present(Some(near));
}

#[cfg(test)]
mod tests {
    use super::*;
    use projectm_inventory::AudioSource;
    use std::path::Path;

    fn saved() -> Settings {
        Settings {
            presets_folder: "/presets".into(),
            audio_source: AudioSource::System,
            microphone: None,
            preview_audio: None,
            preview_size: (600, 400),
            fps: 30,
            mesh: (48, 36),
            render_scale: 1.0,
            eco_mode: false,
            eco: Performance { fps: 20, mesh: (32, 24), render_scale: 0.5 },
        }
    }

    #[test]
    fn what_needs_a_rebuild() {
        let s = saved();
        assert!(rebuild_changes(&s, Path::new("/presets"), false, Some((600, 400))).is_empty());
        // An invalid size isn't a change; Save is off then anyway.
        assert!(rebuild_changes(&s, Path::new("/presets"), false, None).is_empty());
        assert_eq!(rebuild_changes(&s, Path::new("/other"), false, Some((600, 400))), [Change::Folder]);
        assert_eq!(rebuild_changes(&s, Path::new("/presets"), true, Some((1200, 800))), [Change::Audio, Change::Size]);
    }

    #[test]
    fn rebuild_wording() {
        let estimate = Estimate { seconds: 3600.0 * 14.0, bytes: 14e9 };
        let size = rebuild_text(&[Change::Size], 13_988, &estimate);
        assert!(size.starts_with("With the new preview size, every preview is made again"), "{size}");
        assert!(size.contains("13,988 presets"), "{size}");
        let both = rebuild_text(&[Change::Folder, Change::Audio, Change::Size], 10, &estimate);
        assert!(both.contains("preview audio and size") && both.contains("scanned first"), "{both}");
        let folder = rebuild_text(&[Change::Folder], 10, &estimate);
        assert!(folder.starts_with("The new presets folder is scanned"), "{folder}");
    }

    #[test]
    fn render_scales_and_meter() {
        assert_eq!(nearest_scale(RENDER_SCALES, 1.0), 2);
        assert_eq!(nearest_scale(RENDER_SCALES, 0.5), 0);
        assert_eq!(nearest_scale(RENDER_SCALES, 0.7), 1);
        assert_eq!(nearest_scale(RENDER_SCALES, 0.3), 0);
        assert_eq!(nearest_scale(ECO_RENDER_SCALES, 0.25), 0);
        assert_eq!(nearest_scale(ECO_RENDER_SCALES, 0.3), 0);
        assert_eq!(nearest_scale(ECO_RENDER_SCALES, 0.5), 1);
        assert_eq!(level_position(METER_FLOOR_DB), 0.0);
        assert_eq!(level_position(-200.0), 0.0);
        assert!((level_position(-0.001) - METER_CLIP_AT).abs() < 1e-3);
        assert_eq!(level_position(0.0), 1.0);
        assert!(level_position(QUIET_DB) < level_position(-10.0));
    }
}
