fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("cosmic".into());
    slint_build::compile_with_config("ui/app.slint", config).unwrap();

    #[cfg(windows)]
    embed_windows_resources();
}

/// Gives the .exe the name and icon Windows shows for it in Task Manager,
/// "Open with" and Explorer. Without them it falls back to the file name
/// and a generic icon.
///
/// Gated on the host rather than the target: it needs the Windows SDK's
/// resource compiler, and a build script's own `cfg` is the host's.
#[cfg(windows)]
fn embed_windows_resources() {
    println!("cargo:rerun-if-changed=icons/icon.ico");

    winresource::WindowsResource::new()
        .set("ProductName", "Video Info")
        .set("FileDescription", "Video Info")
        .set_icon("icons/icon.ico")
        .compile()
        .expect("failed to embed the Windows name and icon");
}
