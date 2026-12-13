fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=res/osiris.rc");
        println!("cargo:rerun-if-changed=res/osiris.manifest");
        println!("cargo:rerun-if-changed=../assets/osiris.ico");
        embed_resource::compile("res/osiris.rc", embed_resource::NONE).manifest_required().unwrap();
    }
}
