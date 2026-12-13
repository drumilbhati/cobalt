fn main() {
    println!("cargo:rerun-if-changed=assets/cobalt.rc");
    println!("cargo:rerun-if-changed=assets/cobalt.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let _ =
            embed_resource::compile("assets/cobalt.rc", embed_resource::NONE).manifest_optional();
    }
}
