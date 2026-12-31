/// Warns when `updater.pub` holds no public key, since such a build cannot update itself. Then runs Tauri's build step: reads `tauri.conf.json`, embeds the icons and the Windows resources, and generates the app context `main.rs` loads.
fn main() {
    println!("cargo:rerun-if-changed=updater.pub");
    if !std::fs::read_to_string("updater.pub").unwrap_or_default().contains("BEGIN PUBLIC KEY") {
        println!("cargo:warning=app/updater.pub has no public key: this build cannot update itself (docs/windows-release.md)");
    }
    tauri_build::build()
}
