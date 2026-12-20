//! Puts the app icon and name into slicercam.exe on Windows, so Explorer, the taskbar and the
//! installers show SlicerCam's icon. (The window's own icon is set at runtime, in main.rs.)

fn main() {
    println!("cargo:rerun-if-changed=packaging/icons/icon.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("packaging/icons/icon.ico");
        res.set("ProductName", "SlicerCam");
        res.set("FileDescription", "SlicerCam");
        if let Err(e) = res.compile() {
            println!("cargo:warning=slicercam.exe built without its icon: {e}");
        }
    }
}
