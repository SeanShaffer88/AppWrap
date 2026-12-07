#!/usr/bin/env python3
"""Build AppWrap's installer, PortableApps.com package, and combined release ZIP."""

from __future__ import annotations

import argparse
import configparser
import hashlib
import json
import re
import shutil
import subprocess
import sys
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ZIP_TIMESTAMP = (2026, 12, 7, 0, 0, 0)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_zip(path: Path, files: list[tuple[str, Path]], directories: list[str] | None = None) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for directory in sorted(directories or []):
            info = zipfile.ZipInfo(directory.rstrip("/") + "/", ZIP_TIMESTAMP)
            info.external_attr = (0o40755 & 0xFFFF) << 16
            archive.writestr(info, b"")
        for name, source in sorted(files):
            info = zipfile.ZipInfo(name, ZIP_TIMESTAMP)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = (0o100644 & 0xFFFF) << 16
            archive.writestr(info, source.read_bytes(), compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)


def toml_string(value: str) -> str:
    return json.dumps(value, ensure_ascii=False)


def package_version(version: str) -> str:
    base = version.split("-", 1)[0]
    parts = base.split(".")
    if len(parts) > 4 or any(not part.isdigit() for part in parts):
        raise ValueError(f"unsupported release version: {version}")
    return ".".join((parts + ["0"] * 4)[:4])


def copy_file(source: Path, destination: Path) -> None:
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, destination)


def run_json(command: list[str]) -> dict:
    result = subprocess.run(command, check=True, capture_output=True, text=True)
    return json.loads(result.stdout)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--version", required=True)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--launcher", type=Path, required=True)
    parser.add_argument("--webview2-loader", type=Path, required=True)
    parser.add_argument("--installer-compiler", type=Path, required=True)
    parser.add_argument("--installer-verifier", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path)
    parser.add_argument("--signing-key", type=Path, default=ROOT / ".cache/release/appwrap-release.key")
    parser.add_argument("--overwrite", action="store_true")
    args = parser.parse_args()

    version = args.version
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?", version):
        raise ValueError(f"invalid semantic version: {version}")
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())
    workspace_version = workspace["workspace"]["package"]["version"]
    tauri = json.loads((ROOT / "src-tauri/tauri.conf.json").read_text())
    if version != workspace_version or version != tauri["version"]:
        raise ValueError(
            f"version mismatch: requested {version}, Cargo {workspace_version}, Tauri {tauri['version']}"
        )

    runtime = args.runtime.resolve()
    launcher = args.launcher.resolve()
    loader = args.webview2_loader.resolve()
    compiler = args.installer_compiler.resolve()
    verifier = args.installer_verifier.resolve()
    for path in (runtime, launcher, loader, compiler, verifier):
        if not path.is_file():
            raise FileNotFoundError(path)

    output = (args.output_dir or ROOT / "artifacts/release" / f"v{version}").resolve()
    if output.exists():
        if not args.overwrite:
            raise FileExistsError(f"output exists: {output}")
        shutil.rmtree(output)
    output.mkdir(parents=True)
    staging = output / ".staging"
    payload = staging / "payload"
    portable = staging / "portable" / "AppWrapPortable"
    payload.mkdir(parents=True)
    portable.mkdir(parents=True)

    common_files: list[tuple[str, Path]] = [
        ("AppWrap.exe", runtime),
        ("WebView2Loader.dll", loader),
        ("LICENSE", ROOT / "LICENSE"),
        ("README.md", ROOT / "README.md"),
        ("SOURCE-AVAILABILITY.md", ROOT / "SOURCE-AVAILABILITY.md"),
        ("THIRD-PARTY-NOTICES.md", ROOT / "THIRD-PARTY-NOTICES.md"),
    ]
    for document in sorted((ROOT / "docs").glob("*.md")):
        common_files.append((f"Docs/{document.name}", document))
    for example in sorted((ROOT / "ui/examples").glob("*.toml")):
        common_files.append((f"Examples/{example.name}", example))

    for relative, source in common_files:
        copy_file(source, payload / relative)
    copy_file(ROOT / "ui/icons/128x128.png", payload / "assets/icon.png")

    file_entries = []
    for relative, _ in sorted(common_files):
        file_entries.extend(
            [
                "[[files]]",
                f"source = {toml_string(relative)}",
                f"destination = {toml_string('{app}/' + relative)}",
                'component = "core"',
                "executable = " + ("true" if relative == "AppWrap.exe" else "false"),
                "",
            ]
        )
    installer_template = (ROOT / "packaging/AppWrap-Installer.toml").read_text()
    installer_manifest = installer_template.replace("@VERSION@", version).replace(
        "@FILES@", "\n".join(file_entries).rstrip()
    )
    manifest_path = staging / "AppWrap-Installer.toml"
    manifest_path.write_text(installer_manifest)

    setup_name = f"AppWrap-v{version}-x64-Setup.exe"
    setup_path = output / setup_name
    args.signing_key.parent.mkdir(parents=True, exist_ok=True)
    compile_result = run_json(
        [
            str(compiler),
            str(manifest_path),
            str(payload),
            str(setup_path),
            str(runtime),
            str(args.signing_key),
            "release",
        ]
    )
    build_record = Path(compile_result["build_record"])
    if not build_record.is_file():
        raise FileNotFoundError(build_record)
    build_record_name = f"AppWrap-v{version}-x64-Setup.build.json"
    saved_build_record = output / build_record_name
    if build_record != saved_build_record:
        copy_file(build_record, saved_build_record)
        build_record.unlink()

    public_key_name = "release-public-key.txt"
    public_key_path = output / public_key_name
    public_key_path.write_text(compile_result["public_key"] + "\n")
    public_key_line = compile_result["public_key"].splitlines()[0]
    (portable / "App").mkdir(parents=True, exist_ok=True)
    (portable / "App/TrustedReleaseKey.txt").write_text(public_key_line + "\n")

    inspection = run_json([str(verifier), str(setup_path), compile_result["public_key"]])
    if not inspection.get("trusted"):
        raise RuntimeError("installer signature verification failed")
    if inspection["runtime_hash"] != sha256(runtime):
        raise RuntimeError("installer runtime hash does not match the reviewed runtime")
    if inspection["archive_hash"] != compile_result["archive_sha256"]:
        raise RuntimeError("installer archive hash does not match the compiler record")
    payload_runtime = inspection["files"].get("payload/app/AppWrap.exe")
    if not payload_runtime or payload_runtime["sha256"] != sha256(runtime):
        raise RuntimeError("installer payload does not contain the reviewed AppWrap runtime")
    inspection["compile"] = compile_result
    inspection["authenticode"] = "not applied; embedded Ed25519 overlay signature verified"
    inspection["windows_execution"] = "not performed by this packaging script"
    inspection_name = "installer-inspection.json"
    inspection_path = output / inspection_name
    inspection_path.write_text(json.dumps(inspection, indent=2) + "\n")

    # PortableApps.com-format package layout.
    copy_file(launcher, portable / "AppWrapPortable.exe")
    for relative, source in common_files:
        destination = portable / "App" / relative
        if relative == "AppWrap.exe":
            destination = portable / "App" / "AppWrap.exe"
        copy_file(source, destination)
    appinfo = (ROOT / "packaging/AppWrap-Portable-AppInfo.ini").read_text()
    appinfo = appinfo.replace("@VERSION@", version).replace(
        "@PACKAGE_VERSION@", package_version(version)
    )
    (portable / "AppInfo").mkdir(parents=True, exist_ok=True)
    (portable / "AppInfo/appinfo.ini").write_text(appinfo)
    copy_file(ROOT / "ui/icons/icon.ico", portable / "AppInfo/appicon.ico")
    (portable / "AppInfo/Launcher").mkdir(parents=True, exist_ok=True)
    copy_file(
        ROOT / "packaging/AppWrap-Portable-Launcher.ini",
        portable / "AppInfo/Launcher/AppWrapPortable.ini",
    )
    source_root = portable / "Other/Source/AppWrapPortable"
    copy_file(ROOT / "LICENSE", source_root / "LICENSE")
    copy_file(ROOT / "crates/portable-launcher/Cargo.toml", source_root / "Cargo.toml")
    copy_file(ROOT / "crates/portable-launcher/src/main.rs", source_root / "src/main.rs")
    copy_file(ROOT / "crates/portable-launcher/README.md", source_root / "README.md")
    (portable / "Data").mkdir(parents=True, exist_ok=True)
    (portable / "Other/Help").mkdir(parents=True, exist_ok=True)
    for document in sorted((ROOT / "docs").glob("*.md")):
        copy_file(document, portable / "Other/Help" / document.name)

    metadata = configparser.ConfigParser(interpolation=None)
    metadata.read_string(appinfo)
    if metadata["Format"]["Type"] != "PortableApps.comFormat":
        raise RuntimeError("invalid PortableApps.com format metadata")
    if metadata["Details"]["AppID"] != "AppWrapPortable":
        raise RuntimeError("invalid PortableApps.com AppID")
    if metadata["Version"]["PackageVersion"] != package_version(version):
        raise RuntimeError("invalid PortableApps.com package version")
    if not (portable / metadata["Control"]["Start"]).is_file():
        raise RuntimeError("PortableApps.com start executable is missing")
    for required in (portable / "App/AppWrap.exe", portable / "App/WebView2Loader.dll"):
        if not required.is_file():
            raise RuntimeError(f"missing portable payload: {required}")

    portable_files = [
        (str(path.relative_to(portable)), path)
        for path in portable.rglob("*")
        if path.is_file() and path.name != "package-SHA256SUMS.txt"
    ]
    package_sums = portable / "package-SHA256SUMS.txt"
    package_sums.write_text(
        "".join(f"{sha256(path)}  {name}\n" for name, path in sorted(portable_files))
    )
    portable_files.append((package_sums.name, package_sums))
    portable_name = f"AppWrap-v{version}-x64-Portable.zip"
    portable_zip = output / portable_name
    write_zip(
        portable_zip,
        [(f"AppWrapPortable/{name}", path) for name, path in portable_files],
        [f"AppWrapPortable/{name}" for name in ("Data", "Other/Help", "Other/Source")],
    )

    notes = (ROOT / "packaging/RELEASE-NOTES.md").read_text().replace("@VERSION@", version)
    notes_name = "RELEASE-NOTES.md"
    notes_path = output / notes_name
    notes_path.write_text(notes)

    release_assets = [
        (setup_name, setup_path),
        (build_record_name, saved_build_record),
        (portable_name, portable_zip),
        (public_key_name, public_key_path),
        (notes_name, notes_path),
        (inspection_name, inspection_path),
    ]
    sums_name = "SHA256SUMS.txt"
    sums_path = output / sums_name
    sums_path.write_text("".join(f"{sha256(path)}  {name}\n" for name, path in release_assets))
    release_assets.append((sums_name, sums_path))

    release_name = f"AppWrap-v{version}-x64-Release.zip"
    release_zip = output / release_name
    write_zip(release_zip, release_assets)

    external_sums_name = f"SHA256SUMS-v{version}.txt"
    external_sums = output / external_sums_name
    external_sums.write_text(
        "".join(
            f"{sha256(path)}  {name}\n"
            for name, path in [
                (release_name, release_zip),
                (setup_name, setup_path),
                (portable_name, portable_zip),
            ]
        )
    )

    shutil.rmtree(staging)
    summary = {
        "version": version,
        "output": str(output),
        "installer": {"name": setup_name, "bytes": setup_path.stat().st_size, "sha256": sha256(setup_path)},
        "portable": {"name": portable_name, "bytes": portable_zip.stat().st_size, "sha256": sha256(portable_zip)},
        "release": {"name": release_name, "bytes": release_zip.stat().st_size, "sha256": sha256(release_zip)},
        "checksums": external_sums_name,
        "public_key": compile_result["public_key"],
        "authenticode": False,
        "windows_execution": False,
    }
    print(json.dumps(summary, indent=2))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError, json.JSONDecodeError) as error:
        print(f"error: {error}", file=sys.stderr)
        raise SystemExit(1)
