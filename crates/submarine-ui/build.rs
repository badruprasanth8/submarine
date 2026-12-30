fn main() {
    // Windows builds: embed the application icon into the exe — Explorer,
    // the taskbar, and the uninstaller listing read the binary's resources,
    // not the shortcut. The compile-time cfg gate matches the target-gated
    // build-dependency: Windows archives are built on Windows runners, so
    // host and target agree everywhere this repository builds.
    #[cfg(windows)]
    embed_resource::compile("../../packaging/submarine.rc", embed_resource::NONE);
}
