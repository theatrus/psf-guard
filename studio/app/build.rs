fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows.rc");
        println!("cargo:rerun-if-changed=../icons/icon.ico");
        embed_resource::compile_for_everything("windows.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed the PSF Studio Windows icon");
    }
}
