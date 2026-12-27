fn main() {
    println!("cargo:rerun-if-changed=mark.rc");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    embed_resource::compile("mark.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("failed to compile Windows resources");
}
