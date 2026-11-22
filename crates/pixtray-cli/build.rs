//! Embeds the application manifest (`PerMonitorV2` DPI awareness, UTF-8
//! code page, long paths) into pixtray.exe on Windows.

fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_manifest_file("app.manifest");
        res.compile().expect("failed to embed pixtray.exe manifest");
    }
}
