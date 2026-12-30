# User interface

The Studio consumes project and manifest input and presents inspection, validation, and build results. The Rust commands in [src-tauri](../src-tauri/Cargo.toml) and schemas in [core](../crates/core/Cargo.toml) remain authoritative; interface guidance must not bypass validation.

- [index.html](index.html), [app.js](app.js), [studio.js](studio.js), [project.js](project.js): existing form, validation, inspection/build, and project persistence.
- [unified-workspace.js](unified-workspace.js) and [unified-workspace.css](unified-workspace.css): active Studio layout. Move wired controls instead of cloning them. Preserve keyboard navigation, focus, viewport fit, and contrast.
- [msi-setup.html](msi-setup.html) and [uninstall.html](uninstall.html): separate installer/removal surfaces with their own scripts and styles. Generated installers share app.js in their separate runtime mode.

Read [AGENTS.md](../AGENTS.md) and [DEVELOPMENT-NOTES.md](../docs/DEVELOPMENT-NOTES.md). Use the workspace and installer-layout tests listed in [scripts/CONTEXT.md](../scripts/CONTEXT.md). Browser fixtures do not prove native WebView2 behavior; qualify changed native surfaces on the exact Windows 11 package.
