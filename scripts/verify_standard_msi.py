"""Read back a staged AppWrap MSI without installing or executing its payload."""
import subprocess
import tempfile
from pathlib import Path
from xml.etree import ElementTree as ET

import build_standard_msi as author


def verify(wix: Path, package: Path, expected: dict) -> dict:
    if expected.get("msi") != package.name or expected.get("msi_sha256") != author.sha256(package):
        raise ValueError("MSI build receipt does not match these bytes.")
    if expected.get("wix_launcher_sha256") != author.sha256(wix):
        raise ValueError("MSI verifier is not the pinned build tool.")
    namespaces = {"w": author.NS}
    prohibited = (
        "CustomAction", "Binary", "CustomTable", "ServiceInstall", "ServiceControl",
        "RemoveFile", "MoveFile", "DuplicateFile", "Environment", "IniFile",
        "RemoveRegistryKey", "RemoveRegistryValue", "RegistryKey",
    )
    with tempfile.TemporaryDirectory(prefix="appwrap-msi-inspect-") as scratch:
        root = Path(scratch)
        printed = root / "inspect.wxs"
        readback = root / "cabinet"
        subprocess.run(
            [wix, "msi", "decompile", "-x", readback, "-out", printed, package],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True, timeout=120,
        )
        tree = ET.parse(printed)
        p = tree.find("w:Package", namespaces)
        if p is None or any((
            p.get("Name") != "AppWrap", p.get("Version") != expected.get("version"),
            p.get("ProductCode") != expected.get("product_code"),
            p.get("UpgradeCode") != expected.get("upgrade_code"),
            p.get("Scope") != "perUser",
        )):
            raise ValueError("Unexpected MSI product identity or scope.")
        if any(tree.findall(".//w:" + name, namespaces) for name in prohibited):
            raise ValueError("MSI has a prohibited installer operation or extra binary.")
        registry = tree.findall(".//w:RegistryValue", namespaces)
        if any(row.get("Root") != "HKCU" or row.get("Key") != r"Software\AppWrap\StudioMsi" for row in registry):
            raise ValueError("MSI writes outside its private current-user registry key.")
        shortcuts = tree.findall(".//w:Shortcut", namespaces)
        if {(s.get("Directory"), s.get("Target")) for s in shortcuts} != {
            ("ProgramMenuFolder", "[AppWrapMsiFolder]AppWrap.exe"),
            ("DesktopFolder", "[AppWrapMsiFolder]AppWrap.exe"),
        } or len(shortcuts) != 2:
            raise ValueError("MSI shortcuts differ from the two approved entries.")
        if {f.get("Directory") for f in tree.findall(".//w:RemoveFolder", namespaces)} != set(author.DIR_IDS.values()):
            raise ValueError("MSI empty-folder cleanup outside the expected inventory.")
        expected_paths = expected.get("payload_sha256")
        if not isinstance(expected_paths, dict) or not expected_paths:
            raise ValueError("Missing MSI payload manifest.")
        author.wix_payload(expected_paths)
        files = tree.findall(".//w:File", namespaces)
        by_id = {row.get("Id"): row for row in files}
        if len(files) != len(expected_paths) or len(by_id) != len(files):
            raise ValueError("MSI file table does not match the payload inventory.")
        for relative, digest in expected_paths.items():
            identity = "StudioExe" if relative == author.RUNTIME else author.source_id(relative, "File")
            row = by_id.get(identity)
            if row is None or (row.get("Name") or row.get("ShortName")) != Path(relative).name:
                raise ValueError(f"Unexpected MSI file-table entry: {relative}")
            if author.sha256(readback / "File" / identity) != digest:
                raise ValueError(f"MSI embedded file hash differs: {relative}")
        if set(by_id) != {item.name for item in (readback / "File").iterdir()}:
            raise ValueError("MSI cabinet contains unexpected entries.")
        if author.sha256(package) != expected["msi_sha256"]:
            raise ValueError("MSI changed during verification.")
    return {
        "productCode": expected["product_code"],
        "upgradeCode": expected["upgrade_code"],
        "scope": "per-user",
        "runtimeSha256": expected_paths[author.RUNTIME],
        "webview2LoaderSha256": expected_paths[author.LOADER],
        "payloadFileCount": len(expected_paths),
        "payloadReadbackVerified": True,
    }
