//! Generates bindings from the installed libprojectM 4 headers and links the library.
//! Set PROJECTM_PREFIX to use an install other than /usr/local.
use std::{env, path::PathBuf};

fn main() {
    let prefix = env::var("PROJECTM_PREFIX").unwrap_or_else(|_| "/usr/local".into());
    println!("cargo:rerun-if-env-changed=PROJECTM_PREFIX");
    println!("cargo:rustc-link-search=native={prefix}/lib");
    println!("cargo:rustc-link-lib=dylib=projectM-4");

    let header = format!("{prefix}/include/projectM-4/projectM.h");
    println!("cargo:rerun-if-changed={header}");
    bindgen::Builder::default()
        .header(&header)
        .clang_arg(format!("-I{prefix}/include"))
        .allowlist_function("projectm_.*")
        .allowlist_type("projectm_.*")
        .allowlist_var("PROJECTM_.*")
        .prepend_enum_name(false)
        .generate()
        .expect("failed to generate libprojectM bindings")
        .write_to_file(PathBuf::from(env::var("OUT_DIR").unwrap()).join("bindings.rs"))
        .expect("failed to write bindings");
}
