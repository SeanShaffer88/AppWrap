"""Build the AppWrap Studio distribution MSI, not an AppWrap-generated installer."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import tomllib
import uuid
from xml.etree import ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
WXS = ROOT / "packaging/AppWrap-Standard.wxs"
NS = "http://wixtoolset.org/schemas/v4/wxs"
ET.register_namespace("", NS)
PRODUCT_UPGRADE_CODE = uuid.UUID("865b9e61-26d8-4688-b889-1bd8e46d88a1")
COMPONENT_NAMESPACE = uuid.UUID("55aa29b1-ace3-497d-9c47-150c80f524ee")
INSTALL_PATH = "[ProgramFiles64Folder]AppWrap Studio"
DIR_IDS = {
    ".": "AppWrapMsiFolder",
    "Docs": "AppWrapDocs",
    "Examples": "AppWrapExamples",
    "assets": "AppWrapAssets",
}
RUNTIME = "AppWrap.exe"
LOADER = "WebView2Loader.dll"


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def regular_file(path):
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or getattr(info, "st_file_attributes", 0) & 0x400:
        raise ValueError(f"Expected a plain file, not a link or reparse point: {path}")


def pinned_file(path, expected):
    regular_file(path)
    if not re.fullmatch(r"[0-9a-fA-F]{64}", expected) or sha256(path) != expected.lower():
        raise ValueError(f"SHA-256 mismatch: {path.name}")
    return path


def require_x64(path, dll):
    with path.open("rb") as source:
        dos = source.read(64)
        if len(dos) == 64 and dos[:2] == b"MZ":
            source.seek(struct.unpack_from("<I", dos, 60)[0])
            pe = source.read(26)
            if (
                len(pe) == 26
                and pe[:4] == b"PE\0\0"
                and struct.unpack_from("<H", pe, 4)[0] == 0x8664
                and struct.unpack_from("<H", pe, 24)[0] == 0x20B
                and bool(struct.unpack_from("<H", pe, 22)[0] & 0x2000) == dll
            ):
                return
    raise ValueError(f"Expected an x64 PE32+ {'DLL' if dll else 'executable'}: {path.name}")


def version_number(value):
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", value):
        raise ValueError("Use three numeric fields and no prerelease suffix for AppWrap MSI.")
    major, minor, patch = (int(part) for part in value.split("."))
    if major > 255 or minor > 255 or patch > 65535:
        raise ValueError("Version exceeds Windows Installer numeric field limits.")
    return value


def guid(namespace, label):
    return "{" + str(uuid.uuid5(namespace, label)).upper() + "}"


def source_id(path, prefix):
    return prefix + hashlib.sha256(path.casefold().encode("ascii")).hexdigest()[:24]


def node(parent, local, **attrs):
    return ET.SubElement(parent, f"{{{NS}}}{local}", attrs)


def file_conflict(parent, identity, directory, filename, registry_marker):
    name = "AWFOUND_" + identity.upper()
    owner = "AWOWNER_" + identity.upper()
    existing = node(parent, "Property", Id=owner, Secure="yes")
    node(
        existing, "RegistrySearch", Id="FindOwner" + identity, Root="HKCU",
        Bitness="always64", Key=r"Software\AppWrap\StudioMsi", Name=registry_marker, Type="raw",
    )
    prop = node(parent, "Property", Id=name, Secure="yes")
    search = node(prop, "DirectorySearch", Id="Find" + identity, Path=directory, Depth="0")
    node(search, "FileSearch", Name=filename)
    node(
        parent,
        "Launch",
        Condition=f'Installed OR (WIX_UPGRADE_DETECTED AND {owner} = "#1") OR NOT {name}',
        Message="A file already uses an AppWrap MSI path. Back up or move the conflict "
        "before installing. This package will not overwrite it.",
    )


def wix_payload(relative_paths):
    tree = ET.Element(f"{{{NS}}}Wix")
    fragment = node(tree, "Fragment")
    group = node(fragment, "ComponentGroup", Id="AppWrapManagedPayload")
    used = set()
    cleanup = set()
    for raw in sorted(relative_paths, key=str.casefold):
        path = Path(raw)
        parent = path.parent.as_posix()
        if (
            not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*(?:/[A-Za-z0-9][A-Za-z0-9._-]*)?", raw)
            or parent not in DIR_IDS
            or raw.casefold() in used
        ):
            raise ValueError(f"Not a unique managed payload path: {raw}")
        used.add(raw.casefold())
        cid = source_id(raw, "Managed")
        fid = "StudioExe" if raw == RUNTIME else source_id(raw, "File")
        component = node(
            group, "Component", Id=cid, Directory=DIR_IDS[parent],
            Guid=guid(COMPONENT_NAMESPACE, raw.casefold()), Bitness="always64",
        )
        node(component, "File", Id=fid, Name=path.name, Source="payload\\" + raw.replace("/", "\\"))
        node(
            component, "RegistryValue", Root="HKCU", Key=r"Software\AppWrap\StudioMsi",
            Name=cid, Type="integer", Value="1", KeyPath="yes",
        )
        if parent not in cleanup:
            cleanup.add(parent)
            node(component, "RemoveFolder", Id="RemoveEmpty" + DIR_IDS[parent], On="uninstall")
        directory = INSTALL_PATH + ("\\" + parent if parent != "." else "")
        file_conflict(fragment, fid, directory, path.name, cid)

    for location, marker in (("ProgramMenuFolder", "StartMenuShortcut"), ("DesktopFolder", "DesktopShortcut")):
        file_conflict(fragment, location, f"[{location}]", "AppWrap Studio.lnk", marker)
    ET.indent(tree)
    return ET.ElementTree(tree)


def approved_payload(runtime, loader):
    files = {
        RUNTIME: runtime,
        LOADER: loader,
        "assets/icon.png": ROOT / "ui/icons/128x128.png",
        **{name: ROOT / name for name in (
            "LICENSE", "README.md", "SOURCE-AVAILABILITY.md", "THIRD-PARTY-NOTICES.md"
        )},
    }
    for output, relative, pattern in (
        ("Docs", "docs", "*.md"),
        ("Examples", "ui/examples", "*.toml"),
    ):
        for source in sorted((ROOT / relative).glob(pattern)):
            files[f"{output}/{source.name}"] = source
    for source in files.values():
        regular_file(source)
    return files


def run(*args):
    return subprocess.run(args, check=True, capture_output=True, text=True).stdout.strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("wix", "runtime", "webview2-loader", "out-dir"):
        parser.add_argument("--" + name, type=Path, required=True)
    for name in ("wix-sha256", "runtime-sha256", "webview2-loader-sha256", "source"):
        parser.add_argument("--" + name, required=True)
    args = parser.parse_args()
    try:
        if not re.fullmatch(r"[0-9a-f]{40}", args.source):
            raise ValueError("Specify the complete Git commit for the packaging source.")
        if args.source != run("git", "-C", ROOT, "rev-parse", "HEAD"):
            raise ValueError("Packaging source does not match --source.")
        if run("git", "-C", ROOT, "status", "--porcelain", "--untracked-files=all"):
            raise ValueError("Build from a clean packaging worktree.")
        version = version_number(tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"])
        if json.loads((ROOT / "src-tauri/tauri.conf.json").read_text(encoding="utf-8"))["version"] != version:
            raise ValueError("Cargo and Tauri version do not agree.")
        wix = pinned_file(args.wix.resolve(strict=True), args.wix_sha256)
        runtime = pinned_file(args.runtime.absolute(), args.runtime_sha256)
        loader = pinned_file(args.webview2_loader.absolute(), args.webview2_loader_sha256)
        require_x64(runtime, False)
        require_x64(loader, True)
        files = approved_payload(runtime, loader)
        fragment = wix_payload(files)
        output = args.out_dir.resolve()
        if output.is_relative_to(ROOT):
            raise ValueError("Put the MSI build in a new folder outside the source worktree.")
        output.mkdir(parents=True, exist_ok=False)
        staging = output / "inputs"
        for name, original in files.items():
            dest = staging / "payload" / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(original, dest)
        pinned_file(staging / "payload" / RUNTIME, args.runtime_sha256)
        pinned_file(staging / "payload" / LOADER, args.webview2_loader_sha256)
        shutil.copyfile(ROOT / "ui/icons/icon.ico", staging / "msi-icon.ico")
        manifest = {name: sha256(staging / "payload" / name) for name in sorted(files)}
        generated = staging / "Payload.wxs"
        fragment.write(generated, encoding="utf-8", xml_declaration=True)
        msi = output / f"AppWrap-v{version}-x64-Setup.msi"
        product_code = guid(PRODUCT_UPGRADE_CODE, version)
        tool_version = run(wix, "--version")
        result = subprocess.run(
            [wix, "build", "-arch", "x64", "-b", staging, "-d", f"AppVersion={version}",
             "-d", f"ProductCode={product_code}", "-out", msi, WXS, generated],
            check=False, capture_output=True, text=True, cwd=output,
        )
        (output / "wix-build.log").write_text(result.stdout + result.stderr, encoding="utf-8")
        result.check_returncode()
        if result.stdout:
            print(result.stdout, end="")
        receipt = {
            "version": version,
            "packaging_source": args.source,
            "product_code": product_code,
            "upgrade_code": "{" + str(PRODUCT_UPGRADE_CODE).upper() + "}",
            "architecture": "x64",
            "scope": "per-user",
            "tool_version": tool_version,
            "wix_launcher_sha256": sha256(wix),
            "package_definition_sha256": sha256(WXS),
            "generated_definition_sha256": sha256(generated),
            "payload_sha256": manifest,
            "msi": msi.name,
            "msi_sha256": sha256(msi),
            "native_test": "not performed by this builder",
        }
        (output / "build-receipt.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
        print(f"{receipt['msi_sha256']}  {msi}")
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        parser.exit(1, f"AppWrap MSI build failed: {exc}\n")


if __name__ == "__main__":
    main()
