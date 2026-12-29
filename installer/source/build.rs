fn main() {
    embed_manifest::embed_manifest(embed_manifest::new_manifest("Lightbox.Phoenix")).unwrap();
    println!("cargo:rerun-if-changed=build.rs");
}
