fn main() {
    tauri_build::build();
    #[cfg(windows)]
    {
        embed_resource::compile_for("app.rc", &["appwrap.exe"], embed_resource::NONE)
            .manifest_required()
            .expect("embed Windows application manifest");
    }
}
