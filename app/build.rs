//! Le pone el icono al programa. Se dibuja con `cargo run -p motor --example arte`.

fn main() {
    println!("cargo:rerun-if-changed=assets/bonfire.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/bonfire.ico")
        .set("FileDescription", "bonfire")
        .set("ProductName", "bonfire")
        .compile()
        .expect("no se pudo poner el icono");
}
