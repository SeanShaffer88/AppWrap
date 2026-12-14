"""Read back a staged AppWrap MSI without installing or executing its payload."""
from contextlib import ExitStack
import ctypes as c
import subprocess
import tempfile
from pathlib import Path
from xml.etree import ElementTree as ET

import build_standard_msi as author


def native_facts(package: Path) -> dict:
    # These are Windows Installer read-only database calls, not an MSI session.
    api = c.WinDLL("msi.dll", winmode=0x800)  # LOAD_LIBRARY_SEARCH_SYSTEM32

    def method(name, result, *args):
        call = getattr(api, name)
        call.restype, call.argtypes = result, args
        return call

    uint, integer, pointer, string = c.c_uint, c.c_int, c.c_void_p, c.c_wchar_p
    out = c.POINTER(uint)
    open_db = method("MsiOpenDatabaseW", uint, string, pointer, out)
    open_view = method("MsiDatabaseOpenViewW", uint, uint, string, out)
    execute = method("MsiViewExecute", uint, uint, uint)
    fetch = method("MsiViewFetch", uint, uint, out)
    text_value = method("MsiRecordGetStringW", uint, uint, uint, string, out)
    int_value = method("MsiRecordGetInteger", integer, uint, uint)
    summary_info = method("MsiGetSummaryInformationW", uint, uint, string, uint, out)
    summary_value = method("MsiSummaryInfoGetPropertyW", uint, uint, uint, out, pointer, pointer, string, out)
    close = method("MsiCloseHandle", uint, uint)

    def check(error):
        if error:
            raise ValueError(f"Windows Installer could not read the package database (error {error}).")

    def handle(stack, command, *arguments):
        result = uint()
        check(command(*arguments, c.byref(result)))
        stack.callback(close, result)
        return result

    def get_text(record, field):
        value, size = c.create_unicode_buffer(512), uint(512)
        check(text_value(record, field, value, c.byref(size)))
        return value.value

    with ExitStack() as outer:
        db = handle(outer, open_db, str(package), None)

        def rows(query, columns):
            with ExitStack() as inner:
                view = handle(inner, open_view, db, query)
                check(execute(view, 0))
                while True:
                    row = uint()
                    result = fetch(view, c.byref(row))
                    if result == 259:  # ERROR_NO_MORE_ITEMS
                        break
                    check(result)
                    try:
                        yield tuple(call(row, i) for i, call in enumerate(columns, 1))
                    finally:
                        close(row)

        summary = handle(outer, summary_info, db, None, 0)
        value, size, kind = c.create_unicode_buffer(512), uint(512), uint()
        check(summary_value(summary, 7, c.byref(kind), None, None, value, c.byref(size)))
        actions = dict(rows("SELECT Action, Sequence FROM InstallExecuteSequence", (get_text, int_value)))
        tables = {name for (name,) in rows("SELECT Name FROM _Tables", (get_text,))}
        removals = list(rows("SELECT FileName, DirProperty, InstallMode FROM RemoveFile", (get_text, get_text, int_value)))

    if (not value.value.startswith("x64;")
            or tables & {"CustomAction", "Binary", "EmbeddedUI", "ServiceInstall", "ServiceControl",
                         "MoveFile", "DuplicateFile", "Environment", "IniFile", "RemoveRegistry"}
            or not all(0 < actions.get(name, 0) < actions.get("LaunchConditions", 0)
                       for name in ("AppSearch", "FindRelatedProducts"))
            or not 0 < actions.get("InstallInitialize", 0) < actions.get("InstallExecute", 0)
                       < actions.get("RemoveExistingProducts", 0)
                       < actions.get("InstallFinalize", 0)
            or len(removals) != len(author.DIR_IDS)
            or set(removals) != {("", directory, 2) for directory in author.DIR_IDS.values()}):
        raise ValueError("MSI native architecture, actions, or cleanup tables are not allowed.")
    return {"template": value.value, "installExecuteSequence": actions["InstallExecute"],
            "removeExistingProductsSequence": actions["RemoveExistingProducts"]}


def verify(wix: Path, package: Path, expected: dict) -> dict:
    if expected.get("msi") != package.name or expected.get("msi_sha256") != author.sha256(package):
        raise ValueError("MSI build receipt does not match these bytes.")
    if expected.get("wix_launcher_sha256") != author.sha256(wix):
        raise ValueError("MSI verifier is not the pinned build tool.")
    facts = native_facts(package)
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
        directory = p.find("w:StandardDirectory[@Id='LocalAppDataFolder']/w:Directory[@Id='AppWrapMsiFolder']", namespaces)
        if directory is None or directory.get("Name") != "AppWrap Studio":
            raise ValueError("MSI does not use the fixed private LocalAppData folder.")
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
        "nativeTables": facts,
    }
