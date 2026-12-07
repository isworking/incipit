//! Binding generator: `cargo run -p incipit-ffi --features bindgen-cli --bin
//! uniffi-bindgen -- generate --library <cdylib> --language kotlin|swift ...`

#[cfg(feature = "bindgen-cli")]
fn main() {
    uniffi::uniffi_bindgen_main();
}

#[cfg(not(feature = "bindgen-cli"))]
fn main() {
    eprintln!("build with: cargo build -p incipit-ffi --features bindgen-cli");
}
