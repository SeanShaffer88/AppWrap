"""Build the optional interactive Studio wrapper around a verified standard MSI."""
import argparse
import ctypes as c
import json
import mmap
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
from xml.etree import ElementTree as ET

import build_standard_msi as author
from verify_standard_msi import verify
from verify_windows_icon import require_embedded_icon

TARGET = "x86_64-pc-windows-msvc"


def read_record(path):
    author.regular_file(path)
    if path.stat().st_size > 1 << 20:
        raise ValueError("Setup input receipt is too large.")
    record = json.loads(path.read_text(encoding="utf-8-sig"))
    if not isinstance(record, dict):
        raise ValueError("Expected a JSON receipt.")
    return record


def check_window_resources(exe):
    """Inspect PE resources as data only. Windows must bind TaskDialogIndirect before main."""
    require_embedded_icon(exe, author.ROOT / "ui/icons/icon.ico")
    kernel = c.WinDLL("kernel32", use_last_error=True)
    ptr = c.c_void_p
    for name, args, result in (
        ("LoadLibraryExW", [c.c_wchar_p, ptr, c.c_ulong], ptr),
        ("FindResourceW", [ptr, ptr, ptr], ptr),
        ("SizeofResource", [ptr, ptr], c.c_ulong),
        ("LoadResource", [ptr, ptr], ptr),
        ("LockResource", [ptr], ptr),
        ("FreeLibrary", [ptr], c.c_int),
    ):
        fn = getattr(kernel, name)
        fn.argtypes, fn.restype = args, result
    module = kernel.LoadLibraryExW(str(exe), None, 0x60)
    if not module:
        raise c.WinError(c.get_last_error())
    try:
        manifest = kernel.FindResourceW(module, 1, 24)  # process manifest, RT_MANIFEST
        size = kernel.SizeofResource(module, manifest) if manifest else 0
        resource = kernel.LoadResource(module, manifest) if 0 < size <= 65536 else None
        address = kernel.LockResource(resource) if resource else None
        if not address:
            raise ValueError("Missing process manifest in ribbon Setup.")
        root = ET.fromstring(c.string_at(address, size).rstrip(b"\0"))
    finally:
        kernel.FreeLibrary(module)
    namespace = {"a": "urn:schemas-microsoft-com:asm.v1", "t": "urn:schemas-microsoft-com:asm.v3"}
    dependencies = root.findall("./a:dependency/a:dependentAssembly/a:assemblyIdentity", namespace)
    levels = root.findall("./t:trustInfo/t:security/t:requestedPrivileges/t:requestedExecutionLevel", namespace)
    if (not any(row.get("name") == "Microsoft.Windows.Common-Controls" and row.get("type") == "win32"
                and row.get("version") == "6.0.0.0" and row.get("publicKeyToken") == "6595b64144ccf1df"
                and row.get("processorArchitecture") in ("*", "amd64") for row in dependencies)
            or len(levels) != 1 or levels[0].get("level") != "asInvoker" or levels[0].get("uiAccess") != "false"):
        raise ValueError("Ribbon Setup requires Common Controls v6 and an asInvoker manifest.")


def package_code(path):
    """Read the exact MSI revision (PID_REVNUMBER) without an installation session."""
    api = c.WinDLL("msi")
    summary = c.c_uint()
    api.MsiGetSummaryInformationW.argtypes = (c.c_uint, c.c_wchar_p, c.c_uint, c.POINTER(c.c_uint))
    api.MsiSummaryInfoGetPropertyW.argtypes = (
        c.c_uint, c.c_uint, c.POINTER(c.c_uint), c.c_void_p, c.c_void_p, c.c_wchar_p, c.POINTER(c.c_uint))
    if api.MsiGetSummaryInformationW(0, str(path), 0, c.byref(summary)):
        raise ValueError("Could not read Windows Installer summary information.")
    try:
        revision = c.create_unicode_buffer(64)
        size = c.c_uint(len(revision))
        kind = c.c_uint()
        if (api.MsiSummaryInfoGetPropertyW(summary, 9, c.byref(kind), None, None, revision, c.byref(size))
                or kind.value != 30 or not re.fullmatch(
                    r"\{[0-9A-Fa-f]{8}(?:-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}\}", revision.value)):
            raise ValueError("The reviewed MSI has no valid Windows Installer package code.")
        return revision.value.upper()
    finally:
        api.MsiCloseHandle(summary)


def approved_msi(args, version):
    if not re.fullmatch(r"[0-9a-f]{40}", args.source):
        raise ValueError("--source must be the reviewed MSI source commit.")
    name = f"AppWrap-v{version}-x64-Setup.msi"
    package = author.pinned_file(args.msi_dir.absolute() / name, args.msi_sha256)
    wix = author.pinned_file(args.wix.absolute(), args.wix_sha256)
    receipt = read_record(package.parent / "build-receipt.json")
    expected = {
        "msi": name,
        "msi_sha256": args.msi_sha256.lower(),
        "wix_launcher_sha256": args.wix_sha256.lower(),
        "packaging_source": args.source,
        "version": version,
        "architecture": "x64",
        "scope": "per-user",
        "product_code": author.guid(author.PRODUCT_UPGRADE_CODE, version),
        "upgrade_code": "{" + str(author.PRODUCT_UPGRADE_CODE).upper() + "}",
    }
    # Stage receipts carry the public package identity separately from the
    # abbreviated payload manifest. Cross-check both before decompilation.
    stage = None
    if "packaging_source" not in receipt:
        stage = read_record(package.parent / "stage-receipt.json")
        asset = {"name": name, "bytes": package.stat().st_size, "sha256": expected["msi_sha256"]}
        if (
            stage.get("sourceCommit") != args.source or receipt.get("source") != args.source
            or stage.get("version") != version or stage.get("schemaVersion") != 2
            or str(stage["run"]["id"]) != str(receipt["stageRunId"])
            or asset not in stage["assets"]
            or any(receipt.get(key) != expected[key] for key in ("version", "product_code"))
            or any(receipt[key] != value for key, value in expected.items() if key in receipt)
        ):
            raise ValueError("Staging receipts do not identify the reviewed MSI.")
        receipt.update(expected)
    elif any(receipt.get(key) != value for key, value in expected.items()):
        raise ValueError("MSI build receipt does not match the reviewed product.")
    result = verify(wix, package, receipt)
    if stage is not None and stage.get("verifiedMsi") != result:
        raise ValueError("Current inspection differs from the staged MSI verification.")
    return package, result


def build(args):
    root = author.ROOT
    version = author.version_number(tomllib.loads(
        (root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"])
    output = args.out_dir.resolve()
    if output.exists() or output.is_relative_to(root):
        raise ValueError("Choose a new output directory outside the source tree.")
    package, facts = approved_msi(args, version)
    digest = args.msi_sha256.lower()
    profile = args.profile
    target_dir = (args.target_dir or root / "target").resolve()
    executable = target_dir / TARGET / ("debug" if profile == "dev" else "release") / "examples/ribbon_setup.exe"
    command = ["cargo", "build", "--locked", "--offline", "-p", "appwrap", "--example", "ribbon_setup",
               "--profile", profile, "--target", TARGET, "--target-dir", str(target_dir)]
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".ribbon-", dir=output.parent) as work:
        staged = Path(work) / package.name
        shutil.copyfile(package, staged)
        author.pinned_file(staged, digest)
        revision = package_code(staged)
        env = dict(os.environ, APPWRAP_SETUP_MSI=str(staged), APPWRAP_SETUP_PACKAGE_CODE=revision,
                   APPWRAP_SETUP_SHA256=digest, APPWRAP_SETUP_PRODUCT=facts["productCode"])
        subprocess.run(command, cwd=root, env=env, check=True)
        author.require_x64(executable, False)
        artifact = Path(work) / "output"
        artifact.mkdir()
        wrapper = artifact / f"AppWrap-v{version}-x64-Ribbon-Setup.exe"
        shutil.copyfile(executable, wrapper)
        check_window_resources(wrapper)
        author.pinned_file(staged, digest)
        with wrapper.open("rb") as binary, mmap.mmap(binary.fileno(), 0, access=mmap.ACCESS_READ) as image:
            if image.find(staged.read_bytes()) < 0 or image.find(digest.encode("ascii")) < 0:
                raise ValueError("Compiled wrapper does not embed the exact reviewed MSI and digest.")
        receipt = {
            "schemaVersion": 1, "version": version, "profile": profile, "target": TARGET,
            "sourceCommit": author.run("git", "-C", root, "rev-parse", "HEAD"),
            "dirtyWorktree": bool(author.run("git", "-C", root, "status", "--porcelain")),
            "cargoLockSha256": author.sha256(root / "Cargo.lock"),
            "rustc": author.run("rustc", "--version"),
            "msi": package.name, "msiSource": args.source, "msiSha256": digest, "packageCode": revision,
            "wixSha256": args.wix_sha256.lower(), "verifiedMsi": facts,
            "wrapper": wrapper.name, "wrapperSha256": author.sha256(wrapper),
            "wrapperBytes": wrapper.stat().st_size, "lifecycleTestedByBuilder": False,
        }
        (artifact / "ribbon-receipt.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
        # Windows refuses an existing directory, including one created during the build.
        artifact.rename(output)
        print(f"{receipt['wrapperSha256']}  {output / wrapper.name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("msi-dir", "wix", "out-dir"):
        parser.add_argument("--" + name, type=Path, required=True)
    for name in ("msi-sha256", "wix-sha256", "source"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--target-dir", type=Path)
    parser.add_argument("--profile", choices=["dev", "release"], default="release")
    try:
        build(parser.parse_args())
    except (OSError, ValueError, TypeError, KeyError, RuntimeError, ET.ParseError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Ribbon Setup build failed: {error}\n")


if __name__ == "__main__":
    main()
