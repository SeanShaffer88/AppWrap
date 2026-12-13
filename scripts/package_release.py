#!/usr/bin/env python3
"""Build AppWrap's setup installer and a real PortableApps.com .paf.exe package."""

from __future__ import annotations

import argparse
import base64
import configparser
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tomllib
import zipfile
from pathlib import Path

from verify_windows_icon import require_embedded_icon

ROOT = Path(__file__).resolve().parents[1]
ZIP_TIMESTAMP = (2026, 12, 7, 0, 0, 0)
PAF_INSTALLER_VERSION = "3.9.26"
PAF_INSTALLER_SHA256 = "819cf1edd6203255804125849ef2444e431624c42d9d44daff2cb135ba3f26aa"
PORTABLE_APP_ID = "AppWrapPortable"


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


def decode_text(path: Path) -> str:
    data = path.read_bytes()
    if data.startswith((b"\xff\xfe", b"\xfe\xff")):
        return data.decode("utf-16")
    if len(data) > 1 and data[1::2].count(0) > max(1, len(data) // 8):
        return data.decode("utf-16-le")
    return data.decode("utf-8-sig")


def read_ini(path: Path) -> configparser.ConfigParser:
    parser = configparser.ConfigParser(interpolation=None)
    parser.read_string(decode_text(path))
    return parser


def find_seven_zip(explicit: Path | None) -> str:
    if explicit:
        resolved = str(explicit.resolve())
        if not Path(resolved).is_file():
            raise FileNotFoundError(resolved)
        return resolved
    for command in ("7z", "7z.exe"):
        found = shutil.which(command)
        if found:
            return found
    candidates = [
        Path(os.environ.get("ProgramFiles", "")) / "7-Zip/7z.exe",
        Path(os.environ.get("ProgramFiles(x86)", "")) / "7-Zip/7z.exe",
    ]
    for candidate in candidates:
        if candidate.is_file():
            return str(candidate)
    raise RuntimeError("7-Zip was not found; pass --seven-zip so the generated PAF can be inspected safely")


def verify_pe(path: Path) -> dict:
    data = path.read_bytes()[:8192]
    if len(data) < 0x40 or data[:2] != b"MZ":
        raise RuntimeError(f"not a Windows executable: {path}")
    pe_offset = struct.unpack_from("<I", data, 0x3C)[0]
    if pe_offset + 26 > len(data) or data[pe_offset : pe_offset + 4] != b"PE\0\0":
        raise RuntimeError(f"missing PE signature: {path}")
    machine = struct.unpack_from("<H", data, pe_offset + 4)[0]
    optional_size = struct.unpack_from("<H", data, pe_offset + 20)[0]
    optional = pe_offset + 24
    if optional + optional_size > len(data) or optional_size < 70:
        raise RuntimeError(f"truncated PE optional header: {path}")
    magic = struct.unpack_from("<H", data, optional)[0]
    subsystem = struct.unpack_from("<H", data, optional + 68)[0]
    if magic not in (0x10B, 0x20B) or subsystem != 2:
        raise RuntimeError(f"PortableApps installer must be a Windows GUI PE: {path}")
    return {"machine": f"0x{machine:04x}", "optional_header_magic": f"0x{magic:03x}", "subsystem": subsystem}


def windows_version_info(path: Path) -> dict:
    escaped = str(path).replace("'", "''")
    script = (
        "$item = Get-Item -LiteralPath '" + escaped + "'; "
        "$info = $item.VersionInfo; "
        "[ordered]@{fileVersion=$info.FileVersion; productVersion=$info.ProductVersion; "
        "fileDescription=$info.FileDescription; productName=$info.ProductName; "
        "originalFilename=$info.OriginalFilename} | ConvertTo-Json -Compress"
    )
    encoded = base64.b64encode(script.encode("utf-16-le")).decode("ascii")
    result = subprocess.run(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-EncodedCommand", encoded],
        check=True,
        capture_output=True,
        text=True,
    )
    return json.loads(result.stdout)


def png_size(path: Path) -> tuple[int, int]:
    with path.open("rb") as stream:
        header = stream.read(24)
    if header[:8] != b"\x89PNG\r\n\x1a\n":
        raise RuntimeError(f"not a PNG icon: {path}")
    return struct.unpack(">II", header[16:24])


def build_portable_paf(
    portable: Path,
    staging: Path,
    output: Path,
    version: str,
    paf_tool: Path,
    seven_zip: str,
) -> tuple[Path, dict]:
    tool_root = paf_tool.resolve()
    receipt_path = tool_root / "paf-tool-receipt.json"
    if not receipt_path.is_file():
        raise FileNotFoundError(f"missing official installer receipt: {receipt_path}; run scripts/prepare_paf_installer.ps1")
    receipt = json.loads(receipt_path.read_text(encoding="utf-8-sig"))
    if receipt.get("version") != PAF_INSTALLER_VERSION or receipt.get("packageSha256") != PAF_INSTALLER_SHA256:
        raise RuntimeError("the PortableApps.com Installer receipt does not match the reviewed official release")
    for relative in (
        "PortableApps.comInstaller.exe",
        "App/installer/PortableApps.comInstaller.nsi",
        "App/installer/PortableApps.comInstaller.bmp",
        "App/installer/PortableApps.comInstaller.ico",
        "App/nsis/makensis.exe",
    ):
        if not (tool_root / relative).is_file():
            raise FileNotFoundError(tool_root / relative)

    banner = ROOT / "packaging/AppWrap-Portable-Banner.bmp"
    if not banner.is_file():
        raise FileNotFoundError(banner)
    with banner.open("rb") as stream:
        banner_header = stream.read(30)
    if banner_header[:2] != b"BM":
        raise RuntimeError("custom installer banner must be a Windows BMP")
    banner_width, banner_height = struct.unpack_from("<ii", banner_header, 18)
    if (banner_width, banner_height) != (328, 628):
        raise RuntimeError(f"custom installer banner must be 328x628, got {banner_width}x{banner_height}")

    tool_copy = staging / "paf-tool"
    shutil.copytree(tool_root, tool_copy)
    original_banner = tool_copy / "App/installer/PortableApps.comInstaller.bmp"
    original_banner_hash = sha256(original_banner)
    copy_file(banner, original_banner)
    custom_banner_hash = sha256(original_banner)
    if custom_banner_hash == original_banner_hash:
        raise RuntimeError("custom installer banner did not replace the official left-pane image")

    # The pinned wizard copies this file into Other/Source. The generated
    # NSIS script uses it as the PE icon; AppInfo/appicon.ico alone only
    # supplies the platform menu. Change the private copy, not the tool.
    setup_icon = tool_copy / "App/installer/PortableApps.comInstaller.ico"
    menu_icon = portable / "App/AppInfo/appicon.ico"
    original_icon_hash = sha256(setup_icon)
    copy_file(menu_icon, setup_icon)
    setup_icon_hash = sha256(setup_icon)
    if setup_icon_hash != sha256(menu_icon):
        raise RuntimeError("PAF setup and menu icons do not match")

    expected_generated = portable.parent / f"{PORTABLE_APP_ID}_{version}_English.paf.exe"
    if expected_generated.exists():
        expected_generated.unlink()
    command = [str(tool_copy / "PortableApps.comInstaller.exe"), str(portable)]
    print(f"Creating PortableApps.com installer with verified tool {PAF_INSTALLER_VERSION}...")
    result = subprocess.run(
        command,
        cwd=tool_copy,
        capture_output=True,
        text=True,
        errors="replace",
        timeout=900,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    )
    build_log = result.stdout + result.stderr
    (output / "portable-paf-build.log").write_text(build_log, encoding="utf-8")
    compiler_log = tool_copy / "Data/PortableApps.comInstallerLog.txt"
    if compiler_log.is_file():
        shutil.copy2(compiler_log, output / "portable-paf-compiler.log")
        if "ERROR:" in decode_text(compiler_log).upper():
            raise RuntimeError("PortableApps.com Installer reported an error; see portable-paf-compiler.log")
    if result.returncode != 0:
        raise RuntimeError(f"PortableApps.com Installer exited with {result.returncode}; see portable-paf-build.log")
    if not expected_generated.is_file() or expected_generated.stat().st_size < 100_000:
        raise RuntimeError(f"PortableApps.com Installer did not create the expected PAF: {expected_generated}")

    portable_name = f"AppWrap-v{version}-x64-Portable.paf.exe"
    portable_paf = output / portable_name
    copy_file(expected_generated, portable_paf)
    pe = verify_pe(portable_paf)
    require_embedded_icon(portable_paf, menu_icon)
    version_info = windows_version_info(portable_paf)
    if version_info.get("productName") != "AppWrap Portable":
        raise RuntimeError(f"unexpected PAF product identity: {version_info}")
    if not str(version_info.get("fileVersion", "")).startswith(version.split("-", 1)[0]):
        raise RuntimeError(f"unexpected PAF file version: {version_info}")

    verification = staging / "paf-verification"
    extract = subprocess.run(
        [seven_zip, "x", "-y", f"-o{verification}", str(portable_paf)],
        capture_output=True,
        text=True,
        errors="replace",
        timeout=900,
    )
    (output / "portable-paf-inspection.log").write_text(extract.stdout + extract.stderr, encoding="utf-8")
    if extract.returncode != 0:
        raise RuntimeError("7-Zip could not inspect the generated PAF; see portable-paf-inspection.log")

    embedded_banner = verification / "$PLUGINSDIR/modern-wizard.bmp"
    if not embedded_banner.is_file():
        raise RuntimeError("generated PAF does not contain the NSIS welcome/finish left-pane bitmap")
    embedded_banner_hash = sha256(embedded_banner)
    if embedded_banner_hash != custom_banner_hash:
        raise RuntimeError("generated PAF did not embed the custom AppWrap left-pane banner")

    required_files = {
        "AppWrapPortable.exe": portable / "AppWrapPortable.exe",
        "App/AppWrap.exe": portable / "App/AppWrap.exe",
        "App/WebView2Loader.dll": portable / "App/WebView2Loader.dll",
        "App/AppInfo/appinfo.ini": portable / "App/AppInfo/appinfo.ini",
        "App/AppInfo/appicon.ico": portable / "App/AppInfo/appicon.ico",
        "Other/Source/AppWrap-Portable-Banner.bmp": portable / "Other/Source/AppWrap-Portable-Banner.bmp",
        "Other/Source/PortableApps.comInstaller.bmp": portable / "Other/Source/PortableApps.comInstaller.bmp",
        "Other/Source/PortableApps.comInstaller.ico": setup_icon,
        "Other/Source/PortableApps.comInstaller.nsi": portable / "Other/Source/PortableApps.comInstaller.nsi",
        "Other/Source/PortableApps.comInstaller-LICENSE.txt": portable / "Other/Source/PortableApps.comInstaller-LICENSE.txt",
        "help.html": portable / "help.html",
    }
    verified_files = {}
    for relative, source in required_files.items():
        archived = verification / relative
        if not archived.is_file():
            raise RuntimeError(f"generated PAF is missing {relative}")
        source_hash = sha256(source)
        if sha256(archived) != source_hash:
            raise RuntimeError(f"generated PAF content does not match the reviewed package: {relative}")
        verified_files[relative] = source_hash

    require_embedded_icon(verification / "AppWrapPortable.exe", menu_icon)
    archived_info = read_ini(verification / "App/AppInfo/appinfo.ini")
    if archived_info["Details"]["AppID"] != PORTABLE_APP_ID:
        raise RuntimeError("generated PAF contains the wrong PortableApps.com AppID")
    if archived_info["Control"]["Start"] != "AppWrapPortable.exe":
        raise RuntimeError("generated PAF contains the wrong portable start executable")
    archived_installer_info = read_ini(verification / "App/AppInfo/installer.ini")
    if archived_installer_info["MainDirectories"]["RemoveDataDirectory"] != "false":
        raise RuntimeError("generated PAF would not preserve portable Data on upgrade")
    if archived_installer_info["Source"]["IncludeInstallerSource"] != "true":
        raise RuntimeError("generated PAF is missing the GPL installer Corresponding Source")
    installer_source = decode_text(verification / "Other/Source/PortableApps.comInstaller.nsi")
    if f'!define PORTABLEAPPSINSTALLERVERSION "{PAF_INSTALLER_VERSION}.0"' not in installer_source:
        raise RuntimeError("generated PAF does not contain the reviewed official installer source version")
    if sha256(verification / "Other/Source/PortableApps.comInstaller.bmp") != custom_banner_hash:
        raise RuntimeError("generated PAF installer source does not contain the custom banner artwork")
    icon_sizes = {}
    for size in (16, 32, 75, 128, 256):
        relative = f"App/AppInfo/appicon_{size}.png"
        archived_icon = verification / relative
        if not archived_icon.is_file():
            raise RuntimeError(f"generated PAF is missing {relative}")
        actual = png_size(archived_icon)
        if actual != (size, size):
            raise RuntimeError(f"invalid PortableApps.com icon {relative}: {actual}")
        icon_sizes[str(size)] = list(actual)

    inspection = {
        "format": "PortableApps.com Format 3.9",
        "app_id": PORTABLE_APP_ID,
        "paf": {"name": portable_name, "bytes": portable_paf.stat().st_size, "sha256": sha256(portable_paf)},
        "pe": pe,
        "version_info": version_info,
        "installer_tool": receipt,
        "custom_left_pane_banner": {
            "source": "packaging/AppWrap-Portable-Banner.bmp",
            "width": banner_width,
            "height": banner_height,
            "sha256": custom_banner_hash,
            "original_official_banner_sha256": original_banner_hash,
            "embedded_nsis_member": "$PLUGINSDIR/modern-wizard.bmp",
            "embedded_sha256": embedded_banner_hash,
        },
        "setup_icon": {
            "source": "App/AppInfo/appicon.ico",
            "original_official_icon_sha256": original_icon_hash,
            "sha256": setup_icon_hash,
            "archive_source": "Other/Source/PortableApps.comInstaller.ico",
            "verified_pe_icon_sizes": [16, 32],
        },
        "verified_files": verified_files,
        "icon_sizes": icon_sizes,
        "inspection_method": "inert 7-Zip extraction and hash comparison; PAF GUI was not executed",
        "launcher_lifecycle_test": "scripts/test-portable-launcher.ps1",
        "authenticode": "not applied",
    }
    return portable_paf, inspection


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--version", required=True)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--launcher", type=Path, required=True)
    parser.add_argument("--webview2-loader", type=Path, required=True)
    parser.add_argument("--installer-compiler", type=Path, required=True)
    parser.add_argument("--installer-verifier", type=Path, required=True)
    parser.add_argument("--paf-tool", type=Path, required=True, help="verified PortableApps.com Installer root")
    parser.add_argument("--seven-zip", type=Path)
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
    paf_tool = args.paf_tool.resolve()
    seven_zip = find_seven_zip(args.seven_zip)
    for path in (runtime, launcher, loader, compiler, verifier):
        if not path.is_file():
            raise FileNotFoundError(path)
    if not paf_tool.is_dir():
        raise FileNotFoundError(paf_tool)

    output = (args.output_dir or ROOT / "artifacts/release" / f"v{version}").resolve()
    if output.exists():
        if not args.overwrite:
            raise FileExistsError(f"output exists: {output}")
        shutil.rmtree(output)
    output.mkdir(parents=True)
    staging = output / ".staging"
    payload = staging / "payload"
    portable = staging / "portable/AppWrapPortable"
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

    # Sample demonstration installer: same compiler, runtime, and signing key
    # as the Setup, but an inert four-file payload that exercises the generated
    # installer UI (license, components, finish pages).
    sample_payload = staging / "sample-payload"
    sample_payload.mkdir(parents=True)
    sample_files = [
        ("Sample.txt", ROOT / "packaging/sample/payload/Sample.txt"),
        ("README.txt", ROOT / "packaging/sample/payload/README.txt"),
        ("LICENSE.txt", ROOT / "packaging/sample/payload/LICENSE.txt"),
        ("Extras.txt", ROOT / "packaging/sample/payload/Extras.txt"),
    ]
    for relative, source in sample_files:
        copy_file(source, sample_payload / relative)
    copy_file(ROOT / "ui/icons/128x128.png", sample_payload / "assets/icon.png")
    sample_manifest = staging / "AppWrap-Sample-Installer.toml"
    copy_file(ROOT / "packaging/sample/AppWrap-Sample-Installer.toml", sample_manifest)
    sample_name = f"AppWrap-v{version}-x64-Sample-Setup.exe"
    sample_path = output / sample_name
    sample_result = run_json(
        [
            str(compiler),
            str(sample_manifest),
            str(sample_payload),
            str(sample_path),
            str(runtime),
            str(args.signing_key),
            "release",
        ]
    )
    sample_record = Path(sample_result["build_record"])
    sample_record_name = f"AppWrap-v{version}-x64-Sample-Setup.build.json"
    saved_sample_record = output / sample_record_name
    if sample_record != saved_sample_record:
        copy_file(sample_record, saved_sample_record)
        sample_record.unlink()
    sample_inspection = run_json([str(verifier), str(sample_path), sample_result["public_key"]])
    if not sample_inspection.get("trusted"):
        raise RuntimeError("sample installer signature verification failed")
    if sample_inspection["runtime_hash"] != sha256(runtime):
        raise RuntimeError("sample installer runtime hash does not match the reviewed runtime")
    if sample_inspection["archive_hash"] != sample_result["archive_sha256"]:
        raise RuntimeError("sample installer archive hash does not match the compiler record")
    sample_inspection["compile"] = sample_result
    sample_inspection["authenticode"] = "not applied; embedded Ed25519 overlay signature verified"
    sample_inspection["windows_execution"] = "not performed by this packaging script"
    sample_inspection_name = "sample-installer-inspection.json"
    sample_inspection_path = output / sample_inspection_name
    sample_inspection_path.write_text(json.dumps(sample_inspection, indent=2) + "\n")

    # PortableApps.com-format package layout.
    copy_file(launcher, portable / "AppWrapPortable.exe")
    for relative, source in common_files:
        copy_file(source, portable / "App" / relative)
    appinfo = (ROOT / "packaging/AppWrap-Portable-AppInfo.ini").read_text()
    appinfo = appinfo.replace("@VERSION@", version).replace("@PACKAGE_VERSION@", package_version(version))
    appinfo_path = portable / "App/AppInfo/appinfo.ini"
    appinfo_path.parent.mkdir(parents=True, exist_ok=True)
    appinfo_path.write_text(appinfo)
    copy_file(ROOT / "packaging/AppWrap-Portable-Installer.ini", portable / "App/AppInfo/installer.ini")
    copy_file(ROOT / "ui/icons/icon.ico", portable / "App/AppInfo/appicon.ico")
    for size in (16, 32, 75, 128, 256):
        copy_file(ROOT / f"ui/icons/appicon_{size}.png", portable / f"App/AppInfo/appicon_{size}.png")
    (portable / "App/AppInfo/Launcher").mkdir(parents=True, exist_ok=True)
    copy_file(
        ROOT / "packaging/AppWrap-Portable-Launcher.ini",
        portable / "App/AppInfo/Launcher/AppWrapPortable.ini",
    )
    copy_file(ROOT / "packaging/AppWrap-Portable-help.html", portable / "help.html")

    source_root = portable / "Other/Source/AppWrapPortable"
    for source in sorted((ROOT / "crates/portable-launcher").rglob("*")):
        if source.is_file() and "target" not in source.parts:
            copy_file(source, source_root / source.relative_to(ROOT / "crates/portable-launcher"))
    copy_file(ROOT / "packaging/AppWrap-Portable-Banner.bmp", portable / "Other/Source/AppWrap-Portable-Banner.bmp")
    copy_file(
        ROOT / "packaging/PortableApps.comInstaller-LICENSE.txt",
        portable / "Other/Source/PortableApps.comInstaller-LICENSE.txt",
    )
    source_notice = (
        "# AppWrap Portable launcher source\n\n"
        "This directory contains the MIT-licensed AppWrap portable launcher source. "
        "Build it in the AppWrap repository at the release tag so workspace dependencies are available.\n\n"
        "The PortableApps.com Installer 3.9.26 left-pane image and icon were replaced. "
        "The package icon matches App/AppInfo/appicon.ico. The left-pane image came from "
        "`AppWrap-Portable-Banner.bmp` for this package. The installer code was not modified. "
        "The installer portions are GPL-2.0-or-later; see `PortableApps.comInstaller-LICENSE.txt` "
        "and the official PortableApps.com Installer source included by the packaging tool.\n"
    )
    (portable / "Other/Source/README.txt").write_text(source_notice)

    (portable / "Data").mkdir(parents=True, exist_ok=True)
    (portable / "Other/Help").mkdir(parents=True, exist_ok=True)
    for document in sorted((ROOT / "docs").glob("*.md")):
        copy_file(document, portable / "Other/Help" / document.name)

    metadata = read_ini(appinfo_path)
    if metadata["Format"]["Type"] != "PortableApps.comFormat" or metadata["Format"]["Version"] != "3.9":
        raise RuntimeError("invalid PortableApps.com format metadata")
    if metadata["Details"]["AppID"] != PORTABLE_APP_ID:
        raise RuntimeError("invalid PortableApps.com AppID")
    if metadata["Version"]["PackageVersion"] != package_version(version):
        raise RuntimeError("invalid PortableApps.com package version")
    if not (portable / metadata["Control"]["Start"]).is_file():
        raise RuntimeError("PortableApps.com start executable is missing")
    for required in (portable / "App/AppWrap.exe", portable / "App/WebView2Loader.dll"):
        if not required.is_file():
            raise RuntimeError(f"missing portable payload: {required}")

    portable_paf, portable_inspection = build_portable_paf(
        portable, staging, output, version, paf_tool, seven_zip
    )
    portable_inspection_name = "portable-inspection.json"
    portable_inspection_path = output / portable_inspection_name
    portable_inspection_path.write_text(json.dumps(portable_inspection, indent=2) + "\n")

    # Keep a deterministic ZIP as a local inspection/convenience artifact. The
    # published portable deliverable is the verified .paf.exe above.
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
        (portable_paf.name, portable_paf),
        (sample_name, sample_path),
        (sample_record_name, saved_sample_record),
        (portable_name, portable_zip),
        (public_key_name, public_key_path),
        (notes_name, notes_path),
        (inspection_name, inspection_path),
        (sample_inspection_name, sample_inspection_path),
        (portable_inspection_name, portable_inspection_path),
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
                (portable_paf.name, portable_paf),
                (sample_name, sample_path),
            ]
        )
    )

    shutil.rmtree(staging)
    summary = {
        "version": version,
        "output": str(output),
        "installer": {"name": setup_name, "bytes": setup_path.stat().st_size, "sha256": sha256(setup_path)},
        "portable": {
            "name": portable_paf.name,
            "bytes": portable_paf.stat().st_size,
            "sha256": sha256(portable_paf),
            "format": "PortableApps.com .paf.exe",
        },
        "sample": {
            "name": sample_name,
            "bytes": sample_path.stat().st_size,
            "sha256": sha256(sample_path),
            "purpose": "demonstration of the generated installer UI",
        },
        "portable_zip_local": {
            "name": portable_name,
            "bytes": portable_zip.stat().st_size,
            "sha256": sha256(portable_zip),
        },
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
    except (
        OSError,
        ValueError,
        RuntimeError,
        KeyError,
        UnicodeError,
        configparser.Error,
        subprocess.SubprocessError,
        json.JSONDecodeError,
    ) as error:
        print(f"error: {error}", file=sys.stderr)
        raise SystemExit(1)
