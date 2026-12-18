fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=updraft.rc");
        println!("cargo:rerun-if-changed=assets/updraft.ico");
        embed_resource::compile_for("updraft.rc", ["updraft-app"], embed_resource::NONE)
            .manifest_required()
            .expect("compile the Updraft Windows icon");
    }
}
