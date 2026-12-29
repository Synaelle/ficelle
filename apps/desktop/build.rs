// SPDX-License-Identifier: AGPL-3.0-or-later

//! The icon and the names Windows shows for the program, and where the
//! AppImage has the libraries it brings.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    resources();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        // beside the program and never in the environment, which would go to
        // every program the app opens. The old kind of path, which counts for
        // what those libraries need too
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN/../lib");
        println!("cargo:rustc-link-arg-bins=-Wl,--disable-new-dtags");
    }
}

/// GPUI brings the manifest, and gives its windows the icon numbered 1.
#[cfg(windows)]
fn resources() {
    // each kind of build has its own, so that none is taken for another
    let kind = match app_brand::IDENTIFIER.rsplit('.').next() {
        Some("dev") => "-dev",
        Some("preview") => "-preview",
        _ => "",
    };
    let icon = format!("../client/src-tauri/icons{kind}/icon.ico");
    println!("cargo:rerun-if-changed={icon}");
    let mut resource = tauri_winres::WindowsResource::new();
    resource
        .set_icon_with_id(&icon, "1")
        .set("ProductName", app_brand::DISPLAY_NAME)
        .set("FileDescription", app_brand::DISPLAY_NAME)
        .set("OriginalFilename", &format!("{}.exe", app_brand::SLUG));
    resource
        .compile()
        .expect("the icon and the names of the program");
}
