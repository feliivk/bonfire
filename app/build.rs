//! Le pone el icono al programa. Se dibuja con `cargo run -p motor --example arte`.

fn main() {
    println!("cargo:rerun-if-changed=assets/fogata.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/fogata.ico")
        .set("FileDescription", "Fogata")
        .set("ProductName", "Fogata")
        .compile()
        .expect("no se pudo poner el icono");
}
