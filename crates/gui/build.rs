fn main() {
    println!("cargo:rerun-if-changed=nnbackup.rc");
    println!("cargo:rerun-if-changed=../../assets/nnbackup.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("nnbackup.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed the NNBackup executable icon");
    }
}
