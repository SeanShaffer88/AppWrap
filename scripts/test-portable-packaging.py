#!/usr/bin/env python3
"""Fast checks for the reviewed PortableApps.com package inputs."""

from __future__ import annotations

import configparser
import hashlib
import struct
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read_ini(path: Path) -> configparser.ConfigParser:
    parser = configparser.ConfigParser(interpolation=None)
    parser.read_string(path.read_text(encoding="utf-8-sig"))
    return parser


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


class PortablePackagingTests(unittest.TestCase):
    def test_appinfo_is_a_complete_format_3_9_package(self) -> None:
        appinfo = read_ini(ROOT / "packaging/AppWrap-Portable-AppInfo.ini")
        self.assertEqual(appinfo["Format"]["Type"], "PortableApps.comFormat")
        self.assertEqual(appinfo["Format"]["Version"], "3.9")
        self.assertEqual(appinfo["Details"]["AppID"], "AppWrapPortable")
        self.assertEqual(appinfo["Details"]["Category"], "Development")
        self.assertEqual(appinfo["Control"]["Start"], "AppWrapPortable.exe")
        self.assertEqual(appinfo["Control"]["BaseAppID"], "NOT-NEEDED")
        self.assertNotIn("ExtractIcon", appinfo["Control"])
        self.assertNotIn("ExtractName", appinfo["Control"])
        self.assertNotIn("EULAVersion", appinfo["License"])
        self.assertNotIn("UsesDotNetVersion", appinfo["Dependencies"])
        self.assertNotIn("RequiresPortableApp", appinfo["Dependencies"])
        self.assertEqual(appinfo["Dependencies"]["Requires64bitOS"], "yes")
        self.assertEqual(appinfo["Dependencies"]["RequiresAdmin"], "no")

    def test_upgrade_preserves_data_and_includes_installer_source(self) -> None:
        installer = read_ini(ROOT / "packaging/AppWrap-Portable-Installer.ini")
        self.assertEqual(installer["MainDirectories"]["RemoveAppDirectory"], "true")
        self.assertEqual(installer["MainDirectories"]["RemoveDataDirectory"], "false")
        self.assertEqual(installer["MainDirectories"]["RemoveOtherDirectory"], "true")
        self.assertEqual(installer["Source"]["IncludeInstallerSource"], "true")
        self.assertEqual(installer["Languages"]["ENGLISH"], "true")

    def test_custom_banner_has_the_required_nsis_dimensions(self) -> None:
        banner = ROOT / "packaging/AppWrap-Portable-Banner.bmp"
        header = banner.read_bytes()[:30]
        self.assertEqual(header[:2], b"BM")
        self.assertEqual(struct.unpack_from("<ii", header, 18), (328, 628))
        self.assertNotEqual(
            sha256(banner),
            "ee13539f3d66cc0592942ea1a4c35d8fd9af67b1a7f272d0d791931e6e9ce4eb",
            "the custom banner must not be the stock PortableApps.com artwork",
        )

    def test_portableapps_icon_sizes_are_present(self) -> None:
        for size in (16, 32, 75, 128, 256):
            with self.subTest(size=size):
                path = ROOT / f"ui/icons/appicon_{size}.png"
                header = path.read_bytes()[:24]
                self.assertEqual(header[:8], b"\x89PNG\r\n\x1a\n")
                self.assertEqual(struct.unpack(">II", header[16:24]), (size, size))

    def test_launcher_uses_the_new_icon_and_has_a_256px_image(self) -> None:
        launcher_icon = ROOT / "crates/portable-launcher/icon.ico"
        self.assertEqual(sha256(launcher_icon), sha256(ROOT / "ui/icons/icon.ico"))
        data = launcher_icon.read_bytes()
        reserved, image_type, count = struct.unpack_from("<HHH", data, 0)
        self.assertEqual((reserved, image_type), (0, 1))
        self.assertGreaterEqual(count, 6)
        sizes = []
        for index in range(count):
            width, height, _, _, _, _, _, _ = struct.unpack_from("<BBBBHHII", data, 6 + index * 16)
            sizes.append((width or 256, height or 256))
        self.assertIn((256, 256), sizes)
        self.assertIn("@ICON@", (ROOT / "crates/portable-launcher/windows.rc").read_text())
        self.assertIn('join("icon.ico")', (ROOT / "crates/portable-launcher/build.rs").read_text())

    def test_paf_build_checks_icon_resources_in_both_executables(self) -> None:
        packager = (ROOT / "scripts/package_release.py").read_text()
        self.assertIn('setup_icon = tool_copy / "App/installer/PortableApps.comInstaller.ico"', packager)
        self.assertIn("copy_file(menu_icon, setup_icon)", packager)
        self.assertIn('"Other/Source/PortableApps.comInstaller.ico": setup_icon', packager)
        self.assertIn("require_embedded_icon(portable_paf, menu_icon)", packager)
        self.assertIn('require_embedded_icon(verification / "AppWrapPortable.exe", menu_icon)', packager)

    def test_help_source_and_license_are_packaged(self) -> None:
        self.assertTrue((ROOT / "packaging/AppWrap-Portable-help.html").is_file())
        self.assertIn("Data", (ROOT / "packaging/AppWrap-Portable-help.html").read_text())
        license_text = (ROOT / "packaging/PortableApps.comInstaller-LICENSE.txt").read_text()
        self.assertIn("GNU GENERAL PUBLIC LICENSE", license_text)
        self.assertIn("Version 2", license_text)

    def test_release_workflow_publishes_paf_instead_of_zip(self) -> None:
        workflow = (ROOT / ".github/workflows/release-v1.13.0.yml").read_text()
        self.assertIn("AppWrap-v1.13.0-x64-Portable.paf.exe", workflow)
        self.assertNotIn("AppWrap-v1.13.0-x64-Portable.zip", workflow)
        self.assertIn("--paf-tool", workflow)
        self.assertIn("test-portable-launcher.ps1", workflow)

    def test_release_workflow_publishes_three_assets_including_sample(self) -> None:
        workflow = (ROOT / ".github/workflows/release-v1.13.0.yml").read_text()
        for name in (
            "AppWrap-v1.13.0-x64-Setup.exe",
            "AppWrap-v1.13.0-x64-Portable.paf.exe",
            "AppWrap-v1.13.0-x64-Sample-Setup.exe",
        ):
            self.assertIn(name, workflow)
        self.assertIn("Publish exactly three assets", workflow)
        self.assertIn("sample-installer-inspection.json", workflow)

    def test_sample_demonstration_installer_manifest_is_inert_and_valid(self) -> None:
        manifest_path = ROOT / "packaging/sample/AppWrap-Sample-Installer.toml"
        manifest = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
        self.assertEqual(manifest["package"]["id"], "appwrap-sample")
        # Keep the demo within the runtime's supported current-user removal root.
        self.assertEqual(manifest["install"]["default_scope"], "per_user")
        self.assertEqual(manifest["install"]["default_dir"], r"{localappdata}\Programs\{app.id}")
        self.assertTrue(manifest["package"]["license"]["require_acceptance"])
        self.assertEqual(manifest["package"]["license"]["file"], "LICENSE.txt")
        components = {component["id"]: component for component in manifest["components"]}
        self.assertEqual(set(components), {"core", "extras"})
        self.assertTrue(components["core"]["required"])
        self.assertFalse(components["extras"]["required"])
        self.assertEqual(components["extras"]["depends_on"], ["core"])
        finish_types = [action["type"] for action in manifest["install"]["finish"]]
        self.assertIn("open_folder", finish_types)
        self.assertIn("open_url", finish_types)
        # The sample must be inert: text-only payload, no executables, no actions.
        for entry in manifest["files"]:
            self.assertFalse(entry.get("executable", False))
            self.assertTrue((ROOT / "packaging/sample/payload" / entry["source"]).is_file())
        self.assertNotIn("actions", manifest)
        self.assertNotIn("shortcuts", manifest.get("install", {}))
        self.assertNotIn("plugins", manifest)

    def test_packager_builds_signs_and_verifies_sample(self) -> None:
        packager = (ROOT / "scripts/package_release.py").read_text()
        self.assertIn("sample-installer-inspection.json", packager)
        self.assertIn("AppWrap-v{version}-x64-Sample-Setup.exe", packager)
        self.assertIn("packaging/sample/AppWrap-Sample-Installer.toml", packager)
        self.assertIn('sample_inspection.get("trusted")', packager)
        self.assertIn('sample_inspection["runtime_hash"] != sha256(runtime)', packager)

    def test_packager_places_metadata_under_app_appinfo(self) -> None:
        packager = (ROOT / "scripts/package_release.py").read_text()
        self.assertIn('appinfo_path = portable / "App/AppInfo/appinfo.ini"', packager)
        self.assertIn('portable / "App/AppInfo/installer.ini"', packager)
        self.assertIn('portable / f"App/AppInfo/appicon_{size}.png"', packager)
        self.assertIn('portable / "App/AppInfo/Launcher/AppWrapPortable.ini"', packager)
        self.assertNotIn('portable / "AppInfo/', packager)

    def test_packager_verifies_embedded_banner_and_official_tool(self) -> None:
        packager = (ROOT / "scripts/package_release.py").read_text()
        self.assertIn('PAF_INSTALLER_VERSION = "3.9.26"', packager)
        self.assertIn(
            'PAF_INSTALLER_SHA256 = "819cf1edd6203255804125849ef2444e431624c42d9d44daff2cb135ba3f26aa"',
            packager,
        )
        self.assertIn("$PLUGINSDIR/modern-wizard.bmp", packager)
        self.assertIn("embedded_banner_hash != custom_banner_hash", packager)
        self.assertIn("PortableApps.comInstaller.nsi", packager)


if __name__ == "__main__":
    unittest.main(verbosity=2)
