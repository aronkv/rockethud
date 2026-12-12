//! Embeds the icon, version info and manifest (assets/rocketping.rc) into the exe.

fn main() {
    println!("cargo:rerun-if-changed=assets");
    let release = std::env::var("PROFILE").is_ok_and(|p| p == "release");
    let macros: &[&str] = if release { &["REQUIRE_ADMIN"] } else { &[] };
    embed_resource::compile("assets/rocketping.rc", macros)
        .manifest_required()
        .expect("could not embed the resources (is the Windows SDK installed?)");

    // Load system DLLs only from System32 (0x800 = LOAD_LIBRARY_SEARCH_SYSTEM32). The
    // program runs as administrator, so a DLL lying next to it must never be picked up.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
}
