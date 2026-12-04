//! Embeds the application icon and manifest (`PerMonitorV2` DPI awareness, UTF-8
//! code page, long paths) into pixtray.exe on Windows.

fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_manifest_file("app.manifest");
        // Logo B (docs/images/logo.svg), 16 to 256 px. Resource id 1: the
        // windows load it with LoadIconW(hinst, 1).
        res.set_icon_with_id("pixtray.ico", "1");
        res.compile().expect("failed to embed pixtray.exe manifest");
    }
}
