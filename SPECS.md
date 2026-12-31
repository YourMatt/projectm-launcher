# ProjectM Launcher



**Status:** Building — preset renderer done, player prototype done, inventory database done · Last updated 2026-12-19

Design File: [figma.com/design/b0ujFA9ow62D4gqfaHKAfR/ProjectM-Launcher](https://www.figma.com/design/b0ujFA9ow62D4gqfaHKAfR/ProjectM-Launcher?node-id=0-1&t=zwvw8fG2c80YoMZK-1 "embed:compact")

A desktop launcher for the projectM music visualizer on a Surface tablet running Debian with the Phosh shell. It lets you browse the installed presets as animated previews, filter them by how heavy and how intense they are, and play exactly one chosen preset in the launcher's own player, built on the projectM library. Audio and performance settings are kept by the launcher.

## Goals

- Browse the installed presets (about 14,000) visually instead of by filename.
- Play **one** chosen preset, with no auto-switching to others.
- Remember the audio source and performance settings in one place.
- Show how demanding each preset is, so heavy ones can be avoided on battery.
- Filter presets from **mellow** to **intense / overstimulating**.
- Hide presets that are broken on this machine.
- Fully usable with the touchscreen alone; a mouse and keyboard are optional. The device is often used without either attached.
- While the launcher is the focused app and the tablet is plugged in (not on battery), the screen stays on.

## Non-goals

- Reimplementing projectM's visuals. The launcher has its own player (see Playback approach), but rendering uses libprojectM.
- Editing presets.
- Rating presets for playlist rotation; the launcher plays one preset at a time.

## Target environment

| **Item** | **Value** |
|---|---|
| Device | Surface tablet, Intel HD Graphics 4400 (Haswell), 2160×1440 display |
| OS / shell | Debian testing, Phosh (Wayland, phoc compositor) |
| Visualizer | Debian packages: projectM-pulseaudio 3.1.12 (Qt5), libprojectM 3.1.12. Built from source: libprojectM 4.2 development version, commit `3b068e7`, in `/usr/local` |
| Presets | 13,984 preset files (.milk in any letter case; one ends in .MILk) in 11 collections; 9,795 in Cream of the Crop |
| Audio | PipeWire with the PulseAudio interface; currently visualizes the microphone |

## Features

### F1 — Preset browser

- Grid of preset thumbnails, with the preview clip playing on hover.
- **Touch preview:** touchscreens have no hover, so **pressing and holding** a tile plays its preview. It plays while the finger stays down and stops on release. Releasing after a hold does not open the details.
- **Details:** tapping a tile opens the details pane for that preset (see Details pane below).
- Broken presets are always hidden; there is no option to show them.
- Header
  - App title: the projectM logo (headphones over the M) followed by **Launcher**, at the left. Every screen's header uses the same title.
  - Search fields
    - Allows keyword search matching all words of any order.
    - Applies the search against any existing filtered results.
    - When the field has focus, a filters popup displays below the search text field, containing all filters. This is sized to the width of the search field and height hugs content.
  - Filters panel
    - Displays options for:
      - Show favorites. Tap button to apply. No other filters will apply besides keyword search.
      - Show recents. Tap button to apply. No other filters will apply besides keyword search.
      - Performance level: Any, Light, Medium, Heavy or Extreme, chosen on a slider. Defaults to Any. The levels are the cost tag (F5) at the chosen frame rate.
      - Intensity level: Any, or one of 1 to 5, chosen on a slider. Defaults to Any.
      - Each slider always has one stop chosen, shown by its handle sitting over that stop's name; there's no separate readout above the slider. Any lets every preset through; the other stops show only presets at exactly that level. Tapping or dragging moves the handle.
      - Toggle to exclude flashy presets.
    - Includes a button to Apply, which applies changes and closes the popup.
  - Result order
    - Searches and filters list their results in a new random order each time they change, including the full list when the launcher opens.
    - Favorites lists alphabetically by name.
    - Recents lists from most recently launched to least.
    - The shuffle button randomizes any of these, until the search or filters change again.
  - Sound input toggle
  - Preferences button
- Results
  - Display all results in a grid view. Initial view after loading or changing the search or filters, should include only a maximum of 20 rows of results. If there are more results, include a text link without standard button chrome, centered below the results that states, "Load more". Pressing loads in another set of 20 rows.
  - When showing Favorites or Recents, a link formatted like "Load more" sits below the results (and below "Load more", or the empty-list message, when shown): "Exit favorites list" or "Exit recents list". Pressing it goes back to the search and filters.
  - Tiles are displayed for each preset, containing:
    - Thumbnail image. Long press shows the animation clip.
    - Preset title. This is cropped to available size, showing ellipses before overflow. At very small sizes where only a few characters would display, the title is omitted entirely.
    - Favorite status. This is a heart icon, which can be used to toggle favorite status at any time.
    - Tapping the tile opens the details pane.
  - Details pane
    - Opens as a modal centered over the viewport.
      - In both orientations, it spans the viewport width less 25 px on the left and right (mockup px; about 17 px in the app), and its height hugs the contents.
    - Title shows the preset name. To the right are a heart-shaped favorite toggle and a close x button.
    - A hero banner is displayed, showing the clip animation playing on repeat.
      - In landscape orientation, place the preview on the left, below the title row.
      - In portrait orientation, display across the top of the modal, left to right edge (minus padding).
    - Show all preset details in an informational area, to the right of the clip if landscape, or below if portrait.
      - In landscape orientation, the info cards, screen selector and Start preset button are stacked in a fixed-width column to the right of the clip.
      - Split into cards that represent:
        - System load
          - Title will be "Light", "Moderate", "Heavy" or "Extreme".
            - The performance level as in the filter: the cost tag (F5) at the chosen frame rate, with Medium shown as "Moderate".
          - Provides meter from Light to Heavy.
            - The busier of CPU and GPU as a share of the time each frame has at the chosen frame rate, from 0 to 200%.
          - Lists CPU and GPU demand.
            - Each as a share of the frame time, e.g. "CPU 57% · GPU 29%".
        - Frame rate
          - Title will be "Low", "Medium", or "High".
            - High when the estimated frame rate is at least 1.5 times the chosen frame rate, Medium when it reaches the chosen rate, Low below it.
          - Provides meter from Choppy to Smooth.
            - From 0 to 60 fps, the screen's refresh rate.
          - Lists FPS at resolution.
        - Intensity
          - Title will be "Low", "Moderate", or "High".
            - From the intensity score rounded as in the filter: 1–2 Low, 3 Moderate, 4–5 High.
          - Provides meter from "Mellow to Intense".
            - The score out of 5.
          - Lists color changes and motion changes.
            - Each as low, medium or high compared with the calibration presets (more than half a standard deviation below or above their average), e.g. "Color change low · motion high".
    - Include a "Start preset" button. If an external screen is attached, also include a control that allows start on current screen, remote screen, or both.
      - Starting closes the pane and records the launch for Recents. If the player is already open on the same screen, it switches to the preset (F2).
      - The control appears and disappears as screens are attached and removed. "Both" is shown but disabled until the player can show on two screens at once (F11).
    - Closes with the x button, a tap on the dim around the modal, or Escape.
- Footer
  - At the far left, an icon button that randomizes the results. When pressed, the current results view is reset with a new random order for the given search or filter, Favorites or Recents included. It scrolls to the top and resets to the default number of rows of results.
  - To its right, display the number of presets that match the current search or filter.
  - Provide a control for adjusting the number of columns of results that are displayed.
    - Meter allows movement where left means smaller and right means bigger, so actual column count ranges from more to less from left to right.
      - In portrait, range from 10 to 3 with default of 4.
      - In landscape, range from 16 to 4 with default of 6.
  - If a preset is currently playing, display in the center, the preset name with a button to stop playback.
    - Shown from the moment Start preset succeeds until the player closes, whether by this button, the player's own close button, or the player exiting. Long names end in an ellipsis so the control never crowds the sides.

### F2 — Single-preset launch

- Selecting a preset opens the launcher's player showing only that preset, full screen.
- If the player is already open, it switches to the new preset without restarting.
- The preset stays on screen indefinitely: no timed switching, no shuffle, no beat-triggered cuts, no idle screen at start.
- Touch controls: tapping the visualization shows controls along the top, over a shade that fades from 55% black to clear, so they stay readable on bright frames. They stay up for 10 seconds after the last tap, then fade out over 0.3 s; a tap anywhere else hides them at once.
  - The preset's name at the left, 50 px from the edge (mockup px). A name too long for the row ends in an ellipsis.
  - At the right, 50 px from the edge: the Eco mode leaf, a heart and a close button, 40 px apart, styled like the details pane's.
  - **Eco mode leaf** (**Decided 2026-12-29**): a leaf-shaped button styled like the heart, grey when off and green when on. Tapping it switches the player to the Eco mode performance values (F3), or back, straight away and without restarting the preset; it keeps the controls up a little longer, like the heart. The choice is saved at once and kept for later launches, so the next preset starts in the same mode.
  - The heart marks the preset as a favorite, or unmarks it. The change is saved straight away and shows on the tile, in the details pane, and in the Favorites list. Tapping it keeps the controls up a little longer.
  - The close button stops playback.
  - **Performance footer** (**Decided 2026-12-29**): shown and hidden with the controls, at the bottom left, 50 px from the edges, over a shade that fades up from 55% black to clear. It reads "FPS 24 · CPU 4.8 ms · GPU 32.3 ms": small capitals at 70% opacity for the labels, bold values. The values are averages over the last half second, updated as the controls stay up.
    - CPU and GPU are the time projectM's own frame takes, measured as in the cost profiles (thread CPU time, GPU timestamps), so they compare with the details card. The controls and the render-scale stretch aren't counted.
    - GPU times are read a few frames late, so measuring never waits for the GPU. A value that can't be measured shows "–".

### F3 — Saved settings

- **Presets folder:** the watched folder; every preset in it and its subfolders is inventoried and can be launched. Default: `/usr/share/projectM/presets`.
- **Audio source:** a choice between **System audio** (what's playing on the device) and **Microphone**. Chosen with the switch in the header, not in preferences.
  - **Microphone:** which one, when more than one is connected.
  - **Microphone gain:** a slider that sets how much the microphone's sound is amplified for the visualization.
  - **Level meter:** next to the slider, showing live how loud the sound the microphone is picking up is, with the gain applied, so the user can set the slider while talking or playing music near the device.
  - **Background noise** (**Decided 2026-12-30**): fans and other steady sounds the microphone picks up are taken out before the visualization hears them. The user teaches it with **Learn**, listening to the room for 5 seconds in a quiet moment. Learned and saved per microphone, like the gain. See Background noise in the implementation notes.
- **Preview audio:** the audio clip that drives every preview clip, thumbnail and intensity score (F4, F8). Default: the default track bundled with the app. The user can choose their own clip instead, through a file picker. Changing it makes existing previews out of date (see Preview audio in the implementation notes).
- **Preview size:** width and height of preview clips and thumbnails. Default: 600×400 (3:2). The user can set any size from 50 to 3,600 px per side, including a different aspect ratio, with a live estimate of the inventory's time and disk space. Changing it makes existing previews out of date (see Preview size in the implementation notes).
- **Performance:** FPS, mesh size, render scale (render below screen resolution and scale up; e.g. 0.5 keeps the heaviest tested preset at 30 fps).
- **Eco mode performance** (**Decided 2026-12-29**): a second, independent set of the same three values, which the player uses while Eco mode is on (the leaf in its controls, F2). Defaults: 20 fps, mesh 32×24, render scale 50%. Its render scale can also go down to 25%.
  - The performance levels in the filters (F5) follow the normal frame rate, not Eco mode's.
  - Whether Eco mode is on is saved with the settings, but changed only from the player.
- **Display:** which screen the player uses (F11, later). Chosen next to Start preset in the details pane when an external screen is attached, not in preferences.
- The launcher owns these values and passes them to the player at every launch.
- **Decided 2026-12-19:** settings are saved in the inventory database, so everything the launcher keeps is in one file. Microphone gain is saved per microphone.
- **Cleanup:** shown in preferences only when there are inactive presets (presets no longer found in the presets folder). It lists how many inactive presets there are and how much disk space removing them would free, then removes them after confirmation.

### F4 — Preset inventory (previews and thumbnails)

- Background job that renders a **10-second preview clip** of each preset, driven by the **preview audio** (F3). The clip has no audio track, and the browser plays it silently.
- **Preview audio:** **Decided 2026-12-16:** a default track bundled with the app; the user can pick their own in preferences and during onboarding.
  - **Default:** `default-preview.wav`, the synthetic test track used in early testing: a kick drum every 0.5 s, a stepping bass line, hi-hats and slow tones. 16-bit stereo, 44.1 kHz, 10.0 s. Generated with ffmpeg, so it can be shipped freely; it's included in the repo.
  - **The device owner's choice:** sample-audio.wav ([Google Drive](https://drive.google.com/file/d/1S_NJfTQUoaq45_3UF03OfoVMJCITylvG/view?usp=sharing)), selected in the app like any user clip; not bundled. 16-bit stereo, 48 kHz, exactly 10.0 s. A quieter build-up for the first \~3.5 s, then a loud, beat-driven section with strong hits every 1.5–2 s. Integrated loudness −10.4 LUFS, peaks at 0 dB.
- Clip and thumbnail are rendered at the **preview size** (F3): **600×400** (3:2) by default, or the user's own size.
- Takes one frame (at about 5 s) as the **thumbnail**. With sample-audio.wav this falls in the beat section, so thumbnails show presets reacting to music, not at rest.
- Incremental: only renders presets that are new or have changed since the last scan; resumable after interruption.
- Runs headless, without opening a window, so the machine stays usable.
- **Scope:** every preset in the watched presets folder (all 13,984 with the default folder). Presets added to the folder are picked up automatically. Removed presets are kept but marked inactive, so they come back without re-rendering if they reappear (see implementation notes).

### F5 — Performance profiling

- Measures CPU and GPU time per frame for each preset, at the real display resolution.
- **Decided 2026-12-16:** profiled in the same pass as the preview, so every preset in the browser has its cost from the start. No UI is needed for cost data that is still being built or not yet available, and the cost filter always covers every rendered preset. This is more than half the inventory time (\~3.5 of 6.4 s per preset).
- Stores average and 95th-percentile values, plus an estimated maximum frame rate.
- Derives a **light / medium / heavy / extreme** tag from the estimated maximum frame rate and the chosen FPS. **Decided 2026-12-19:** light reaches the chosen FPS, medium reaches at least two thirds of it, heavy is anything slower. At 30 FPS: light 30 and up, medium 20–30, heavy under 20, which splits the 300-preset test 53% / 34% / 12%. **Decided 2026-12-29:** heavy is split at a third of the chosen FPS: heavy reaches at least that, extreme is slower (at 30 FPS, heavy 10–20 and extreme under 10). Light also needs the average GPU time under 60% of each frame's time (20 ms at 30 FPS); a preset fast enough for light whose GPU is busier, or whose GPU time wasn't measured, is medium. Medium, heavy and extreme go by frame rate alone. **Decided 2026-12-20:** the cutoffs apply to sustained (warm) performance, as after minutes of playing, when the power cap (see Measurements so far) holds the CPU at about 800 MHz. The 201 test presets measured like that split 47% / 38% / 15%. The tag is worked out when shown, not stored, so it follows the FPS setting.

### F6 — Sound reactivity (planned)

- **Purpose:** a filter for how much a preset reacts to sound, and to what. Some react obviously; some ignore the sound entirely.
- **How it's found:** by rendering, not by reading the preset. The renderer gives exactly the same frames for the same input (its clock and randomness are fixed), so rendering a preset with the preview audio and again in silence, and comparing the two frame by frame, isolates what the sound does. Reading the file alone was wrong for 7 of 29 test presets (see Measurements so far).
- **What can be recorded:**
  - **Reactivity score:** how much the picture differs with sound and without. It falls into groups: doesn't react, subtle, clear, strong. Cut-offs are provisional (about 0, 1–15, 15–60 and 60 and up, as the mean difference on a 0–255 scale at 192×128) and to be tuned against the user's judgement.
  - **Still without sound:** the preset doesn't move at all in silence and only comes alive with music.
  - **Shows nothing:** no movement and no reaction at all, a blank render. Could feed broken-preset detection (F9).
  - **Bass or treble:** the immediate response to a single burst of low rumble (below 250 Hz) and of high hiss (8–11 kHz) after silence, measured before the feedback image smears it. Only clear cases are labeled: bass, treble, or both; the rest stay unlabeled. Presets that react through a drawn waveform (F7) can lean towards treble for the wrong reason, since hiss draws a busier line; repeating the bursts with the waves switched off would correct that, at two more passes.
  - **Beat:** whether the picture changes in step with repeated bursts. Some presets clearly do; provisional.
  - **From the preset's code, as supporting facts:** which sound inputs it uses (`bass`, `mid`, `treb`, their averaged `_att` forms, `vol`), and whether it compares an instant level with its average (`bass > bass_att`), the usual way presets fake a beat.
- **projectM's bands:** bass, mids and treble are the first three sixths of the spectrum: about 0–3.7 kHz, 3.7–7.3 kHz and 7.3–11 kHz. "Bass" therefore includes most voices and instruments. Each band is read relative to its own running average, so a preset responds to change in a band, not its absolute level.
- **Not recorded:** the type of movement (spinning, zooming, drifting). **Decided 2026-12-30:** too subjective; a preset measured as steadily spinning didn't read as spinny to the user.
- **Cost:** estimated at about 4 s per preset if built into the renderer (one start-up, short passes, reusing the preview render for the music pass): roughly 15 extra hours for the default folder. To be timed on the warm, power-capped tablet. Could run as a separate step after the previews, filling in later.

### F7 — Waveform shape detection (planned)

- **Whether the sound's waveform is drawn:** measured by rendering the preset again with every wave switched off (the built-in wave's opacity set to 0, also at the end of its per-frame code, and every custom wave disabled) and seeing how much of its reaction to sound disappears. Three outcomes: reacts only through a drawn waveform, partly, or not at all. This is more accurate than the file: a preset can have custom waves that draw shapes ignoring the sound.
- **Shape, from the preset file:**
  - **Built-in wave mode** (`nWaveMode`), in the default folder: 0 circle (3,897 presets), 1 spiral-like scope of left against right (1,049), 2 and 3 blob or scattered scope (3,097), 4 horizontal line (556), 5 exploding scope (1,036), 6 single angled line (1,073), 7 double line, left and right (3,259), 8 rare (16). The descriptions follow MilkDrop's standard modes and haven't been checked by rendering each.
  - **Whether the built-in wave is visible:** its opacity (`fWaveAlpha`) and whether the per-frame code sets it (`wave_a`). Roughly half the presets hide it.
  - **Drawn as dots, or added on top** (`bWaveDots`, `bAdditiveWaves`).
  - **Custom waves:** how many (5,444 presets have at least one), and whether each draws the waveform or the frequency spectrum (`bSpectrum`; 2,550 presets have a spectrum wave). A custom wave's path is computed in its own code, so its shape is recorded only as "custom".

### F8 — Intensity ("chaos") score

- Analyzes each preview clip and scores how calm or overstimulating it is.
- Combines several measures, not only average-color change (see implementation notes).
- Separate **flashing warning** for presets with rapid brightness flashes. Calibrated: 2 or more flashes per second.
- Weights are calibrated against the user's own mellow / medium / intense ratings. Calibrated 2026-12-16: color change plus motion, equally weighted, in three bands (mellow, medium, intense).

### F9 — Broken-preset detection

- Flags presets whose shaders fail to compile on this GPU (they render a simplified fallback), or whose preset code has errors.
- With libprojectM 4, detected through the library's "preset failed" callback and its error messages. Most of version 3's shader failures don't occur with version 4 (see comparison).
- Flags presets that render black or nearly black throughout the clip: the brightest frame averages below 1 on the 0–255 scale. In the 300-preset test, black clips peaked at 0.0 and the darkest real preset at 2.8.
- Broken presets are hidden by default, with a toggle to show them.

### F10 — Onboarding

- Runs on first launch, before the initial inventory starts.
- A single **setup screen** (see Onboarding screens in the implementation notes) with:
  - the **presets folder**, pre-filled with the default, which the user can confirm or change. It is checked live: the folder exists and contains presets; the screen shows how many presets and collections were found.
  - the **preview audio**: the bundled default track, with a play button to hear it, and a button to choose their own clip instead. A chosen clip is checked (it can be read and decoded).
  - the **preview size**: 600×400 pre-filled, editable.
  - a live **estimate** of the inventory's time and disk space, with the free space on the device.
- **Start**, below the estimate, is disabled until the folder has presets, the audio is valid, and the previews fit on the disk. The onboarding screens have no footer.
- The initial inventory starts only after the user confirms.
- The initial inventory must finish before the browser opens. When the last preset is done, the launcher switches to the browser automatically. If the launcher is closed, it reopens on the progress screen and resumes where it stopped. 
- The user may Cancel via a button in the header, which asks for confirmation because the inventory then starts from scratch (see Progress screen).
- The user may skip ahead if any presets have completed. This will stop the current inventory process and let them use all other application functions. If the user does this, and the app is restarted, it should still start up in the inventory process again.
- The progress screen shows overall progress (presets done, expected completion, disk used), the preset **now rendering** with its newest thumbnail and its steps (preview clip, thumbnail, performance profile, intensity score), and a filmstrip of **completed renders** playing their clips, newest first.
- During the inventory, a progress meter is displayed, which shows current progress and the expected ETA. This is displayed as a specific date and time, up to the minute in granularity (not to the second). The date should be formatted similar to "Thursday at 7:11am" if more than 2 days away. If tomorrow, state "Tomorrow at 7:11am". If same day, then "7:11am".

### F11 — Display selection (planned, later)

- First version: single screen; the visualization plays within the app.
- Later: a choice of main screen, second screen, or both, next to Start preset in the details pane when an external screen is attached.
- **Second screen:** the visualization goes fullscreen on the external display while the launcher stays on the tablet, where the touchscreen is.
- **Both:** rendered once and mirrored to the other display, not rendered twice.
- If the chosen display is disconnected, playback falls back to the main screen.

## Implementation notes

### GUI toolkit and language

**Decided 2026-12-15:** GTK4 with libadwaita, written in Rust using gtk-rs (the `gtk4` and `libadwaita` crates).

- Matches the Phosh desktop, and libadwaita's adaptive widgets suit a tablet used in landscape, portrait, touch-only or with the Type Cover.
- **Reach:** the tablet is mounted so the top of the screen is easier to reach than the bottom. Put controls in the header bar or near the top of each view and dialog, in both orientations. Avoid bottom bars and bottom sheets.
- Preset browser: a custom grid widget, since the **Load more** link has to sit below the results. Results show 20 rows at a time, and thumbnails are loaded only for tiles near the view and released far from it, which matters with about 14,000 presets.
- Preview clips: decoded by an ffmpeg child process into textures, in the browser and the progress screen's filmstrip. `GtkMediaFile` isn't used: with GTK 4.24, releasing one breaks the window's OpenGL context so that it stops redrawing.
- **Preferences:** a full screen, not a dialog, in sections: Preset library (presets folder, inactive presets), Preview rendering (preview audio, preview size), Audio input (microphone, microphone gain with level meter, background noise), Performance (frame rate, mesh size, render scale) and Eco mode performance (the same three, for Eco mode). The audio source stays in the browser header and the display choice next to Start preset, so neither is repeated here.
  - **Built** 2026-12-29 as a page of the browser screen: it takes the place of the results and the footer, and the header stays, so the search and filters work as before.
  - **Values:** preview size 50–3,600 px per side (as in onboarding, with Reset), frame rate 10–60 fps, mesh 8–256 per side, render scale 50%, 75% or 100%, and for Eco mode also 25% (a saved value between those is kept until another is chosen). An invalid value is marked and turns Save off, as do a folder without presets, a preview audio still being checked, and previews that wouldn't fit on the drive.
  - **Inactive presets** are removed straight away after their own confirmation, not on Save.
  - **Changes that need the inventory:** the presets folder, the preview audio and the preview size. Save first asks "Rebuild previews?", with the time and space it takes (Keep editing / Save and rebuild). Continuing saves, starts an inventory run and opens the progress screen, as at the end of onboarding. Other changes are saved and the browser comes back; a new frame rate updates the performance levels, and a new gain or background noise reaches an open player.
  - **Mesh size and profiles:** **Decided 2026-12-29:** a new mesh size doesn't measure the performance profiles again, though they were measured with the old one. Saving it never starts an inventory.
- **Preferences header:** the standard header (logo and app name, then the search field), with **Cancel** and **Save** on the right in place of the sound input switch and preferences button. No footer, following the reach rule above. Nothing takes effect until Save. Cancel goes back to the browser without saving and without asking. The search field works as it does in the browser; searching or filtering from it counts as Cancel and goes back to the browser's results.
- **Cleanup in preferences:** an "Inactive presets" row in the Preset library section, visible only when there are inactive presets. It shows e.g. "312 inactive presets · 128 MB" and a **Remove** button. A confirmation dialog follows (floating, buttons at the top). Removing deletes their clips, thumbnails and database records.
- The disk-space figure is the total size of the inactive presets' clip and thumbnail files only; the space saved in the database is not counted.
- **Preview playback triggers:**
  - Mouse: `GtkEventControllerMotion` on each tile; start on enter, stop on leave.
  - Touch: `GtkGestureLongPress` on each tile with `touch-only` set, so a mouse still uses hover. Start playback on `pressed`; stop on the gesture's `end` or `cancelled`. Claim the touch sequence on `pressed`, so lifting the finger isn't also treated as a tap that opens the details.
  - Moving the finger before the hold delay cancels the long press, so swiping still scrolls the grid normally.
  - Long press is GTK's usual touch stand-in for right-click. Since it plays previews here, per-preset actions go through the details view, opened by tapping the tile.
- **Tile tap:** a `GtkGestureClick` on the tile opens the details view. The tile's favorite heart claims its own presses, so tapping it toggles the favorite without opening the details.
- **Details view:** a modal over the browser, which is dimmed evenly by 80% black (the filters popup keeps its gradient dim) (see Details pane). It never appears as a bottom sheet. The favorite heart and close button are in its title row.
- **Favorite toggle:** a heart-shaped `GtkToggleButton`, on each tile and in the details view. Saved to the database as soon as it's tapped; no separate save step. Both stay in step when either one changes.
- **History data:** the launcher sets the preset's last-launched time in the database on every launch. The **Recents** list is that list sorted newest first, limited to the 50 most recent. Each preset appears once, at its latest launch.
- **Favorites list:** un-favoriting a preset while the Favorites list is shown removes it from the results.
  - Only one preview plays at a time, to keep video decoding light on this GPU.
- Playback runs in a separate player process started by the launcher, like the background renderer (see Player).
- Installed on the device: GTK 4.24 and libadwaita 1.10; Rust 1.99 and Cargo (Debian packages) plus libclang for binding generation. Not yet installed: the GTK4 / libadwaita development packages. libprojectM 4 is built (see Target environment).
- **Code layout:** one Cargo workspace with three programs (launcher, player, renderer) and a shared library crate that wraps libprojectM 4 and holds the common settings and preset-loading code. A second library crate, `projectm-inventory`, holds the launcher's database (see Output formats and storage). Player and renderer stay separate processes for crash isolation.
- Suggested crates: `rusqlite` for the inventory database; `sdl2` for the player's window; `libpulse-simple-binding` for live audio; `khronos-egl` for offscreen rendering; `glow` for OpenGL calls such as timestamp queries. libprojectM 4 bindings: use an existing bindings crate if it matches the built version, otherwise generate them with `bindgen`. ffmpeg runs as a child process, not linked in.

### projectM-pulseaudio has no command-line options

Background only: since the own player was chosen (2026-12-16), the launcher no longer drives projectM-pulseaudio. Kept for reference.

- The app has no options of its own, only Qt's generic ones such as `-platform` and `-qwindowgeometry`. A launcher must control it through its **config files** and environment variables. Sending keyboard shortcuts after launch did not work in testing (see Launch sequence).
- Config files:
  - `~/.projectM/config.inp` — FPS, mesh X/Y, texture size, preset duration, shuffle, hard-cut sensitivity, window size.
  - `~/.config/projectM/qprojectM.conf` — `FullscreenOnStartup`, `MenuOnStartup`, `MouseHideOnTimeout`, `PlaylistFile` (a preset folder or a .ppl playlist).
  - `~/.config/projectM/qprojectM-pulseaudio.conf` — `pulseAudioDeviceName`, `tryFirstAvailablePlaybackMonitor`.
- **projectM rewrites these files from memory when it exits.** The launcher must close projectM and wait for it to exit before writing them, or its changes are lost.
- `config.inp` on the current machine has leftover duplicate lines. The launcher should write the file fresh each time, not patch it.

### Playback approach

**Decided 2026-12-16:** option 2, the launcher's own player.

**projectM-pulseaudio can't show exactly one preset**: it starts on its idle screen and reloads the preset every 60 s (see One-preset launch test).

| **Option** | **Result** | **Cost** |
|---|---|---|
| Option 1: keep driving projectM-pulseaudio | About a minute of idle screen at launch, then the preset restarts every minute | No extra program |
| **Option 2: launcher's own player (chosen)** | Loads one preset directly and locks it: no idle screen, no timer, no reloads; fast start; can choose a display (F11) | New program: the existing background renderer plus a window and live audio input (e.g. SDL2). Pause and screen-awake helpers updated to recognize it. projectM-pulseaudio's extras (preset editor, playlist panel) not available |
| Option 3: libprojectM 4 and its SDL player, built from source | May support a fixed preset; not chosen as a player, but the launcher's own player uses libprojectM 4 (see libprojectM version) | Not packaged in Debian; built and updated by hand |

- First version: single screen, with the visualization playing within the app itself.
- The projectM config-file notes above and the projectM-pulseaudio launch sequence below apply only to option 1 and are kept for reference.

### libprojectM version

**Decided 2026-12-16:** the player and the headless renderer use libprojectM 4, built from source.

- Not packaged in Debian (Debian ships 3.1.12), so it is built and updated by hand. Install it under `/usr/local` or bundle it with the launcher, so it doesn't conflict with the packaged version 3 that projectM-pulseaudio uses.
- **C interface:** Rust calls it directly. **Decided 2026-12-16:** the player and renderer are written in Rust, like the launcher.
- **Fixed preset by design:** the core library has no playlist; preset switching lives in a separate playlist library. The player loads one preset file and never uses the playlist, so nothing can switch it. Hard cuts and the preset lock are also set through the API.
- **Which release:** **Decided 2026-12-16:** the 4.2 development version, pinned to a tested commit (`3b068e7`, 2026-12-15). Move to the 4.2 release once it ships, after re-running the comparison. 4.1.8 (latest release) draws shape-heavy presets far too slowly on this GPU and lacks the frame-time function (see comparison).
- **Updating the pin:** only move to a newer commit after re-rendering the 7 test presets and checking cost and look, since the development version changes often.
- **Frame time:** `projectm_set_frame_time` exists in 4.2 only. It doesn't make output repeatable on its own (see Headless renderer).
- **Rendering differs from version 3 on every tested preset.** Version 4 fixes real version 3 bugs but has its own glitches. Details in **libprojectM 3 vs 4 comparison**.
- Older measurements (Measurements so far) were made with version 3.

### Player (F2)

**Prototype built 2026-12-16:** `projectm-player`, in Rust on libprojectM 4.2. In the ProjectM repo (`player/`), sharing the `projectm` crate with the renderer.

- **Child process of the launcher,** so a preset that crashes it can't take down the launcher.
- **Exactly one preset:** loads the chosen preset directly, with the preset lock on, hard cuts off and no timed switching. No idle screen, no preset-folder scan.
- **Window:** SDL2, OpenGL 3.3, full screen and HiDPI, Wayland app ID `projectm-player`. Debian's SDL2 is the compatibility layer on top of SDL3, which picks X11 (XWayland) by default; the player asks for Wayland first. Under XWayland it rendered at half resolution and only about 1 fps. SDL can also open full screen on a chosen display (`--display`), which F11 needs.
- Not embedded in the launcher's own window: that would mean loading libprojectM inside the launcher and losing crash isolation.
- **Live audio:** captures from the chosen PulseAudio source (`--source`; a microphone or a sink's `.monitor`; default source if omitted) on its own thread, through the simple libpulse API. Microphone gain: `--gain <dB>` at start and a `gain <dB>` command while running, applied to the samples before projectM (see Audio source and microphone gain). Background noise: `--noise <hex>` at start and a `noise <hex>|off` command while running, taken out of the samples before the gain (see Background noise). It requests 512-frame (\~12 ms) chunks itself, so the PipeWire latency rule that projectM-pulseaudio needed isn't required.
- Runs on the real clock; the virtual clock is only for the renderer.
- **Settings at start, as arguments:** preset, audio source, FPS, mesh size, render scale, the Eco mode values (`--eco-fps`, `--eco-mesh`, `--eco-scale`) and whether it starts in Eco mode (`--eco`), display, UI scale. No config files.
- **Eco mode** switches frame rate, mesh size and render scale while the preset runs: projectM takes a new frame rate and mesh size, and the offscreen buffer is remade for the new render scale. Changes to either set saved in preferences reach the player at its next start, like the other performance values.
- **Render scale** (`--scale`): renders below screen resolution into an offscreen buffer and scales it up, as a performance setting (F3).
- **Commands on standard input:** `load <path>` switches preset without restarting; `title <name>` and `favorite on|off` set what the controls show; `gain <dB>` sets the microphone gain; `noise <hex>|off` sets or stops the background noise taken out; `quit` closes. A failed `load` keeps the previous preset; if the initial preset fails, the player closes (exit code 3).
- **Events on standard output** (JSON, one per line) for the launcher: started (with whether background noise is taken out), first\_frame, preset\_loaded / preset\_failed, stats every 5 s (fps, frame interval, CPU and GPU time per frame, audio level, switch requests), paused / resumed, inhibit, window, tap, favorite and eco (the heart or leaf tapped, with whether it's now on), performance (the values in use after Eco mode changes), closed (with the reason).
- **Controls:** drawn by the player over projectM's frame, as described in F2 (per the Reach rule). Esc or Q closes the player when a keyboard is attached.
- **UI scale:** SDL reports the window size in pixels here, so the HiDPI factor can't be derived from it. The player estimates it from the display's DPI (192 DPI → 2×); the launcher should pass its exact GTK scale factor (`--ui-scale`).
- **Pause and screen-awake handled by the player itself** (replacing the projectM-pulseaudio helpers, which don't match the player): it stops rendering while its window is hidden or unfocused (unless a second display is connected) and holds the GNOME session idle inhibitor only while rendering on AC power. SDL's own screensaver blocking is turned off.

**Prototype test results (2026-12-16, on AC power):**

| **Check** | **Result** |
|---|---|
| Start to first frame | **0.25–0.8 s** (projectM-pulseaudio: \~7 s, then a 60 s idle screen) |
| Preset held | **Yes.** 136 s with a beat track: loaded once, no switch requests, no reloads (projectM-pulseaudio reloaded at 60 s and 120 s) |
| Switching preset (`load`) | 3–18 ms, no restart, no window flash |
| Frame rate, 2160×1440 | Steady 30 fps on presets #3, #4, #7; heaviest (#2) 26.8 fps, or 30 fps at render scale 0.5 |
| CPU | \~8% of one core playing (preset #3); 1% paused (audio thread only) |
| Pause / resume | Losing focus paused rendering and released the idle inhibitor; regaining focus resumed and re-acquired it |
| Screen awake on AC | Inhibitor listed by the session manager: "projectm-player: Playing a visualization on AC power (idle)" |
| Audio | Level from a known test signal matched the file (RMS 0.234–0.250 vs 0.247); \~44,100 samples/s |
| Close button | Tap shows the bar; tap on the close button closes the player (simulated pointer) |

- **Still to test by hand:** real touch (one of two rapid simulated clicks was lost), behavior on battery (inhibitor should stay off), the app overview and screen lock, and a second display.
- **Microphone level:** the built-in microphone's input is hot: the measured level was RMS 1.5–1.8, beyond full scale, probably from the 90% input gain set for projectM-pulseaudio. Presets may react more strongly than intended. Addressed by the microphone gain slider and level meter in preferences (F3).
- Screenshots: `grim` hung while the player was full screen (likely direct scanout), so visual checks need a person or an in-app capture.

### projectM-pulseaudio launch sequence (option 1, not used)

1. Close any running projectM and wait for exit.
2. Create a temporary folder containing only a symbolic link to the chosen preset. Tested: projectM follows the link.
3. Write `PlaylistFile` = that folder, `Shuffle Enabled = 0`, `Hard Cuts Enabled = 0`, a very large `Preset Duration`, high `Hard Cut Sensitivity`, plus the saved audio, performance and display settings.
4. Start projectM from its install path, inside the user's desktop session so it gets the session's Qt and Wayland settings (e.g. `QT_QPA_PLATFORM=wayland`). The launcher runs in the session, so starting projectM as a child process is enough. Started without them, projectM did not start properly in testing.
5. Show a "Starting projectM…" state until its window appears, about 7 s on this device.

- Applies to option 1 only. Even with these settings, projectM-pulseaudio starts on its idle screen and reloads the preset every 60 s (see test results).
- Manual shortcuts (Ctrl-N/P, playlist panel) can still change presets; this can't be disabled through config.
- Existing helper services must keep working, since the app and window name stay the same: one pauses projectM when its window is hidden, another keeps the screen awake while it runs on AC power.
- The pause helper was updated on 2026-12-15 for the launcher: it no longer freezes projectM during startup (before its window exists, the window can't be focused), and it recognizes projectM by program name, so a custom install path still works.
- Don't rely on sending keyboard shortcuts to projectM: simulated key presses (Ctrl-B via `wtype`) had no effect on its window in testing. Use config settings such as `FullscreenOnStartup` instead.

### Audio source and microphone gain (F3)

- **System audio** captures the monitor of the default output (what's playing), following the output if it changes (e.g. headphones plugged in). **Microphone** captures the default input. If more than one microphone is connected (e.g. a USB microphone), a dropdown in preferences picks which one: **Default input** or one of the microphones PipeWire lists (`pw-dump`). One that was chosen but isn't connected is listed as not connected.
- The choice is the System / Mic switch in the browser header. Preferences has only the microphone rows, shown whichever source is chosen.
- **Gain slider:** a `GtkScale` from −20 dB to +20 dB, default 0 dB, saved with the rest of preferences on Save. The gain is applied by the player to the captured samples before they reach projectM, not by changing the system's microphone volume, so other apps (calls, recordings) aren't affected.
- **Level meter:** below the slider, updated about 20 times a second while the preferences screen is open. The launcher opens its own short-lived capture of the selected microphone for this (same libpulse capture as the player), applies the slider's gain, and shows the peak level. Marked zones: too quiet (below about −30 dB), good, and clipping (at or above full scale), so the right setting is obvious without numbers. The capture stops when the preferences screen closes.
- Passed to the player at launch with the source (`--gain`), and also applied live on Save if the player is already running (a `gain <dB>` command on its standard input).
- Gain is per microphone, so switching between the built-in and a USB microphone keeps each one's setting.
- System audio has no gain slider: its level follows what's playing and the device's volume.
- **Default for this device:** the built-in microphone currently runs hot (see Player test results), so its gain likely needs to start below 0 dB; the meter makes this easy to set during onboarding or later in preferences.

### Background noise (F3)

- **Why it's needed:** projectM measures bass, mid and treble against their own long-term average, not against silence. Steady noise such as a fan therefore doesn't read as quiet: its small random wobbles make presets twitch as if music were faint. True silence reads as calm (projectM treats a near-zero average as neutral), so the aim is to turn noise-only moments into silence, not just make them quieter.
- **Learn:** a row in the Audio input card of preferences, below the gain. Learn listens to the selected microphone for 5 seconds (the button reads Listening and the text counts down: "Listening… keep the room quiet, with no music playing."). Save is unavailable meanwhile. The help text then ends "Learned today at 9:41pm." (or yesterday, a date). Learned noise is saved on Save, like the gain, and Cancel drops it.
  - If something stood out from the steady noise for more than 10% of the 5 seconds (music, talking, a door), nothing is kept: "Other sounds were heard, such as music or talking. Try again in a quiet moment." Measured: quiet room 0.2%, room with a few sounds 11%, music 33%. Loudness alone can't decide this: this tablet's microphone hears its quiet room above full scale.
  - The level meter takes the learned noise out too, so the user sees what the visualization will hear.
  - **Forget** sits left of Learn while the selected microphone has noise learned, in the destructive style of Remove…. It clears the learned noise and the help text loses its "Learned …" ending; the row is deleted from storage on Save, and Cancel brings the noise back. No confirmation is asked, since learning again takes 5 seconds. Forget is unavailable while listening. Learn and Forget are each 100 px wide, so Listening fits with room on both sides. The listening, not-quiet and nothing-learned states are drawn beside the Preferences board in Figma.
- **How it's taken out** (`crates/noise`, used by the player and the launcher's meter):
  - **Spectral subtraction:** the noise is each of 513 frequency bins' average magnitude (1,024-sample frames, 50% overlap, sine window). Each bin keeps `max(1 − 1.5 × noise / level, 3%)` of itself, smoothed so gains rise at once and fall gradually. Delay: 512 samples (\~12 ms at 44.1 kHz).
  - **Gate:** the output is fully silent unless the sound stands out from the noise: more than 8% of the bins above 86 Hz over 3× their noise, or any one bin over 10× (a single clear note), for two frames in a row. It stays open 0.25 s after. Judged bin by bin, not on the total level, because this tablet's microphone hears strong rumble and drift below 50 Hz that music hardly changes; a total-level gate stayed shut through music.
  - **Following the noise:** the learned noise is only the starting point. The tablet's own fan speeds up while a preset plays: measured through the microphone, everything above 1 kHz rose 10–25 dB over about 25 s and kept shifting after. So each bin's noise is the larger of the average heard while nothing stands out (\~0.4 s) and 1.5× the lowest its smoothed level has been over the last \~2 s (so it can rise past what stands out; music seldom holds every bin up that long). Frames far quieter than the learned noise (a microphone starting or glitching) are left out.
- **Stored** per microphone in `microphone_noise` (source, profile as 513 little-endian 32-bit floats, learned at), and passed to the player as hex (`--noise`, or a `noise` command for an open player after Save). System audio never uses it.
- **Tested with the real microphone** (2026-12-30), noise learned at idle, player running a preset:
  - Without noise removal projectM got the room's noise all the time (level 1.1–1.5). With it: silence once the fan had settled (from about 24 s); while the fan was speeding up, noise still came through about half the time.
  - The default track played through the speakers while the fan was at full speed, only 2–5 dB above it, came through, and silence returned when it ended.
  - The player's frame time was unchanged; the reducer runs on the audio thread.
  - Synthetic tests: noise alone becomes silence; a tone over noise keeps 85–110% of its level; quieter music under strong low rumble still comes through; sounds during learning are noticed.

### Preview audio (F3, F4, F10)

- **Bundled default:** `assets/audio/default-preview.wav` in the repo, installed with the app (e.g. under `/usr/share/projectm-launcher/`). Always available, so the inventory can start even if the user skips choosing a clip.
- **Choosing a clip:** a button that opens the standard GTK file picker, filtered to audio files (WAV, FLAC, MP3, Ogg and similar), next to the clip's name and a play button (played with `ffplay`) to hear it. Same pattern as choosing the presets folder.
- **Stored as a copy:** the launcher converts the chosen file with ffmpeg to a WAV in the app's data folder, since the renderer reads WAV only. Moving or deleting the original then doesn't affect the inventory.
- **Length:** previews use the first 10 s. A shorter clip is looped to 10 s. The app shows this when the clip is chosen.
- **Changing the audio later:** every preview clip, thumbnail and intensity score depends on it, so all become out of date. The launcher asks before re-rendering, with the time and disk estimate (see Preview size; about 14 hours for the default folder at 600×400, since cost profiles are kept), then opens the progress screen for the run (see Preferences). Old previews stay in the browser until each one is replaced. Keeping the default track avoids this entirely.
- The database records which audio (by content hash) each preset's preview was rendered with, so out-of-date previews are found after an interruption or restart.

### Preview size (F3, F4, F10)

- **Decided 2026-12-17:** previews default to 600×400 (3:2), and the user can set their own width and height, including a different aspect ratio, during onboarding and in preferences.
- **One size for both outputs:** the clip and the thumbnail come from the same render, so they always share the size and aspect ratio.
- **Browser grid:** cells take the preview's aspect ratio, so thumbnails and clips fill them without cropping or bars.
- **Controls:** width and height fields, each **50 to 3,600 px**, with a **Reset to default** button. Odd values are rounded up to the next even number, since H.264 needs even sizes; the field shows the rounded value.
- **Estimate shown live** under the fields, updated as the values change, for the presets currently in the folder: rough total time for the inventory and the disk space for all clips and thumbnails. Time includes the full-resolution performance profile (F5), which doesn't depend on the preview size.
  - **How it's estimated:** the launcher ships a table of measured time and size per preset at several pixel counts (below) and interpolates between them by pixel count. Once an inventory is running, the remaining time is recalculated from the presets rendered so far.
- **Not enough disk space blocks continuing:** if the estimated disk space, plus a 10% margin and 1 GB kept free, exceeds the free space where previews are stored, **Start** (onboarding) or **Save** (preferences) is disabled, and the estimate shows how much more space is needed. When re-rendering, the space used by the current previews counts as available, since each is replaced as its new one is written.
- **Running out during an inventory:** if free space drops below 1 GB anyway (other files grew), the inventory pauses and shows why: on the progress screen during onboarding, otherwise in the browser. It resumes by itself once space is freed.
- **Changing the size later** makes every preview out of date, like changing the preview audio: the launcher asks before re-rendering ("Rebuild previews?", with the new estimate), then opens the progress screen for the run (see Preferences). Old previews stay in the browser until each one is replaced. Intensity scores are recomputed from the new clips. Cost profiles are kept, since they don't depend on the preview size or audio, so the estimate for a re-render leaves out the profile time.
- **Measured on this device** (20 presets from the inventory test at the three smaller sizes, 10 at the next two, one 2-second clip at 3,600×3,600, scaled up from the 1,920×1,280 results; on battery), with totals for the default folder's 13,983 presets:

| **Size** | **Preview time per preset** | **Clip + thumbnail** | **Previews, all presets** | **Disk, all presets** |
|---|---|---|---|---|
| 320×180 (before) | 2.2 s | \~350 KB | \~9 h | \~5 GB |
| 600×400 (**default**) | 3.6 s | \~970 KB | \~14 h | \~14 GB |
| 1,200×800 | 9.0 s | \~2.9 MB | \~35 h | \~40 GB |
| 1,920×1,280 | 30 s | \~6.8 MB | \~5 days | \~95 GB |
| 3,600×3,600 (maximum) | \~3.5 min | \~11 MB | \~1 month | \~160 GB |

- The performance profile adds about 3.5 s per preset (\~14 h for all), so the default inventory takes about **28 h** in total.
- Time grows faster than pixel count at large sizes (encoding and memory bandwidth), so the table, not a single per-pixel rate, drives the estimate.
- **Decided 2026-12-17:** the maximum is 3,600 px per side. Far more than previews need, but it leaves headroom for much faster machines and lets the user see how size affects time and storage at the extreme. A 5,000×5,000 test clip didn't play back properly, likely because most hardware video decoders stop at 4,096 px.
- **Large sizes look thinner, not sharper:** presets draw their lines and dots a fixed number of pixels wide, so at 1,920 px and up lines get thinner relative to the frame and the image looks dimmer when shown at grid size.

### Onboarding screens (F10)

Two screens, mocked up in the design file as **Onboarding** (setup) and **Onboarding - Progress**.

**Setup screen**

- One screen with three cards, **Presets folder**, **Previews** (preview audio and preview size) and **Estimate**, followed by a large **Start** button centered below the Estimate card. No footer or action bar. Everything is checked and estimated live as the user changes it, so there are no separate steps.
- **Presets folder card:** the path, **Change…** (GTK folder picker), a badge with the number of presets found, and the number of **collections** (top-level subfolders that contain presets; 11 in the default folder). The count runs in the background when the folder changes and updates the estimate when done. A folder that doesn't exist, can't be read, or has no presets shows an error in place of the badge.
- **Previews card:** preview audio (play / stop button, clip name, **Choose file…**; see Preview audio) and preview size (width, height, **Reset**; see Preview size).
- **Estimate card:**
  - **Inventory time**, with the expected finish shown in the same format as the progress screen (e.g. "Done tomorrow at 1:05pm").
  - **Disk space** for all clips and thumbnails.
  - **Free space** on the drive where previews are stored, read with GIO (`filesystem::free`), and a bar showing the share the previews would use.
  - Recomputed whenever the folder, preview size or preview audio changes.
- **Start is enabled only when** the folder has at least one preset, the preview audio could be read and decoded, both sizes are valid, and the previews fit on the disk (see Preview size). Otherwise the card with the problem says why.
- **On Start:** the settings are saved, the inventory queue is built, and the progress screen opens. Onboarding is marked as started, so a restart goes straight to the progress screen.
- **Where previews are stored:** the app's data folder (`~/.local/share/projectm-launcher/previews`), not a cache folder, since the system may clear caches and the previews take about a day to rebuild.

**Progress screen**

- **Progress card:** presets done out of the total, percent, average seconds per preset, **expected completion** (format in F10) with the time left, disk used so far out of the estimate, a progress bar, and the start time. The total updates if presets are added to the folder during the run.
- **Expected completion:** time left = presets left × the average time of the last 50 presets, so heat and power limits are picked up. Measured times are used as soon as 5 presets are done; before that, the Preview size table is. Updated after every preset; the displayed time changes at most once a minute.
- **Disk used:** the total size of clips and thumbnails written in this run; the estimate it is compared with is recalculated from the average file size so far.
- **Now rendering card:** the heading has no subtext; just after the title, on its line, a counter shows the seconds the current preset has taken so far ("1s", "2s", …), and stops when it is done. Below: preset name and file, the newest thumbnail, and the preset's steps, each with a status (done, running, to do). Steps have no notes, except the performance profile, which shows the resolution it is measured at once it starts: "(at 2160 × 1440)". If a step fails, the reason shows on hovering over its name.
  - **Thumbnail changes:** when work on a preset starts, the previous thumbnail blurs slowly, over about 5 s. When the new one is ready it fades in over the old one in about 0.6 s, while the blur clears.

  1. **Thumbnail:** the frame at 5 s of the preview run. The renderer writes it as soon as it reaches that frame and says so on stdout, so it is shown while the clip is still rendering.
  2. **Preview clip:** the same renderer run, at the preview size.
  3. **Performance profile:** a second renderer run at the display resolution (F5).
  4. **Intensity score:** computed by the launcher from the clip (F8).
The launcher runs the steps itself, so it knows which one is active without extra output from the renderer.
- **Completed renders card:** a horizontal filmstrip of finished presets, newest first, each tile playing its preview clip (muted, looping) with the preset name below. It **moves continuously** to the right: finished presets wait out of view and come in at the start as the strip moves on, so the newest is shown some seconds after it finishes, never with a jump. The speed is the distance still to go divided by about 16 s, and it changes gradually (over about 8 s), so it follows the pace of the inventory without visible speed changes; it slows to a stop when nothing is left to show. A tile that has moved off the right edge is **dropped** from the strip. The strip **can't be scrolled** by hand. Tiles slide in and out at the card's edges, and each clip is already playing when its tile appears.
  - **Only the visible tiles play** (3–4 at a time); the next tile's clip starts just before it comes into view. This is an exception to the browser's one-clip-at-a-time rule.
  - **To test:** whether playing 3–4 clips while the performance profile runs skews its CPU and GPU readings. If results differ by more than about 5% from a run with the screen hidden, the filmstrip pauses its clips during each profile step, or only the newest tile plays.
- **Order:** presets are rendered in order of their path relative to the presets folder, so collections finish one after another.
- **Failed presets** (load failure, crash, or timeout) count as done, are recorded as broken (F9), and still appear in the filmstrip. Filmstrip tiles have no tags or other overlays, so their status isn't shown there.
- **Timeout:** a renderer run that takes more than 10 times the expected time for its size (at least 60 s) is stopped and the preset recorded as broken, so one bad preset can't stall the run.
- **Paused states:** the progress card shows **Paused** with the reason, and the expected completion is hidden until it resumes:
  - free space below 1 GB (see Preview size);
- **Power and sleep:** while the inventory runs, the launcher holds a GNOME session inhibitor for **suspend** ("Building previews"), not for idle, so the screen can still turn off. Rendering is headless and doesn't need the screen. While the window isn't visible or the screen is off, filmstrip playback stops.
  - **Decided 2026-12-19:** the inventory doesn't pause on battery; whether to run it unplugged is up to the user. Profiling on battery reads 12–70% slower (see Measurements), so each profile records the power source it was measured on (AC or battery), which leaves the option of re-profiling those presets later.
- **When the last preset is done,** the launcher switches to the browser automatically. Onboarding is then marked complete.
- **Restart during the inventory:** the launcher reopens on the progress screen. Counters, disk used and the start time come from the database; the run continues with the next preset not yet done.
- There is no way to leave the progress screen for the browser or preferences until the run is done, other than Skip ahead.
- **Rebuilding after a change in preferences** uses the same screen, with the eyebrow "REBUILDING PREVIEWS" and no Cancel: canceling would delete the new previews and leave those presets without any. It ends by finishing or skipping ahead, and a skipped run resumes at the next start as usual.
- **Cancel:** **Decided 2026-12-19:** a **Cancel** button on the right of the header, and it always asks for confirmation. Canceling throws the run away, so the next Start begins the inventory from scratch.
  - Confirmation dialog: "Cancel building previews?" / "The 1,284 previews made so far will be deleted. When you start again, the inventory begins from scratch." Buttons: **Keep building** (default) and **Cancel and delete** (destructive style).
  - On confirm: the current render is stopped, the run's clips, thumbnails, profiles and intensity scores are deleted along with its database records, onboarding is reset to not started, and the launcher returns to the setup screen with the previous choices (folder, track, preview size) filled in.
  - Closing the launcher is not a cancel: it still resumes on the next start.

### Presets folder, folder watching and onboarding (F3, F4, F10)

- The **presets folder** is the only location setting. It drives the inventory, the browser and launching. The background renderer and the player both use the libprojectM library directly, so no projectM program path is needed.
- **Choosing the folder:** a button that opens the standard GTK file picker, next to the path shown as text. Typing a path is possible but not required, since the device is often used without a keyboard.
- **Watching the folder:**
  - On every app start, rescan the folder and compare each preset with the database. About 14,000 file checks; quick.
  - While the app runs, watch each folder with `GFileMonitor`. It doesn't cover subfolders, so each subfolder gets its own monitor.
  - New or changed presets are queued for rendering.
- **Removed presets are kept, marked inactive:**
  - When a preset disappears from the folder, its database record, clip and thumbnail are kept; the record is only flagged **inactive**.
  - Inactive presets are hidden from the results, including Recents, since they can't be launched. Their favorite flag and history are kept.
  - If the preset appears again, it is re-enabled as it was, with no re-rendering, unless its contents changed.
  - Main purpose: if the user moves the presets folder and hasn't yet updated the location in the launcher, every preset goes inactive. Updating the location brings them all back without re-rendering thousands of clips.
- **Matching presets:** a preset is identified by its path **relative to the presets folder** (e.g. `presets_cream_of_the_crop/name.milk`), not its full path, so moving the whole folder still matches. Whether it changed is decided by a hash of the file's contents, not its modification time, because moving or copying a folder to another drive can reset modification times and would otherwise trigger a full re-render.
- **Presets folder missing:** if the configured folder doesn't exist at all, show a banner at the top of the browser ("Presets folder not found") with a button to choose a new location, instead of just showing an empty grid.
- **Changing the presets folder later** is confirmed like a new preview size, then the progress screen shows the run: the new folder is scanned and its presets without previews are rendered.
- **Onboarding estimate:** see Preview size. At the default 600×400, about 7.1 s and 0.97 MB per preset including the full-resolution profile: roughly 28 hours and 14 GB for the default folder. (The 300-preset test at 320×180 gave 6.4 s and 0.36 MB: 25 hours and 5 GB.)
- If the inventory is interrupted, the next start resumes where it stopped instead of repeating onboarding.

### Display selection (F11, planned)

- Wayland apps can't position their windows, but they can ask the compositor to make a window fullscreen on a specific display. Phosh's compositor honors this: the external-display mirroring already set up on this device uses it (`wl-mirror --fullscreen-output`).
- Possible because of the launcher's own player: projectM-pulseaudio (Qt5) has no setting to choose a display.
- **Both:** render once, fullscreen on one display, and mirror it to the other with `wl-mirror` (already installed). Rendering twice would roughly halve the frame rate; this GPU already needs 11–40 ms per frame at the tablet's resolution.
- **Conflict to resolve:** a watcher on this device mirrors the tablet screen to every external display automatically. In second-screen mode the launcher must stop that mirroring for that display while it plays; simplest is for the launcher to take over the watcher's job.
- Profile preset cost (F5) at the resolution of the display actually used; a 4K display costs far more than the tablet panel.
- The pause helper already leaves the visualization running when more than one display is connected.
- Not yet tested: no external display was connected during exploration.

### Headless renderer (F4, F5)

**Built 2026-12-16:** `projectm-renderer`, in Rust on libprojectM 4.2. Source in the ProjectM Cargo workspace on the device (`~/src/projectm`).

- **Workspace:** `projectm-sys` (bindings generated from the installed headers), `projectm` (shared wrapper: one-preset configuration, preset events, library log capture; the player will reuse it), `renderer`.
- **Run by the launcher as a child process, one per preset.** A preset that crashes the renderer can't take down the launcher; the launcher just records that preset as broken.
- **Usage:** `--preset` and `--audio`, plus `--clip` (MP4) and `--thumb` (JPEG) for previews; without them it only profiles. `--size` (default 600×400), `--fps` (30), `--seconds` (10), `--thumb-at` (5 s).
- **Output for the launcher:** one JSON summary on stdout: status, library error messages, CPU / GPU / frame time per frame (avg, p95, max; first second skipped), estimated fps, average and peak brightness (for F9's black-preset check), and preset switch requests (always 0 so far).
- **Exit codes:** 0 rendered; 3 the preset failed to load (no clip is written); 1 other error. A shader that fails to compile still gives 0 with the error listed: the library falls back to a simplified rendering, which F9 flags as broken.
- Renders offscreen through EGL (surfaceless platform + pbuffer, OpenGL 3.3 core).
- Reads the WAV directly at its own sample rate (any rate, mono or stereo) and feeds one video frame's worth per frame: 1,600 samples at 48 kHz and 30 fps.
- **Repeatable clips:** animation time comes from `projectm_set_frame_time`. The renderer also replaces the C++ runtime's `system_clock::now()` and `random_device` for libprojectM (noise-texture seeds, per-preset random values), so the same preset and WAV give a frame-for-frame identical clip. Verified on all 7 test presets.
- **Reads the final image:** after each frame, libprojectM leaves one of its internal buffers selected for reading. That buffer holds the image *before* the preset's final composite step, so the renderer reads the default framebuffer explicitly (see Correction under the comparison).
- Starts ffmpeg itself and streams frames to it; no intermediate files. The thumbnail is written from the raw frame.
- Profiling uses per-thread CPU time and OpenGL timestamp queries, skipping the first second (preset load and shader compile). Implausible timer readings are discarded.
- **Tested:** cost matches the C++ prototype on all 7 presets when fed the same audio. A missing or unparseable preset gives status "failed" with the library's message; a preset with broken shader code gives a fallback rendering with the error listed.
- **Speed:** 1.9–3.4 s per 10 s preview at 320×180, including encoding and thumbnail; 2.9 s average over 300 presets.
- **Textures:** `--textures <folder>` sets where libprojectM looks (recursively) for texture images presets use by name; the launcher passes the presets folder. The player takes the same option.

### Output formats and storage

| **Output** | **Format** | **Size each** | **Full set (\~14k)** |
|---|---|---|---|
| Preview clip | MP4 (H.264, CRF 30), **600×400** by default (preview size, F3), 30 fps, 10 s, **video only** | \~940 KB average at 600×400 (20-preset test) | \~13 GB |
| Thumbnail | JPEG, same size as the clip | \~35 KB average at 600×400 (20-preset test) | \~490 MB |
| GIF (rejected) | GIF | 2–5 MB | 30–70 GB, heavy color banding |

- **Decided 2026-12-16:** clips are encoded at CRF 30 and have no audio track. Rendered fresh, CRF 30 clips were 34–52% smaller than CRF 26, with no visible difference at preview size (side-by-side reel of 6 presets). Every clip would carry the same preview audio, so clips have none, and the browser plays them silently. Both are now the renderer's defaults; `--clip-audio` adds the audio back for test reels.
- **Decided 2026-12-17:** previews are 600×400 (3:2) by default, and the size is a user setting. Previously 320×180 (16:9), which didn't match the 3:2 grid cells in the design. Measurements and the estimate are under Preview size.
- Cache folder keyed by the preset's path relative to the presets folder, plus a hash of its contents. Each record also stores the hash of the preview audio it was rendered with.
- **Built 2026-12-19:** SQLite database `inventory.db` in the app's data folder (`~/.local/share/projectm-launcher`), through the `projectm-inventory` crate (`crates/inventory`). Tables:
  - **presets:** path relative to the presets folder (the key), content hash, whether the file has shader code of its own (read at each scan; not used by the launcher at the moment), active/inactive flag, favorite flag, user rating, last launched.
  - **previews:** the latest preview of each preset: the contents, preview audio and size it was rendered from, clip and thumbnail, broken reason, errors, brightness, intensity measures and score.
  - **profiles:** the latest cost profile of each preset: CPU, GPU and frame times, estimated maximum frame rate, power source, CPU and GPU clocks.
  - **runs:** start and finish of each inventory run. An unfinished run is resumed; onboarding is complete once a run has finished. A run canceled during onboarding is deleted with everything it produced.
  - **settings**, **microphone\_gains** and **microphone\_noise:** the saved settings and each microphone's background noise (F3).
- What is left to render is worked out by comparing each preset with what was recorded for it, so there is no separate queue to keep in step.

### Intensity measures (F8)

Computed from each clip, scaled down to 160×90, first second skipped. With other preview sizes, clips are scaled to about the same number of pixels at their own aspect ratio (e.g. 146×98 for 3:2), so scores stay comparable. The calibration below used 16:9 clips at 320×180; it should be spot-checked on 600×400 clips.

| **Measure** | **What it catches** |
|---|---|
| Average color change | Color swings and pulsing (the original idea) |
| Motion (per-pixel change between frames) | Busy movement even when the average color stays steady |
| Flashes per second | Sudden whole-frame brightness jumps; more than 3/s is a photosensitivity risk |
| Detail (edge density) | Fine, busy texture |
| Brightness, saturation | Overall loudness of the image; dim and desaturated reads as mellow |

- Average color change alone **misses** presets like scattered sparkles on black: the average stays near black while thousands of points change every frame. Motion catches these.
- Scores depend on the audio: a beat-heavy clip pushes everything towards intense. The bundled default track is a steady beat throughout. sample-audio.wav has a quiet part (\~0–3.5 s) and a loud part (\~3.5–10 s), so with it each clip can be scored twice, once per part, to find presets that are calm at rest but explode on beats, without a second render.
- Since users can choose their own preview audio, scores are only comparable between presets rendered with the same clip.

**Calibration (2026-12-16):** **the score is color change plus motion, equally weighted; the flashing warning is 2 or more flashes per second.**

The device owner rated 40 presets (picked to span the range of the measures, from all 8 folders, from the 300-preset inventory test) from 1 (mellow) to 5 (intense) on a touch rating page, with an optional "flashy" flag, plus 3 repeats in random places. Clips used sample-audio.wav.

| **Result** | **Value** |
|---|---|
| Ratings given | 1: 7 · 2: 14 · 3: 8 · 4: 12 · 5: 2; 5 flagged flashy |
| Consistency (3 repeats) | 1 and 1, 3 and 2, 2 and 2: within one point |
| Best single measures (rank correlation with ratings) | Motion +0.71, color change +0.69, flashes +0.57 |
| Not useful | Detail (edge density) +0.11, brightness +0.23, saturation −0.12; a local "strong change" measure also added nothing |
| Score accuracy (each preset predicted from the other 39) | Average error 0.53 points (guessing the average: 1.02); 97% within one point; 70% in the right band; rank correlation 0.75 |

- **Score:** `raw = ½·(ln(1 + color_change) − 1.687) / 0.991 + ½·(ln(1 + motion) − 2.228) / 0.899`, over the whole clip from 1 s; then `intensity = 1.15·raw + 2.54`, limited to 1–5. The constants come from this test's 300 presets and stay fixed, so scores don't shift as the inventory grows.
- **Bands for the browser's slider and filters:** mellow below 2.5, medium 2.5–3.5, intense 3.5 and up. Across the 300 presets: 52% mellow, 31% medium, 17% intense.
- **Flashing warning:** 2 or more whole-frame flashes per second. It caught 4 of the 5 flagged presets, with 2 extra warnings (one at 4 flashes/s that wasn't flagged). Applies to 9% of the 300. More cautious than the 3-per-second photosensitivity guideline, which would have caught only 2 of the 5.
- **Missed:** `EoS + Phat - chasers 18 hallway` (bltc201) was rated 4 and flagged, but scored 2 with no measured flashes: a dark preset (brightness 15 of 255) whose small bright elements change little on average. One preset out of 40, so no extra measure for now.
- **Quiet and loud parts scored separately added nothing:** the quiet-part measures predicted ratings as well as the whole clip, and the jump between parts didn't help. So one score per preset.
- **Measures to compute and store:** color change, motion and flashes per second (score and warning), and brightness (black-clip check, F9). Detail and saturation are dropped.
- Only 2 presets were rated 5, so the intense end is the least certain; the boundaries can be refined later from the user's own ratings in the app.
- Test files: `~/Videos/projectm-tests/rating/` (rating page, clip key), ratings in `~/Downloads/intensity-ratings.json`, measures in `inventory-300/intensity.jsonl` (`tools/intensity.py`).

## Measurements so far

Prototype results from November–December 2026 with libprojectM 3, 7 presets from Cream of the Crop, synthetic test track. For version 4, see the comparison below.

| **Test** | **Result** |
|---|---|
| Preview render (320×180, 10 s, incl. encode) | 1.1–3.6 s per preset, 3–9× faster than real time |
| Full inventory estimate | \~6–12 h for all presets; \~4–8.5 h for Cream of the Crop |
| CPU per frame at 2160×1440 | 1–3.5 ms for every preset; not useful for ranking |
| GPU per frame at 2160×1440 | 11–40 ms; this separates heavy from light |
| Heaviest sampled preset | \~18 fps max at full screen (below the 35 fps setting) |
| Run-to-run drift | 12–70% slower on repeat, from heat and battery power |
| Broken presets | 3 of 7 hit shader compile errors; 2 rendered fully or nearly black |

- Profiling should run on AC power and periodically re-measure a fixed reference preset, so results stay comparable across a long run.
- **Power cap seen 2026-12-16:** on AC power and while charging, the tablet's firmware held the chip to about 7 W, with "PL1" as the reason, though the chip's own limit is 19 W. Under load the CPU stayed at 800 MHz and the GPU at 350 of 1,100 MHz, at only 62 °C, and frame rates roughly halved. It came and went within the hour. Profiling records CPU and GPU clocks with each measurement. Runs taken under the cap are kept: they show the sustained performance that the cost cutoffs are based on (F5, decided 2026-12-20).
- Cost numbers measure libprojectM alone; the player adds window and compositor overhead. Use them to compare presets, not to predict absolute load.

### Sound reactivity test, 29 presets (2026-12-30)

- **Sample:** 24 random presets from the default folder, plus 5 whose code never uses the sound inputs. Each rendered at 192×128, 30 fps, 8 s, several times: silence, the default preview track, bursts of low rumble and of high hiss (silence until 2 s, then 0.2 s every second), and the track and silence again with every wave switched off.
- **Repeatable:** two silent renders were identical for all 29, so one silent pass is enough.
- **Reactivity:** 6 moved without reacting at all, 2 rendered nothing, 2 reacted subtly, the rest clearly or strongly. Reading the code was wrong for 7: five never use the sound inputs yet react strongly through their wave (Geiss - Bipolar 3, Bright Fiber Matrix 1, Octopus; Krash - Pulse; $$$ Royal - Mashup (20)), and two use them but rendered nothing.
- **Still without sound:** 6 didn't move in silence at all (e.g. Krash - Pulse, Geiss - Octopus).
- **Waveform:** 9 reacted only through a drawn waveform, 2 partly, the rest not at all. Tripgnosis - Firesticks has two custom waves but ignores sound, and was correctly measured as no waveform.
- **Bass or treble:** clear in some (bass: Krash - Pulse, Geiss - Bipolar 3, Geiss - Octopus; treble: shifter + flexi - american pie artifactory, Geiss - Bright Fiber Matrix 1; both: suksma - crisco orgy), unreliable for waveform presets (Jim & Geiss - Bass Zoom Symmetry came out strongly treble).
- **Movement:** global spin, zoom and drift could be measured (checked on synthetic images, reading about 40% high), but the results didn't match the user's impression and the idea was dropped (see F6).
- **Time:** about 11 s per preset for six separate renders, each starting up and writing a video, with the tablet lightly loaded; about three times as long while Firefox and VS Code were busy.

### Inventory test, 300 presets (2026-12-16)

300 presets picked at random from all 13,983 (144 Cream of the Crop, 52 Tryptonaut, 43 Stock, 23 bltc201, the rest from 4 smaller folders), rendered one after another with `projectm-renderer` on libprojectM 4.2, on AC power, with sample-audio.wav. Per preset, as the inventory would: (1) 10 s preview clip and thumbnail at 320×180; (2) cost profile at the display resolution, 2160×1440, 1 s warm-up plus 3 s measured, no files written.

| **Measure** | **Result** |
|---|---|
| Total run | **32 min, all 300 rendered, no failures, no library errors, no switch requests** |
| Preview (clip + thumbnail) | 2.9 s average, 2.6 s median, 4.5 s p95, 15.4 s max |
| Cost profile at full resolution | 3.5 s average, 3.1 s median, 6.2 s p95, 12.7 s max |
| Both, per preset | 6.4 s average (Cream of the Crop 7.2 s, other folders 5.1–6.1 s) |
| Clip size | 687 KB average, 532 KB median, 1.6 MB p95, 4.4 MB max |
| Thumbnail size | 14 KB average |
| Disk for 300 | 203 MB |
| Speed at full resolution (estimated max fps) | 160 presets (53%) 30 fps or more; 103 (34%) 20–30 fps; 37 (12%) under 20 fps; slowest 7 fps |
| Black clips | 4 (1.3%); see below |

**Projected full inventory (13,983 presets):**

| **Option** | **Time** | **Disk** |
|---|---|---|
| As tested (preview + full-resolution profile, clip with audio track) | \~25 h | \~9.8 GB |
| Preview only | \~11 h | \~9.8 GB |
| Clips without their audio track | — | \~7.1 GB |
| Clips without audio, CRF 30 instead of 26 (**chosen**) | — | \~5 GB (from the measured 34–52% saving on fresh renders; an earlier re-encode estimate said 4.2 GB) |

- **Higher than the earlier estimates** (6–12 h, 5–6 GB), which came from 7 presets: the full-resolution profile pass takes more than half the time, and clips are larger than the 7 test presets suggested.
- **The audio track in each clip is the same preview audio every time** (\~130 KB, 27% of an average clip). The browser can play the preview audio itself, in sync with the clip, so clips don't need it.
- **Lower clip quality** (CRF 30) roughly halves the size again. Measured by re-encoding 20 sample clips; needs a visual check before deciding.
- **Black clips (F9):**
  - 2 are black in version 3 as well (dark presets with this audio).
  - 1 used a texture the renderer couldn't find; fixed (see below).
  - 1 (`AdamFX Enterz Tha Mash With Martin + stahlregen`) renders in version 3 but is black in version 4, for an unknown reason (not textures, not its shaders). Would be flagged broken and hidden.
- **Textures (fixed):** 1,813 presets (13%) use texture images by name, e.g. `sampler_seaweed`. The images ship inside the presets folder (mostly Tryptonaut), but libprojectM only finds them if told where to look. Without that, those presets rendered with blank textures: 25 of the 300 use textures, and 4 looked clearly different once their textures were found, one going from black to fully visible. The renderer and player now take `--textures <folder>`; the launcher passes the presets folder (searched recursively). Adds about 0.5 s of startup and 1.5 s per preview for those presets.
- Test files: `~/Videos/projectm-tests/inventory-300/` (clips, thumbnails, `results.jsonl`), script `tools/inventory-sample.sh`.

### libprojectM 3 vs 4 comparison (2026-12-16)

Same 7 presets and test track; each preset rendered with version 3, 4.1.8 and the 4.2 development version back to back. On battery, so timings are rough. GPU and CPU are 95th-percentile per frame at 2160×1440.

| **#** | **Look: v3 → v4** | **GPU v3** | **GPU 4.1.8** | **GPU 4.2 dev** | **CPU v3 → 4.2 dev** |
|---|---|---|---|---|---|
| 1 | Dim, shader errors → nearly black; an error in the preset's own code | 17 ms | 35 ms | 37 ms | 2.8 → 5.3 ms |
| 2 | Gray, a few shapes → completely different, large shapes fill the frame | 56 ms | 505 ms | 487 ms | 2.8 → 16 ms |
| 3 | Smooth rainbow color cycle → same layout, but stuck on saturated yellow | 21 ms | 26 ms | 25 ms | 3.3 → 5.2 ms |
| 4 | Yellow mirrored pattern → completely different red and purple pattern | 31 ms | 44 ms | 41 ms | 4.2 → 6.4 ms |
| 5 | Nearly black (shader failure) → real content, green swirl and circles | 26 ms | 102 ms | 58 ms | 2.5 → 16 ms |
| 6 | Sparkles → same sparkles plus a gray box glitch | 35 ms | 28 ms | 23 ms | 7.7 → 11 ms |
| 7 | Nearly black → real content, rainbow streaks | 17 ms | 64 ms | 20 ms | 2.4 → 9.8 ms |

- **Version 3 was rendering several presets wrong.** It ignores custom shapes' copy count (`num_inst`): it drew 1 shape where preset #2 asks for 1,536. Shader failures left #5 and #7 nearly black. The earlier "broken preset" results were mostly version 3 bugs.
- **Correction (2026-12-16):** the version 4 "look" descriptions above, and all version 4 clips from the C++ prototype, show the image before the final composite step. The prototype read an internal buffer that libprojectM leaves selected. The version 3 clips are unaffected, and so are all timings. The corrected renders (Rust renderer) differ: e.g. #6 has a deliberate pixelated "digital" look and #3 cycles through colors. The "glitches" noted earlier (#3 stuck on yellow, #6's gray box) were most likely artifacts of reading the wrong buffer.
- **4.1.8 is very slow on shape-heavy presets:** it issues one draw call per shape copy, and on this GPU the kernel checks every GPU command batch, so the overhead dominates. The 4.2 development version batches shape copies: #7 drops back to version 3's cost and #5 roughly halves. #2 stays at about 2 fps at full screen; the cost tags (F5) would mark it heavy.
- CPU time per frame is 2–9× version 3's, mostly from running the presets' own code; at most 16 ms.
- **Preview speed:** 4.1.8 took 1.6–2.9 s per 10 s clip, but up to 11 s for shape-heavy presets. 4.2 with the Rust renderer: 1.9–3.4 s for all 7.
- **One preset held:** version 4 made no attempt to switch presets in any run.
- Outputs (clips, side-by-side reel, contact sheet, results table) are kept on the device in the projectM test videos folder.

### One-preset launch test (2026-12-15)

| **Check** | **Result** |
|---|---|
| Preset folder with one symbolic link | **Works.** projectM read exactly the linked file (confirmed by the file's access time) and no other preset |
| Starts on the preset | **No.** With a fast startup, projectM starts on its idle screen ("M" with headphones); the preset appears only at the next timed switch (60 s) or hard cut |
| Stays on the preset | **No.** The timed switch is capped at 60 s whatever `Preset Duration` says: the preset reloaded at 60 s and again at 120 s |
| Hard cuts, one preset | With hard cuts on, the same preset reloads on every loud beat (14 times in 20 s), visibly restarting. `Hard Cuts Enabled = 0` stops this |
| Empty preset folder | projectM shows its built-in idle screen |
| Startup time | \~60 s at first; **7 s** after fixing a system icon-cache problem (below) |
| Simulated keyboard shortcuts | No effect on projectM's window. So the preset lock (Ctrl-L), which would stop all switching, can't be applied; it isn't a config setting either |

- **Correction:** an earlier version of this table said the preset stays on screen. That was only because the slow startup let the playlist load before the first frame, and the check lasted 45 s.
- Hard-cut and timer runs fed a beat track into a silent PipeWire virtual audio device and counted reads of the preset file.
- Pointing `Preset Path` in `config.inp` at the one-preset folder does not avoid the idle start.
- **Conclusion:** projectM-pulseaudio can't meet F2 (exactly one preset, held indefinitely). See **Playback approach**.
- **Slow startup, root cause:** at startup projectM builds a file list of the presets folder (9,795 files in Cream of the Crop) and looks up a file-type icon for each. An app installed on 2026-11-09 added icons under `/usr/local/share/icons/hicolor` without an icon cache, so every lookup searched that folder tree directly: about 500,000 file checks and a full minute. Building the cache (`gtk-update-icon-cache`) fixed it.
- Startup still grows with the number of files in that folder, so very large preset folders will open more slowly. The launcher's "Starting projectM…" state covers this.

## Open questions

- None at the moment.

## Next steps

1. ~~Test the one-preset launch on the real app.~~ Done 2026-12-15: the link works, but projectM-pulseaudio can't hold one preset (see test results).
2. ~~Decide the playback approach.~~ Decided 2026-12-16: the launcher's own player.
3. ~~Build libprojectM 4 from source and compare the 7 test presets with version 3.~~ Done 2026-12-16 (see comparison). Decided: 4.2 development version, pinned.
4. ~~Port the prototype renderer to Rust on libprojectM 4.2 (pinned commit), including the clock and random-generator overrides for repeatable clips.~~ Done 2026-12-16: `projectm-renderer` (see Headless renderer).
5. ~~Prototype the player on libprojectM 4: an SDL2 window and live audio. Check the preset stays locked, start time, touch close, and the pause and screen-awake behavior.~~ Done 2026-12-16: `projectm-player` (see Player). Still to test by hand: real touch, battery, app overview and screen lock.
6. ~~Choose the preview audio.~~ Done 2026-12-16: a bundled default track (the synthetic test track); users can choose their own clip. The device owner will choose sample-audio.wav.
7. ~~Run the inventory on a few hundred presets, on AC power, to confirm speed and storage.~~ Done 2026-12-16: 300 presets, no failures; about 25 h, with the full-resolution profile kept in the same pass. Decided: clips at CRF 30 without audio, \~5 GB for all presets (see Inventory test).
8. ~~Rate 30–50 presets by hand to calibrate the intensity score.~~ Done 2026-12-16: 40 presets rated; score = color change + motion, flashing warning at 2 flashes/s (see Intensity measures).
9. ~~Build the inventory database.~~ Done 2026-12-19: `projectm-inventory` (see Output formats and storage).
10. Sketch the browser screen in GTK4 / libadwaita.
