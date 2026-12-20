//! First-time setup, second screen: the inventory while it runs.

use crate::estimate::{self, Estimate, capitalized, counted, moment, thousands};
use crate::film::Filmstrip;
use crate::runner::{Event, Runner, Step, StepState};
use crate::storage::data_dir;
use crate::widgets::{self, *};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use projectm_inventory::{Error, Inventory, Preset, Progress, Run, Settings};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const STEPS: [(Step, &str); 4] = [
    (Step::Thumbnail, "Thumbnail"),
    (Step::Clip, "Preview clip"),
    (Step::Profile, "Performance profile"),
    (Step::Intensity, "Intensity score"),
];

/// The expected completion changes at most this often.
const COMPLETION_INTERVAL: Duration = Duration::from_secs(60);

/// Shows the current run, and starts or resumes it. If the inventory has been finished, shows that
/// instead. `canceled` is called once a run has been canceled and its data deleted.
pub fn screen(canceled: impl Fn() + 'static) -> Result<gtk::Widget, Error> {
    let inventory = Inventory::open(&data_dir())?;
    let settings = inventory.settings()?;
    let run = inventory.current_run()?;
    let finished = inventory.recently_completed(30)?;
    let building = Building::new(settings, run, &finished, Box::new(canceled));
    let screen = widgets::screen(Some(building.cancel.upcast_ref()), &building.content());
    building.connect();
    if run.is_some() {
        building.clone().start(&screen);
    } else {
        building.show_finished();
    }
    Ok(screen.upcast())
}

struct Building {
    settings: Settings,
    run: Option<Run>,
    canceled: Box<dyn Fn()>,
    runner: RefCell<Option<Runner>>,
    /// Keeps the tablet from suspending.
    inhibitor: Cell<Option<u32>>,
    progress: Cell<Option<Progress>>,
    paused: Cell<bool>,
    completion_shown: Cell<Option<Instant>>,

    title: gtk::Label,
    lead: gtk::Label,
    cancel: gtk::Button,
    summary: gtk::Label,
    done: Stat,
    completion: Stat,
    disk: Stat,
    meter: gtk::ProgressBar,
    meter_text: gtk::Label,
    now_rendering: gtk::Box,
    position: gtk::Label,
    thumbnail: Thumbnail,
    name: gtk::Label,
    path: gtk::Label,
    steps: [StepRow; 4],
    film: Rc<Filmstrip>,
}

impl Building {
    fn new(settings: Settings, run: Option<Run>, finished: &[Preset], canceled: Box<dyn Fn()>) -> Rc<Self> {
        let cancel = button("Cancel", 107);
        let thumbnail = Thumbnail::new();
        let newest = finished.iter().find_map(|p| p.preview.as_ref()?.files.as_ref());
        if let Some(texture) = newest.and_then(|files| gdk::Texture::from_filename(&files.thumb).ok()) {
            thumbnail.show(&texture);
        }
        Rc::new(Self {
            settings,
            run,
            canceled,
            runner: RefCell::default(),
            inhibitor: Cell::default(),
            progress: Cell::default(),
            paused: Cell::default(),
            completion_shown: Cell::default(),
            title: label("Building previews", "welcome"),
            lead: text(
                "Each preset is rendered, measured for performance and scored for intensity. The launcher opens \
                 automatically when they’re all done.",
                "lead",
            ),
            cancel,
            summary: text("", "card-text"),
            done: Stat::new("Presets done", true),
            completion: Stat::new("Expected completion", true),
            disk: Stat::new("Disk used so far", false),
            meter: gtk::ProgressBar::builder().css_classes(["meter"]).build(),
            meter_text: text("", "note"),
            now_rendering: column(0, "card"),
            position: text("", "card-text"),
            thumbnail,
            name: ellipsized("", "preset-name", gtk::pango::EllipsizeMode::End),
            path: ellipsized("", "preset-path", gtk::pango::EllipsizeMode::Middle),
            steps: STEPS.map(|(_, name)| StepRow::new(name)),
            film: Filmstrip::new(finished),
        })
    }

    // ---- Layout ----

    fn content(&self) -> gtk::Box {
        let content = column(28, "setup");
        content.append(&introduction(&self.title, &self.lead));

        for stat in [&self.done, &self.completion, &self.disk] {
            stat.value.add_css_class("small");
        }
        let card = column(0, "card");
        card.append(&heading(icon!("clock", 23), "Progress", Some(&self.summary)));
        card.append(&divider());
        card.append(&stats(&[&self.done, &self.completion, &self.disk]));
        card.append(&meter(&self.meter, &self.meter_text));
        content.append(&card);

        let card = &self.now_rendering;
        card.append(&heading(icon!("wave", 23), "Now rendering", Some(&self.position)));
        card.append(&divider());
        let picture = framed(&self.thumbnail.widget, (340, 227));
        let steps = column(12, "steps");
        for step in &self.steps {
            steps.append(&step.widget);
        }
        let details = column(7, "details");
        details.set_hexpand(true);
        details.append(&self.name);
        details.append(&self.path);
        details.append(&steps);
        let body = gtk::Box::builder().spacing(24).css_classes(["rendering"]).build();
        body.append(&picture);
        body.append(&details);
        card.append(&body);
        content.append(card);

        // Its filmstrip runs to the card's edges.
        let card = column(0, "card");
        card.add_css_class("film-card");
        card.set_overflow(gtk::Overflow::Hidden);
        card.append(&heading(icon!("check-circle", 23), "Completed renders", None));
        card.append(&divider());
        card.append(&self.film.widget);
        content.append(&card);
        content
    }

    // ---- Running ----

    fn connect(self: &Rc<Self>) {
        self.cancel.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.confirm_cancel()
        ));
    }

    /// Runs the inventory for as long as the screen exists. The screen owns this through a timer.
    fn start(self: Rc<Self>, screen: &gtk::Box) {
        say(&self.summary, "Getting ready…", false);
        self.reset_steps();
        self.update_figures();

        let (sender, events) = async_channel::unbounded();
        self.runner.replace(Some(Runner::start(data_dir(), display_size(), sender)));
        let this = Rc::downgrade(&self);
        glib::spawn_future_local(async move {
            while let Ok(event) = events.recv().await {
                let Some(this) = this.upgrade() else { break };
                // Once canceled, what is still on its way no longer matters.
                if this.runner.borrow().is_some() {
                    this.handle(event);
                }
            }
        });

        let timer = glib::timeout_add_seconds_local(
            1,
            glib::clone!(
                #[strong(rename_to = this)]
                self,
                move || {
                    this.update_completion(false);
                    glib::ControlFlow::Continue
                }
            ),
        );
        let timer = Cell::new(Some(timer));
        screen.connect_map(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.keep_awake(true)
        ));
        screen.connect_destroy(move |_| {
            self.keep_awake(false);
            self.reset_steps();
            // Waits, or a render would be left running when the app closes.
            if let Some(mut runner) = self.runner.take() {
                runner.stop();
            }
            if let Some(timer) = timer.take() {
                timer.remove();
            }
        });
    }

    fn handle(&self, event: Event) {
        if !matches!(event, Event::Paused(_) | Event::Scanning) && self.paused.replace(false) {
            self.describe_run();
            self.update_completion(true);
        }
        match event {
            Event::Scanning => say(&self.summary, "Looking for new and changed presets…", false),
            Event::Paused(reason) => {
                self.paused.set(true);
                self.reset_steps();
                say(&self.summary, &reason, true);
                self.update_completion(true);
            }
            Event::Progress(progress) => {
                let before = self.progress.replace(Some(progress));
                // Shown right away once it is based on measured times.
                let measured = |p: Progress| p.seconds_per_preset.is_some();
                let first = before.is_none_or(|before| measured(before) != measured(progress));
                self.describe_run();
                self.update_figures();
                self.update_completion(first);
            }
            Event::Preset(preset) => self.show_preset(&preset),
            Event::Step(step, state) => {
                let i = STEPS.iter().position(|(s, _)| *s == step).expect("every step is listed");
                self.steps[i].show(&state);
            }
            Event::Thumbnail(texture) => {
                self.thumbnail.show(&texture);
            }
            Event::Completed(preset) => self.film.add(*preset),
            Event::Finished => self.show_finished(),
            Event::Failed(message) => {
                self.keep_awake(false);
                self.reset_steps();
                self.paused.set(true);
                say(&self.summary, &format!("The previews can’t be built: {message}"), true);
                self.update_completion(true);
            }
        }
    }

    fn describe_run(&self) {
        let (width, height) = self.settings.preview_size;
        let audio = self.settings.preview_audio.as_deref().unwrap_or("the default track");
        let text =
            format!("Rendering {} × {} previews with {audio}.", thousands(width.into()), thousands(height.into()));
        say(&self.summary, &text, false);
    }

    fn show_preset(&self, preset: &Preset) {
        let progress = self.progress.get();
        let position = progress.map(|p| format!("preset {} of {}", thousands(p.done + 1), thousands(p.total)));
        let collection = Some(preset.collection.clone()).filter(|c| !c.is_empty());
        let parts: Vec<String> = [collection, position].into_iter().flatten().collect();
        self.position.set_label(&capitalized_if(parts.len() == 1, &parts.join(" · ")));
        self.name.set_label(&preset.name);
        self.name.set_tooltip_text(Some(&preset.name));
        self.path.set_label(&preset.path.replace('/', " / "));
        self.thumbnail.set_outdated();
        self.reset_steps();
    }

    fn reset_steps(&self) {
        for step in &self.steps {
            step.show(&StepState::ToDo);
        }
    }

    /// Average time per preset: measured once there is enough to go by, estimated until then.
    fn seconds_per_preset(&self, progress: &Progress) -> f64 {
        progress.seconds_per_preset.unwrap_or_else(|| Estimate::new(1, self.settings.preview_size).seconds)
    }

    fn update_figures(&self) {
        let started = self.run.and_then(|run| {
            let started = glib::DateTime::from_unix_local(run.started_at / 1000).ok()?;
            moment(&glib::DateTime::now_local().ok()?, &started)
        });
        let Some(progress) = self.progress.get() else {
            if let Some(started) = started {
                self.meter_text.set_label(&format!("Started {started}"));
            }
            return;
        };
        let Progress { total, done, bytes_written, .. } = progress;
        let share = if total > 0 { done as f64 / total as f64 } else { 0.0 };
        // Not 100% before it is all done.
        let percent = (share * 100.0).floor();
        self.done.value.set_label(&format!("{} of {}", thousands(done), thousands(total)));
        let seconds = self.seconds_per_preset(&progress).round().max(1.0);
        self.done.note.set_label(&format!("{percent}% · about {seconds} s each"));

        self.disk.value.set_label(&if bytes_written == 0 { "0 MB".into() } else { estimate::size(bytes_written as f64) });
        let expected = match (done, bytes_written) {
            (0, _) | (_, 0) => Estimate::new(total, self.settings.preview_size).bytes,
            (done, bytes) => bytes as f64 / done as f64 * total as f64,
        };
        self.disk.note.set_label(&format!("Of about {}", estimate::size(expected)));

        self.meter.set_fraction(share);
        let started = started.map(|s| format!(" · started {s}")).unwrap_or_default();
        self.meter_text.set_label(&format!("{percent}% complete{started}"));
    }

    fn update_completion(&self, now: bool) {
        if !now && self.completion_shown.get().is_some_and(|t| t.elapsed() < COMPLETION_INTERVAL) {
            return;
        }
        let value = &self.completion.value;
        if self.paused.get() {
            value.set_label("Paused");
            self.completion.note.set_label("Until rendering goes on");
            return;
        }
        let Some(progress) = self.progress.get() else { return };
        let left = (progress.total - progress.done) as f64 * self.seconds_per_preset(&progress);
        let Some(finish) = glib::DateTime::now_local().ok().and_then(|now| estimate::finish(&now, left)) else { return };
        let finish = capitalized(finish.strip_prefix("at ").unwrap_or(&finish));
        set_class(value, "long", finish.chars().count() > 18);
        value.set_label(&finish);
        self.completion.note.set_label(&format!("About {} left", estimate::duration(left)));
        self.completion_shown.set(Some(Instant::now()));
    }

    fn show_finished(&self) {
        self.keep_awake(false);
        self.title.set_label("Previews are ready");
        self.lead.set_label("Every preset has been rendered, measured for performance and scored for intensity.");
        self.cancel.set_visible(false);
        self.now_rendering.set_visible(false);
        let totals = Inventory::open(&data_dir()).and_then(|inventory| inventory.preview_totals());
        let (presets, bytes) = totals.unwrap_or_default();
        self.describe_run();
        self.summary.set_label(&self.summary.label().replacen("Rendering", "Rendered", 1));
        self.done.value.set_label(&thousands(presets));
        self.done.note.set_label("100%");
        self.completion.value.set_label("Done");
        self.completion.note.set_label("Nothing left to render");
        self.disk.value.set_label(&estimate::size(bytes as f64));
        self.disk.note.set_label("Clips and thumbnails");
        self.meter.set_fraction(1.0);
        self.meter_text.set_label("100% complete");
    }

    /// Keeps the tablet from suspending. The screen may still turn off.
    fn keep_awake(&self, on: bool) {
        let Some(app) = gio::Application::default().and_downcast::<gtk::Application>() else { return };
        match (on, self.inhibitor.take()) {
            (true, None) => {
                let window = self.title.root().and_downcast::<gtk::Window>();
                let flags = gtk::ApplicationInhibitFlags::SUSPEND;
                let cookie = app.inhibit(window.as_ref(), flags, Some("Building previews"));
                self.inhibitor.set(Some(cookie).filter(|&c| c != 0));
            }
            (false, Some(cookie)) => app.uninhibit(cookie),
            (_, unchanged) => self.inhibitor.set(unchanged),
        }
    }

    // ---- Canceling ----

    fn confirm_cancel(self: &Rc<Self>) {
        // The buttons are at the top, within reach of the hand holding the tablet.
        let keep = button("Keep building", 150);
        let delete = button("Cancel and delete", 170);
        delete.add_css_class("destructive");
        delete.set_hexpand(true);
        delete.set_halign(gtk::Align::End);
        let buttons = gtk::Box::builder().spacing(16).build();
        buttons.append(&keep);
        buttons.append(&delete);

        let previews = match self.progress.get().map_or(0, |p| p.done) {
            0 => "Anything rendered so far will be deleted.".into(),
            1 => "The preview made so far will be deleted.".into(),
            n => format!("The {} made so far will be deleted.", counted(n, "preview")),
        };
        let content = column(16, "dialog");
        content.append(&buttons);
        content.append(&text("Cancel building previews?", "card-title"));
        content.append(&text(
            &format!("{previews} When you start again, the inventory begins from scratch."),
            "card-text",
        ));
        let dialog = adw::Dialog::builder()
            .title("Cancel building previews?")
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
        delete.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            #[weak(rename_to = this)]
            self,
            move |_| {
                dialog.close();
                this.cancel();
            }
        ));
        dialog.present(Some(&self.cancel));
    }

    fn cancel(self: &Rc<Self>) {
        // Gone if the last preset was finished while the question was on screen.
        let (Some(mut runner), Some(run)) = (self.runner.take(), self.run) else { return };
        self.cancel.set_sensitive(false);
        self.film.set_playing(false);
        say(&self.summary, "Canceling…", false);
        let this = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                runner.stop();
                Inventory::open(&data_dir())?.cancel_run(run)
            });
            let problem = match result.await {
                Ok(Ok(())) => {
                    this.keep_awake(false);
                    return (this.canceled)();
                }
                Ok(Err(e)) => e.to_string(),
                Err(_) => "unexpected error".into(),
            };
            this.paused.set(true);
            this.update_completion(true);
            say(&this.summary, &format!("The previews couldn’t be deleted ({problem}). Restart the app to go on."), true);
        });
    }
}

/// The newest thumbnail. It is blurred while the next one is being made, which then fades in over
/// it as the blur goes away.
struct Thumbnail {
    /// Two pictures that take turns. The blur is on the stack, so it covers both during the fade.
    widget: gtk::Stack,
    pictures: [gtk::Picture; 2],
    current: Cell<usize>,
}

impl Thumbnail {
    fn new() -> Self {
        let widget = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            // As long as the blur takes to go away in style.css.
            .transition_duration(600)
            .css_classes(["thumbnail"])
            .build();
        let pictures = [(); 2].map(|_| {
            gtk::Picture::builder()
                .content_fit(gtk::ContentFit::Cover)
                .can_shrink(true)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build()
        });
        for picture in &pictures {
            widget.add_child(picture);
        }
        Self { widget, pictures, current: Cell::default() }
    }

    fn set_outdated(&self) {
        self.widget.add_css_class("outdated");
    }

    fn show(&self, texture: &gdk::Texture) {
        let next = 1 - self.current.get();
        self.current.set(next);
        self.pictures[next].set_paintable(Some(texture));
        self.widget.set_visible_child(&self.pictures[next]);
        self.widget.remove_css_class("outdated");
    }
}

/// One step of the preset being rendered.
struct StepRow {
    widget: gtk::Box,
    status: gtk::CenterBox,
    name: gtk::Label,
    note: gtk::Label,
    /// Counts the seconds while the step is running.
    counter: RefCell<Option<glib::SourceId>>,
}

impl StepRow {
    fn new(name: &str) -> Self {
        let status = gtk::CenterBox::builder().valign(gtk::Align::Center).css_classes(["status"]).build();
        let name = label(name, "step-name");
        let note = ellipsized("", "preset-path", gtk::pango::EllipsizeMode::End);
        let widget = gtk::Box::builder().spacing(11).css_classes(["step"]).build();
        widget.append(&status);
        widget.append(&name);
        widget.append(&note);
        Self { widget, status, name, note, counter: RefCell::default() }
    }

    fn show(&self, state: &StepState) {
        let (icon, class, note) = match state {
            StepState::ToDo => (None, "to-do", ""),
            StepState::Running(note) => (Some(icon!("running", 20)), "running", note.as_str()),
            StepState::Done(note) => (Some(icon!("check", 12)), "done", note.as_str()),
            StepState::Failed(note) => (None, "failed", note.as_str()),
        };
        self.status.set_center_widget(icon.as_ref());
        self.widget.set_css_classes(&["step", class]);
        self.note.set_label(note);
        self.name.set_tooltip_text(Some(note).filter(|n| !n.is_empty()));
        if let Some(counter) = self.counter.take() {
            counter.remove();
        }
        if let StepState::Running(note) = state {
            self.count_seconds(note);
        }
    }

    /// Shows "(1s)" right away: the count is of the second the step is in. Ends by itself once
    /// the screen is gone.
    fn count_seconds(&self, note: &str) {
        let started = Instant::now();
        let note = note.to_owned();
        let label = self.note.downgrade();
        let show = move || {
            let Some(label) = label.upgrade() else { return glib::ControlFlow::Break };
            let seconds = started.elapsed().as_secs() + 1;
            label.set_label(format!("{note} ({seconds}s)").trim_start());
            glib::ControlFlow::Continue
        };
        show();
        let counter = glib::timeout_add_local(Duration::from_secs(1), show);
        self.counter.replace(Some(counter));
    }
}

fn ellipsized(text: &str, class: &str, mode: gtk::pango::EllipsizeMode) -> gtk::Label {
    let label = label(text, class);
    label.set_ellipsize(mode);
    label
}

fn capitalized_if(condition: bool, text: &str) -> String {
    if condition { capitalized(text) } else { text.into() }
}

/// The size of the tablet's own screen in physical pixels, in landscape: what performance is
/// measured at. Any other screen's if it has none.
fn display_size() -> (u32, u32) {
    let (a, b) = built_in_screen().or_else(any_screen).unwrap_or((1920, 1080));
    (a.max(b), a.min(b))
}

/// Asks the kernel, as GTK gets a screen's scale wrong while the screen is rotated.
fn built_in_screen() -> Option<(u32, u32)> {
    let connectors = std::fs::read_dir("/sys/class/drm").ok()?.flatten();
    connectors.into_iter().find_map(|connector| {
        let name = connector.file_name();
        let kind = name.to_str()?.split_once('-')?.1;
        if !kind.starts_with("eDP") && !kind.starts_with("DSI") {
            return None;
        }
        let modes = std::fs::read_to_string(connector.path().join("modes")).ok()?;
        let (width, height) = modes.lines().next()?.split_once('x')?;
        Some((width.parse().ok()?, height.parse().ok()?))
    })
}

fn any_screen() -> Option<(u32, u32)> {
    let monitor = gdk::Display::default()?.monitors().item(0).and_downcast::<gdk::Monitor>()?;
    let even = |side: i32| ((f64::from(side) * monitor.scale() / 2.0).round() as u32) * 2;
    Some((even(monitor.geometry().width()), even(monitor.geometry().height()))).filter(|&(w, h)| w.min(h) > 0)
}
