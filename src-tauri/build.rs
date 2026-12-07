fn main() {
    if std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnu") {
        // The desktop executable consumes the rlib. MinGW otherwise tries to
        // export every Rust symbol from Tauri's companion cdylib.
        println!("cargo:rustc-link-arg-cdylib=-Wl,--exclude-all-symbols");
    }
    println!("cargo:rerun-if-env-changed=VITE_SHUTTLE_EDITION");
    println!("cargo:rustc-check-cfg=cfg(standard_edition)");
    match std::env::var("VITE_SHUTTLE_EDITION").as_deref() {
        Ok("standard") => println!("cargo:rustc-cfg=standard_edition"),
        Ok("openconnect") | Err(_) => (),
        Ok(other) => panic!("Unknown Shuttle edition: {other}"),
    }
    tauri_build::build();
}
