#!/usr/bin/env python3
"""Stage reviewed AppWrap package bytes; do not run or publish any installer."""

from __future__ import annotations

import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import stat
import subprocess
import sys

from verify_standard_msi import verify as verify_msi


ASSET_LIMIT = 512 * 1024 * 1024
RECORD_LIMIT = 1024 * 1024
HEX32 = re.compile(r"[0-9a-f]{64}")
COMMIT = re.compile(r"[0-9a-f]{40}")
VERSION = re.compile(r"(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})")
RUN = re.compile(r"[1-9][0-9]{0,19}")


def identity(version: str, source: str, run: str, attempt: int) -> None:
    match = VERSION.fullmatch(version)
    if not match or any(int(part) > 65535 for part in match.groups()):
        raise ValueError("expected an exact, numeric release version with three fields")
    if not COMMIT.fullmatch(source) or source == "0" * 40:
        raise ValueError("expected a full reviewed Git commit")
    if not RUN.fullmatch(run) or attempt != 1:
        raise ValueError("expected the first attempt of an exact staging run")


def is_unlinked(info: object) -> bool:
    return not (getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT)


def directory(path: Path) -> None:
    info = path.lstat()
    if not stat.S_ISDIR(info.st_mode) or not is_unlinked(info):
        raise ValueError("expected a regular staging directory")


def check_file(path: Path, limit: int, *, require_single_link: bool = True) -> int:
    info = path.lstat()
    if (
        not stat.S_ISREG(info.st_mode)
        or not is_unlinked(info)
        or (require_single_link and info.st_nlink != 1)
        or not 0 < info.st_size <= limit
    ):
        raise ValueError(f"invalid staged file: {path.name}")
    return info.st_size


def read_record(path: Path) -> bytes:
    check_file(path, RECORD_LIMIT)
    with path.open("rb") as stream:
        data = stream.read(RECORD_LIMIT + 1)
    if not 0 < len(data) <= RECORD_LIMIT:
        raise ValueError(f"invalid packaging record: {path.name}")
    return data


def unique_record(pairs: list[tuple[str, object]]) -> dict:
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate field in a packaging record")
        result[key] = value
    return result


def record(data: bytes) -> dict:
    parsed = json.loads(data, object_pairs_hook=unique_record)
    if not isinstance(parsed, dict):
        raise ValueError("expected a packaging record object")
    return parsed


def hex_digest(text: object, error: str) -> str:
    if not isinstance(text, str) or not HEX32.fullmatch(text):
        raise ValueError(error)
    return text


def asset(path: Path) -> dict:
    size = check_file(path, ASSET_LIMIT)
    with path.open("rb") as stream:
        digest = sha256()
        count = 0
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            count += len(chunk)
            if count > size:
                raise ValueError("staged asset grew during verification")
            digest.update(chunk)
    if count != size:
        raise ValueError("staged asset changed during verification")
    return {"name": path.name, "bytes": size, "sha256": digest.hexdigest()}


def verify_overlay(verifier: Path, package: Path, key: str) -> dict:
    """Run the selected build verifier on data, never the Setup itself."""
    result = subprocess.run(
        [str(verifier.resolve()), str(package.resolve()), key],
        capture_output=True,
        timeout=180,
        check=False,
    )
    if result.returncode != 0 or not 0 < len(result.stdout) <= RECORD_LIMIT:
        raise ValueError(f"archive verifier rejected {package.name}")
    result = record(result.stdout)
    if result.get("trusted") is not True or result.get("public_key") != key:
        raise ValueError(f"compiler key did not verify {package.name}")
    return {
        field: hex_digest(result.get(field), f"invalid {field} from archive verifier")
        for field in ("runtime_hash", "archive_hash", "manifest_hash")
    }


def verification_markdown(receipt: dict) -> str:
    files = receipt["assets"]
    run_url = receipt["run"]["url"]
    source_url = "https://github.com/SeanShaffer88/AppWrap/commit/" + receipt["sourceCommit"]
    key = receipt["ed25519PublicKey"]
    is_msi = "verifiedMsi" in receipt
    key_title = "Sample Setup" if is_msi else "Setup and Sample Setup"
    key_target = "Sample Setup" if is_msi else "Setup or Sample Setup"
    sums = "".join(f"- `{f['name']}`: `{f['sha256']}`\n" for f in files)
    return (
        f"## Verify AppWrap v{receipt['version']}\n\n"
        f"Source: [reviewed commit]({source_url}). Build: [staging run]({run_url}), attempt 1.\n\n"
        "Compare the SHA-256 of each download with its value below.\n\n"
        f"{sums}\n"
        f"**Ed25519 public key for {key_title}**\n\n"
        f"```text\n{key}\n```\n\n"
        "Get this key from a trusted source outside the installer, such as verified "
        f"notes for this exact build. In {key_target}, select "
        "**Check the publisher signature** and enter the key. Do not use a key "
        "copied from the file you want to check.\n\n"
        "The key is for this staging run. It does not prove a continuing publisher "
        "identity or a Windows Authenticode signature. For the PortableApps installer, "
        "compare its SHA-256. Staging does not publish a release or verify native installation.\n"
        + ("The standard MSI uses Windows Installer. Verify its SHA-256; the Sample key does not apply to it.\n"
           if is_msi else "")
    )


def stage(
    *, version: str, source: str, run: str, attempt: int, package_dir: Path,
    output: Path, verifier: Path, msi_dir: Path | None = None, wix: Path | None = None,
) -> dict:
    identity(version, source, run, attempt)
    directory(package_dir)
    directory(output.parent)
    check_file(verifier, ASSET_LIMIT, require_single_link=False)
    start = f"AppWrap-v{version}-x64-"
    if tuple(map(int, version.split("."))) >= (1, 14, 0) and not msi_dir:
        raise ValueError("AppWrap 1.14.0 and later require the standard MSI. No EXE fallback.")
    if bool(msi_dir) != bool(wix):
        raise ValueError("MSI staging requires both the MSI build directory and the pinned WiX tool.")
    if msi_dir:
        directory(msi_dir)
        check_file(wix, ASSET_LIMIT, require_single_link=False)
    names = (start + ("Setup.msi" if msi_dir else "Setup.exe"),
             start + "Portable.paf.exe", start + "Sample-Setup.exe")
    origins = [(msi_dir or package_dir) / names[0], *(package_dir / name for name in names[1:])]

    value = read_record(package_dir / "release-public-key.txt")
    if not re.fullmatch(rb"[0-9a-f]{64}\r?\n", value):
        raise ValueError("compiler did not return one Ed25519 public key")
    key = value.strip().decode("ascii")
    paf_record = record(read_record(package_dir / "portable-inspection.json"))
    originals = [asset(path) for path in origins]
    if msi_dir:
        msi_record = record(read_record(msi_dir / "build-receipt.json"))
        if (msi_record.get("packaging_source") != source or msi_record.get("version") != version
                or msi_record.get("msi") != names[0] or msi_record.get("msi_sha256") != originals[0]["sha256"]
                or msi_record.get("architecture") != "x64" or msi_record.get("scope") != "per-user"):
            raise ValueError("MSI receipt did not bind the exact supported package to the reviewed source.")
    if paf_record.get("app_id") != "AppWrapPortable" or paf_record.get("paf") != originals[1]:
        raise ValueError("PortableApps inspection did not record the exact package")
    banner = paf_record.get("custom_left_pane_banner")
    icon = paf_record.get("setup_icon")
    if not isinstance(banner, dict) or not isinstance(icon, dict):
        raise ValueError("PortableApps inspection did not verify the banner and icon")
    banner_digest = hex_digest(banner.get("sha256"), "invalid inspected PAF banner hash")
    icon_digest = hex_digest(icon.get("sha256"), "invalid inspected PAF icon hash")
    files = paf_record.get("verified_files")
    if (
        banner.get("embedded_sha256") != banner_digest
        or icon.get("verified_pe_icon_sizes") != [16, 32]
        or not isinstance(files, dict)
        or files.get("App/AppInfo/appicon.ico") != icon_digest
        or files.get("Other/Source/PortableApps.comInstaller.ico") != icon_digest
    ):
        raise ValueError("PortableApps banner or icon does not match the verified input")
    launcher_digest = hex_digest(files.get("AppWrapPortable.exe"), "invalid portable launcher hash")
    portable_runtime = hex_digest(files.get("App/AppWrap.exe"), "invalid portable runtime hash")

    # A distinct, empty output ensures unrelated logs, package ZIPs, and private
    # key files cannot enter the allowlisted stage. Upload only after success.
    output.mkdir(mode=0o700)
    for origin, source_file in zip(origins, originals, strict=True):
        name = source_file["name"]
        dst = output / name
        with origin.open("rb") as src, dst.open("xb") as sink:
            # Bound the copy to known bytes plus one, even if a source changed.
            remaining = source_file["bytes"] + 1
            while remaining:
                data = src.read(min(remaining, 1024 * 1024))
                if not data:
                    break
                sink.write(data)
                remaining -= len(data)
        if asset(dst) != source_file:
            raise ValueError(f"copied asset differs: {name}")

    if msi_dir:
        managed = verify_msi(wix.resolve(), (output / names[0]).resolve(), msi_record)
        standard_runtime = managed["runtimeSha256"]
        portable_loader = hex_digest(files.get("App/WebView2Loader.dll"), "invalid portable WebView2 loader hash")
        if managed["webview2LoaderSha256"] != portable_loader:
            raise ValueError("Standard MSI and PortableApps do not share one WebView2 loader.")
        overlays = {}
    else:
        setup = verify_overlay(verifier, output / names[0], key)
        standard_runtime = setup["runtime_hash"]
        overlays = {"setup": setup}
    sample = verify_overlay(verifier, output / names[2], key)
    if standard_runtime != portable_runtime or sample["runtime_hash"] != portable_runtime:
        raise ValueError("Setup, Sample, and PortableApps do not share one runtime")
    if [asset(output / name) for name in names] != originals:
        raise ValueError("an asset changed after the archive verifier ran")
    receipt = {
        "schemaVersion": 2 if msi_dir else 1,
        "purpose": "release-staging-only",
        "version": version,
        "sourceCommit": source,
        "run": {"id": run, "attempt": attempt, "url": f"https://github.com/SeanShaffer88/AppWrap/actions/runs/{run}"},
        "assets": originals,
        "ed25519PublicKey": key,
        "verifiedOverlays": overlays | {"sample": sample},
        "portableInspection": {
            "appId": "AppWrapPortable",
            "launcherSha256": launcher_digest,
            "runtimeSha256": portable_runtime,
            "bannerSha256": banner_digest,
            "iconSha256": icon_digest,
        },
        "authenticodeVerified": False,
        "nativeWindowsTested": False,
    }
    if msi_dir:
        receipt["verifiedMsi"] = managed
    (output / "release-public-key.txt").write_text(key + "\n", encoding="ascii", newline="\n")
    (output / "release-verification.md").write_text(
        verification_markdown(receipt), encoding="utf-8", newline="\n"
    )
    (output / "stage-receipt.json").write_text(
        json.dumps(receipt, indent=2) + "\n", encoding="utf-8", newline="\n"
    )
    return receipt


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--source", required=True)
    parser.add_argument("--run", required=True)
    parser.add_argument("--attempt", type=int, required=True)
    parser.add_argument("--package-dir", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--verifier", type=Path, required=True)
    parser.add_argument("--msi-dir", type=Path, help="separately built standard AppWrap MSI, never an EXE")
    parser.add_argument("--wix", type=Path, help="the pinned WiX tool that built the MSI")
    try:
        stage(**vars(parser.parse_args()))
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"Cannot stage release: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
