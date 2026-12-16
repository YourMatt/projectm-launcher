//! Export the clock and random-device overrides (src/overrides.rs) from the executable, so they
//! take precedence over libstdc++'s versions when libprojectM calls them. (rustc already exports
//! `#[no_mangle]` functions from executables on Linux; this makes the requirement explicit.)
fn main() {
    for sym in ["_ZNSt6chrono3_V212system_clock3nowEv", "_ZNSt13random_device9_M_getvalEv"] {
        println!("cargo:rustc-link-arg-bins=-Wl,--export-dynamic-symbol={sym}");
    }
}
