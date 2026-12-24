fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        let resource_dir = std::path::Path::new("assets");
        let rc_file = resource_dir.join("app.rc");
        embed_resource::compile(&rc_file, embed_resource::ParamsIncludeDirs([resource_dir]))
            .manifest_optional()
            .expect("failed to compile Windows icon resource");
    }
}
