fn main() {
    println!("cargo:rerun-if-changed=assets/offlet.rc");
    println!("cargo:rerun-if-changed=assets/offlet.ico");
    embed_resource::compile("assets/offlet.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("embed the app icon");
}
