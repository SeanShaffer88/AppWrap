# AppWrap one-workspace audit

Source baseline: 28ee60b. The generated installer already has its separate fixed Exit and stable navigation. The authoring UI had two shells: nine guided stages and a separate Expert IDE. They shared project data and moved the same controls. The first-run mode selector and permanent rail were presentation, not capabilities.

## Decisions

- One workspace and one manifest. Keep the original validation, save/draft schema and compiler calls. Move controls into optional in-place groups; retain manifest and per-file edits, signing, PAF readiness, installer previews, dry-run rehearsal, safety checks, Sandboxie and receipts.
- Keep the native Setup compiler. It already snapshots input, signs and verifies the output before replacement, and has release and lifecycle tests. The [NSIS compiler](https://nsis.sourceforge.io/Docs/Chapter3.html) does not establish a reliability or maintenance gain for replacing this runtime. Existing NSIS import stays review-only. Keep the separate official toolchain for genuine PortableApps packages.
- Use ordinary local source folders and bounded static metadata reads. PE VERSIONINFO is not publisher authentication. Do not launch a file for discovery, guess missing publisher/version, grant elevation, or enable launch-after-install. Require explicit local signing/tool authorization.
- The executable chooser replaces only an inferred architecture. If the user sets a target, preserve it. Data-only and unknown executable choices clear a previous automatic restriction.
- Setup uses the same frozen request for preflight and compile. Both uses the existing shared-source build and exact output identity review. It does not claim power-loss atomicity. Prior outputs stay untouched on review refusal.

## Verification boundaries

Browser tests exercise the composer and generated installer DOM with native calls stubbed. Coverage includes 820×600, 760×560 and narrower scaled viewports, folder selection, multiple-executable choice, package-type scoping, frozen setup requests and failure feedback. This does not prove native WebView2 focus, physical mixed-DPI transitions or Narrator. The metadata scanner has separate Windows tests.

Before publishing, freeze a new version and exact source. Run locked CI and clean Windows 11 x64 offline qualification on the exact AppWrap Setup, PortableApps and generated Sample files. Exercise Windows-only, PAF-only and Both build paths with inert inputs. Verify install, upgrade and removal, preserving output after failure, Unicode/long paths, cancellation/recovery, restricted permissions, keyboard and high DPI. Record artifact hashes and limits. A browser screenshot or draft is not a release.

The standalone CLI remains Setup-only. Unsupported PortableApps launcher encodings fail closed. Interrupted build recovery is retained, but Studio does not claim live cancellation for every backend. Runtime dependency and icon detection are not exhaustive. The workspace does not add a service, telemetry or automatic update behavior.
