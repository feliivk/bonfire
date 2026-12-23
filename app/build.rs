//! Gives the program its icon, which is drawn with `cargo run -p engine --example art`, and keeps
//! it from loading libraries from its own folder.

/// Without one of its own, Windows would read any found next to the program, and that one can say
/// where each library is taken from. Goes before everything requested below.
#[cfg(windows)]
const MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>"#;

fn main() {
    println!("cargo:rerun-if-changed=assets/bonfire.ico");
    // It is usually opened from Downloads, where any page can leave a file. Without this, Windows
    // would look for its libraries there before its own folder.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/DEPENDENTLOADFLAG:0x800");
        // These ask for others internally (cryptbase, sspicli and umpdc), and the above does not
        // reach those. They are loaded later, after `trust_only_windows`.
        for late in ["advapi32", "secur32", "powrprof"] {
            println!("cargo:rustc-link-arg=/DELAYLOAD:{late}.dll");
        }
        println!("cargo:rustc-link-arg=delayimp.lib");
        // The tests do not use all of them, and the linker would warn.
        println!("cargo:rustc-link-arg=/IGNORE:4199");
    }
    // `cfg` is about the PC that compiles; the variable, about the one being compiled for.
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("assets/bonfire.ico")
            .set("FileDescription", "bonfire")
            .set("ProductName", "bonfire")
            .set_manifest(MANIFEST)
            .compile()
            .expect("the icon and the manifest could not be embedded");
    }
}
