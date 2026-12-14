"""Regression tests for AppWrap MSI authoring; no package execution."""
import unittest
from pathlib import Path
from xml.etree import ElementTree as ET

import build_standard_msi as msi

NS = {"w": msi.NS}


class MsiAuthoring(unittest.TestCase):
    def test_release_version_is_numeric_and_bounded(self):
        self.assertEqual(msi.version_number("1.14.0"), "1.14.0")
        for wrong in ("1.14.0-beta.3", "1.14.0.2", "1.014.0", "256.0.0", "1.256.0", "1.2.65536"):
            with self.subTest(wrong=wrong), self.assertRaises(ValueError):
                msi.version_number(wrong)

    def test_scope_legacy_guard_and_rollback_sequence(self):
        tree = ET.parse(msi.WXS)
        package = tree.find("w:Package", NS)
        self.assertEqual(package.attrib["Scope"], "perUser")
        self.assertIsNotNone(package.find("w:StandardDirectory[@Id='LocalAppDataFolder']/w:Directory[@Id='AppWrapMsiFolder']", NS))
        self.assertEqual(package.attrib["UpgradeCode"], "{" + str(msi.PRODUCT_UPGRADE_CODE).upper() + "}")
        self.assertEqual(package.find("w:MajorUpgrade", NS).attrib["Schedule"], "afterInstallInitialize")
        searches = {(x.attrib["Root"], x.attrib["Bitness"]) for x in package.findall(".//w:RegistrySearch", NS) if x.attrib["Id"].startswith("Legacy")}
        self.assertEqual(searches, {(hive, view) for hive in ("HKCU", "HKLM") for view in ("always32", "always64")})
        build = package.find("w:Property[@Id='AW_OS_BUILD']/w:RegistrySearch", NS)
        self.assertEqual(build.attrib["Name"], "CurrentBuildNumber")
        self.assertEqual(build.attrib["Root"], "HKLM")
        self.assertTrue(any("AW_OS_BUILD" in launch.attrib["Condition"] for launch in package.findall("w:Launch", NS)))
        self.assertEqual(tree.findall(".//w:CustomAction", NS), [])
        self.assertEqual(tree.findall(".//w:RemoveFile", NS), [])
        self.assertEqual({x.attrib["Target"] for x in tree.findall(".//w:Shortcut", NS)}, {"[AppWrapMsiFolder]AppWrap.exe"})

    def test_payload_ids_are_stable_and_exactly_one_file_has_one_keypath(self):
        current = [msi.RUNTIME, msi.LOADER, "Docs/CLI.md", "README.md"]
        changed = ["Docs/NEW.md"] + current

        def inventory(names):
            tree = msi.wix_payload(names)
            result = {}
            for part in tree.findall(".//w:Component", NS):
                files = part.findall("w:File", NS)
                keys = part.findall("w:RegistryValue", NS)
                self.assertEqual(len(files), 1)
                self.assertEqual(len(keys), 1)
                self.assertEqual(keys[0].attrib["Root"], "HKCU")
                self.assertEqual(keys[0].attrib["KeyPath"], "yes")
                result[files[0].attrib["Name"]] = part.attrib["Guid"]
            launches = tree.findall(".//w:Launch", NS)
            self.assertEqual(len(launches), len(names) + 2)
            for launch in launches:
                self.assertIn('WIX_UPGRADE_DETECTED AND AWOWNER_', launch.attrib["Condition"])
                self.assertIn(' = "#1"', launch.attrib["Condition"])
            self.assertEqual(
                {row.attrib["Id"] for row in tree.findall(".//w:RemoveFolder", NS)},
                {"RemoveEmptyAppWrapMsiFolder", "RemoveEmptyAppWrapDocs"},
            )
            self.assertTrue(all(row.attrib["On"] == "uninstall" for row in tree.findall(".//w:RemoveFolder", NS)))
            return result

        baseline = inventory(current)
        newer = inventory(changed)
        self.assertEqual(baseline, {name: newer[name] for name in baseline})
        self.assertNotEqual(msi.guid(msi.PRODUCT_UPGRADE_CODE, "1.14.0"),
                            msi.guid(msi.PRODUCT_UPGRADE_CODE, "1.14.1"))

    def test_payload_rejects_unmanaged_and_duplicate_names(self):
        for cases in (
            ["../keep.txt"], ["Docs/../app.exe"], ["/foreign.txt"], ["Docs/.secret"],
            ["Docs/One.md", "Docs/ONE.md"], ["Profile/Recovery.json"], ["payload[1].exe"],
        ):
            with self.subTest(cases=cases), self.assertRaises(ValueError):
                msi.wix_payload(cases)

    def test_platform_pins_reject_non_pe(self):
        with self.assertRaises(ValueError):
            msi.require_x64(Path(msi.WXS), False)


if __name__ == "__main__":
    unittest.main()
