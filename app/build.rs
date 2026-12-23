//! Le pone el icono al programa, que se dibuja con `cargo run -p engine --example
//! arte`, y no le deja cargar bibliotecas de su propia carpeta.

/// Sin uno propio, Windows leería el que hubiera junto al programa, y ahí se le puede
/// decir de dónde saca cada biblioteca. Va por delante de todo lo que se pide abajo.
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
    // Suele abrirse desde Descargas, donde cualquier página puede dejar un archivo.
    // Sin esto, Windows buscaría ahí sus bibliotecas antes que en su carpeta.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/DEPENDENTLOADFLAG:0x800");
        // Estas piden otras por dentro (cryptbase, sspicli y umpdc), y a esas no les
        // llega lo de arriba. Se cargan más tarde, después de `trust_only_windows`.
        for late in ["advapi32", "secur32", "powrprof"] {
            println!("cargo:rustc-link-arg=/DELAYLOAD:{late}.dll");
        }
        println!("cargo:rustc-link-arg=delayimp.lib");
        // Las pruebas no usan todas, y el enlazador avisaría.
        println!("cargo:rustc-link-arg=/IGNORE:4199");
    }
    // `cfg` habla del PC que compila; la variable, de aquel para el que se compila.
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("assets/bonfire.ico")
            .set("FileDescription", "bonfire")
            .set("ProductName", "bonfire")
            .set_manifest(MANIFEST)
            .compile()
            .expect("no se pudo poner el icono ni el manifiesto");
    }
}
