fn main() {
    tauri_build::build();
    #[cfg(windows)]
    {
        embed_resource::compile("app.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed Windows application manifest");
    }
}
