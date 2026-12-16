# Prototypes

C++ prototypes of the headless renderer, kept for reference. `renderer/` (Rust) replaces them.
They are not built by Cargo.

| File | Library | Notes |
|---|---|---|
| `pmrender.cpp` | libprojectM 3 (Debian package) | First prototype. Source of the version 3 measurements in the spec. |
| `pmrender4.cpp` | libprojectM 4 (C API) | Used for the version 3 vs 4 comparison. |

Both take `<preset.milk> <audio.f32le stereo 44.1 kHz> <out|-|none> W H FPS SECONDS`, write raw
RGBA frames (bottom row first) and print timing stats to stderr. Build commands are at the top of
each file.

Known issue, fixed 2026-12-16: `pmrender4.cpp` read pixels from whatever framebuffer libprojectM
left bound, an internal buffer holding the image before the final composite step. Clips made
before the fix show the wrong image; timings were unaffected. `pmrender.cpp` (version 3) was not
affected.
