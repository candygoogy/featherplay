// Match the player's search path for DLLs loaded before main.
#[allow(clippy::print_stdout, reason = "Cargo build directive")]
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}
