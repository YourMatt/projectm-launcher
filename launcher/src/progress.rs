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
/// instead. `canceled` is called once a run has been canceled and its data deleted; `browse` once
/// the run has finished, or the user skipped ahead and it has stopped. A skipped run stays
/// unfinished, so it is resumed at the next start.
///
/// After the first inventory, a run rebuilds previews for changed preferences. It can't be canceled
/// then, since that would leave presets without previews: only finished or skipped.
pub fn screen(canceled: impl Fn() + 'static, browse: impl Fn() + 'static) -> Result<gtk::Widget, Error> {
    let inventory = Inventory::open(&data_dir())?;
    let settings = inventory.settings()?;
    let run = inventory.current_run()?;
    let finished = inventory.recently_completed(30)?;
    let rebuilding = inventory.has_finished_run()?;
    let building = Building::new(settings, run, &finished, Box::new(canceled), Box::new(browse));
    building.cancel.set_visible(!rebuilding);
    building.eyebrow.set_label(if rebuilding { "REBUILDING PREVIEWS" } else { "FIRST-TIME SETUP" });
    let actions = gtk::Box::builder().spacing(11).build();
    actions.append(&building.skip);
    actions.append(&building.cancel);
    let screen = widgets::screen(Some(actions.upcast_ref()), &building.content());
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
    browse: Box<dyn Fn()>,
    runner: RefCell<Option<Runner>>,
    /// Keeps the tablet from suspending.
    inhibitor: Cell<Option<u32>>,
    progress: Cell<Option<Progress>>,
    paused: Cell<bool>,
    completion_shown: Cell<Option<Instant>>,

    eyebrow: gtk::Label,
    title: gtk::Label,
    lead: gtk::Label,
    /// Shown once a preset is done, so the browser has something to show.
    skip: gtk::Button,
    cancel: gtk::Button,
    summary: gtk::Label,
    done: Stat,
    completion: Stat,
    disk: Stat,
    meter: gtk::ProgressBar,
    meter_text: gtk::Label,
    now_rendering: gtk::Box,
    /// Seconds since the current preset started rendering.
    elapsed: gtk::Label,
    elapsed_timer: RefCell<Option<glib::SourceId>>,
    thumbnail: Thumbnail,
    name: gtk::Label,
    path: gtk::Label,
    steps: [StepRow; 4],
    film: Rc<Filmstrip>,
}

impl Building {
    fn new(
        settings: Settings,
        run: Option<Run>,
        finished: &[Preset],
        canceled: Box<dyn Fn()>,
        browse: Box<dyn Fn()>,
    ) -> Rc<Self> {
        let cancel = button("Cancel", 107);
        let skip = button("Skip ahead", 131);
        skip.add_css_class("accent");
        skip.set_visible(run.is_some() && !finished.is_empty());
        let thumbnail = Thumbnail::new();
        let newest = finished.iter().find_map(|p| p.preview.as_ref()?.files.as_ref());
        if let Some(texture) = newest.and_then(|files| gdk::Texture::from_filename(&files.thumb).ok()) {
            thumbnail.show(&texture);
        }
        Rc::new(Self {
            settings,
            run,
            canceled,
            browse,
            runner: RefCell::default(),
            inhibitor: Cell::default(),
            progress: Cell::default(),
            paused: Cell::default(),
            completion_shown: Cell::default(),
            eyebrow: label("", "eyebrow"),
            title: label("Building previews", "welcome"),
            lead: text(
                "Each preset is rendered, measured for performance and scored for intensity. The launcher opens \
                 automatically when they’re all done.",
                "lead",
            ),
            skip,
            cancel,
            summary: text("", "card-text"),
            done: Stat::new("Presets done", true),
            completion: Stat::new("Expected completion", true),
            disk: Stat::new("Disk used so far", false),
            meter: gtk::ProgressBar::builder().css_classes(["meter"]).build(),
            meter_text: text("", "note"),
            now_rendering: column(0, "card"),
            elapsed: text("", "elapsed"),
            elapsed_timer: RefCell::default(),
            thumbnail,
            name: ellipsized("", "preset-name", gtk::pango::EllipsizeMode::End),
            path: ellipsized("", "preset-path", gtk::pango::EllipsizeMode::Middle),
            // Only the profile has a note: the size it is measured at.
            steps: STEPS.map(|(step, name)| {
                let (width, height) = display_size();
                StepRow::new(name, (step == Step::Profile).then(|| format!("(at {width} × {height})")))
            }),
            film: Filmstrip::new(finished),
        })
    }

    // ---- Layout ----

    fn content(&self) -> gtk::Box {
        let content = column(28, "setup");
        let introduction = column(8, "introduction");
        introduction.append(&self.eyebrow);
        introduction.append(&self.title);
        introduction.append(&self.lead);
        content.append(&introduction);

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
        card.append(&heading_beside(icon!("wave", 23), "Now rendering", &self.elapsed));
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
        self.skip.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.skip_ahead()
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
            self.stop_elapsed();
            // Waits, or a render would be left running when the app closes.
            if let Some(mut runner) = self.runner.take() {
                runner.stop();
            }
            if let Some(timer) = timer.take() {
                timer.remove();
            }
        });
    }

    fn handle(self: &Rc<Self>, event: Event) {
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
            Event::Completed(preset) => {
                self.stop_elapsed();
                self.film.add(*preset);
            }
            Event::Finished => {
                self.show_finished();
                // The runner's thread ends by itself after this event.
                if self.runner.take().is_some() {
                    self.open_browser_soon();
                }
            }
            Event::Failed(message) => {
                self.keep_awake(false);
                self.reset_steps();
                self.stop_elapsed();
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
        self.count_elapsed();
        self.name.set_label(&preset.name);
        self.name.set_tooltip_text(Some(&preset.name));
        self.path.set_label(&preset.path.replace('/', " / "));
        self.thumbnail.set_outdated();
        self.reset_steps();
    }

    /// Shows "1s" right away: the count is of the second the render is in. Ends by itself once
    /// the screen is gone.
    fn count_elapsed(&self) {
        self.stop_elapsed();
        let started = Instant::now();
        let label = self.elapsed.downgrade();
        let show = move || {
            let Some(label) = label.upgrade() else { return glib::ControlFlow::Break };
            label.set_label(&format!("{}s", started.elapsed().as_secs() + 1));
            glib::ControlFlow::Continue
        };
        show();
        self.elapsed_timer.replace(Some(glib::timeout_add_local(Duration::from_secs(1), show)));
    }

    /// Leaves the count where it got to.
    fn stop_elapsed(&self) {
        if let Some(timer) = self.elapsed_timer.take() {
            timer.remove();
        }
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
        if self.runner.borrow().is_some() {
            self.skip.set_visible(done > 0);
        }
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
        self.skip.set_visible(false);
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

    // ---- Leaving ----

    /// Stops the inventory where it is and opens the browser. The run stays unfinished.
    fn skip_ahead(self: &Rc<Self>) {
        let Some(mut runner) = self.runner.take() else { return };
        self.skip.set_sensitive(false);
        self.cancel.set_sensitive(false);
        self.film.set_playing(false);
        self.reset_steps();
        self.stop_elapsed();
        say(&self.summary, "Stopping…", false);
        let this = self.clone();
        glib::spawn_future_local(async move {
            // Waits for the current render to stop, so nothing is left running.
            let _ = gio::spawn_blocking(move || runner.stop()).await;
            this.keep_awake(false);
            (this.browse)();
        });
    }

    /// Once the event being handled is done with: the browser takes this screen's place.
    fn open_browser_soon(self: &Rc<Self>) {
        self.keep_awake(false);
        let this = self.clone();
        glib::idle_add_local_once(move || (this.browse)());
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
    /// Shown once the step has started.
    note: Option<gtk::Label>,
}

impl StepRow {
    fn new(name: &str, note: Option<String>) -> Self {
        let status = gtk::CenterBox::builder().valign(gtk::Align::Center).css_classes(["status"]).build();
        let name = label(name, "step-name");
        let note = note.map(|note| ellipsized(&note, "preset-path", gtk::pango::EllipsizeMode::End));
        // Closer to its note than to its status.
        status.set_margin_end(6);
        let widget = gtk::Box::builder().spacing(5).css_classes(["step"]).build();
        widget.append(&status);
        widget.append(&name);
        if let Some(note) = &note {
            widget.append(note);
        }
        Self { widget, status, name, note }
    }

    fn show(&self, state: &StepState) {
        let (icon, class) = match state {
            StepState::ToDo => (None, "to-do"),
            StepState::Running => (Some(icon!("running", 20)), "running"),
            StepState::Done => (Some(icon!("check", 12)), "done"),
            StepState::Failed(_) => (None, "failed"),
        };
        self.status.set_center_widget(icon.as_ref());
        self.widget.set_css_classes(&["step", class]);
        if let Some(note) = &self.note {
            note.set_visible(*state != StepState::ToDo);
        }
        // What went wrong is there on hovering, not written out.
        let failure = match state {
            StepState::Failed(failure) => Some(capitalized(failure)),
            _ => None,
        };
        self.name.set_tooltip_text(failure.as_deref());
    }
}

fn ellipsized(text: &str, class: &str, mode: gtk::pango::EllipsizeMode) -> gtk::Label {
    let label = label(text, class);
    label.set_ellipsize(mode);
    label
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
