// Puts the icon and version details into the Windows program. Everything
// else (the web build, Mac, Linux) skips this.
fn main() {
    println!("cargo:rerun-if-changed=assets/terminalfx.res");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let folder = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rustc-link-arg-bins={folder}/assets/terminalfx.res");
    }
}
