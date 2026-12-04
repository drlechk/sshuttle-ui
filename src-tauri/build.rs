fn main() {
    if std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnu") {
        // The desktop executable consumes the rlib. MinGW otherwise tries to
        // export every Rust symbol from Tauri's companion cdylib.
        println!("cargo:rustc-link-arg-cdylib=-Wl,--exclude-all-symbols");
    }
    tauri_build::build();
}
