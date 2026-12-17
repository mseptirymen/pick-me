fn main() {
    println!("cargo:rerun-if-env-changed=PICK_ME_VERSION_OVERRIDE");
    let package_version = std::env::var("CARGO_PKG_VERSION").expect("cargo sets CARGO_PKG_VERSION");
    let debug = std::env::var("PROFILE").as_deref() == Ok("debug");
    let override_version = if debug {
        std::env::var("PICK_ME_VERSION_OVERRIDE").ok().filter(|value| !value.trim().is_empty())
    } else {
        None
    };
    let version = override_version.unwrap_or(package_version);
    println!("cargo:rustc-env=PICK_ME_VERSION={version}");
}
