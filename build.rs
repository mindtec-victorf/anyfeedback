/// Embeds, when the target is Windows, the file properties Explorer and antivirus tools read: company IF Soluções,
/// product AnyFeedback, the package's `description` as the file description and the package version as the file and product
/// version; built with MSVC, the main thread gets a stack of 8 MB. On other targets it does nothing.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
    winresource::WindowsResource::new()
        .set("CompanyName", "IF Soluções")
        .set("ProductName", "AnyFeedback")
        .set("FileDescription", env!("CARGO_PKG_DESCRIPTION"))
        .set("LegalCopyright", "© IF Soluções")
        .compile()
        .expect("embed the Windows file properties");
}
