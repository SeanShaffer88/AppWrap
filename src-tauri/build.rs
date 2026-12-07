fn main() {
    tauri_build::build();
    #[cfg(windows)]
    {
        embed_resource::Compiler::new("app.manifest")
            .compile("appwrap.exe")
            .expect("embed Windows application manifest");
    }
}
