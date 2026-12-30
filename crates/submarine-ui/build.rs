fn main() {
    // Windows targets: embed the application icon into the exe — Explorer,
    // the taskbar, and the uninstaller listing read the binary's resources,
    // not the shortcut. Gate on the TARGET os (build scripts run on the
    // host: cfg!(windows) here would wrongly depend on the builder's
    // platform, which is Linux in CI even for the Windows archives).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("../../packaging/submarine.rc", embed_resource::NONE);
    }
}
