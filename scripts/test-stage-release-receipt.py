#!/usr/bin/env python3
"""Offline tests for the AppWrap staging receipt and byte allowlist."""

import contextlib
import io
import json
from hashlib import sha256
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import stage_release_receipt as sr


class StageReceipt(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.packages = self.root / "compiled"
        self.packages.mkdir()
        self.stage = self.root / "upload"
        self.key = "a1" * 32
        self.runtime = "b2" * 32
        self.version = "1.13.1"
        self.commit = "c3" * 20
        self.files = [
            self.packages / f"AppWrap-v{self.version}-x64-{suffix}"
            for suffix in ("Setup.exe", "Portable.paf.exe", "Sample-Setup.exe")
        ]
        for i, path in enumerate(self.files):
            path.write_bytes(f"Synthetic asset {i}\n".encode())
        self.key_path = self.packages / "release-public-key.txt"
        self.key_path.write_bytes(self.key.encode() + b"\r\n")
        self.spill = "fake-private-key-contents-never-upload"
        (self.packages / "stage-private.key").write_text(self.spill, encoding="ascii")
        (self.packages / "test.log").write_text("never upload logs")
        (self.packages / "unrelated-release.zip").write_bytes(b"no")
        self.paf_record = self.packages / "portable-inspection.json"
        self.metadata = {
            "app_id": "AppWrapPortable",
            "paf": sr.asset(self.files[1]),
            "custom_left_pane_banner": {"sha256": "ab" * 32, "embedded_sha256": "ab" * 32},
            "setup_icon": {"sha256": "dc" * 32, "verified_pe_icon_sizes": [16, 32]},
            "verified_files": {
                "AppWrapPortable.exe": "55" * 32,
                "App/AppWrap.exe": self.runtime,
                "App/AppInfo/appicon.ico": "dc" * 32,
                "Other/Source/PortableApps.comInstaller.ico": "dc" * 32,
            },
        }
        self.write_record()
        self.tool = self.root / "archive-verifier.exe"
        self.tool.write_bytes(b"mock; never run this file")
        self.args = dict(
            version=self.version, source=self.commit, run="123456", attempt=1,
            package_dir=self.packages, output=self.stage, verifier=self.tool,
        )

    def write_record(self):
        self.paf_record.write_text(json.dumps(self.metadata), encoding="utf-8")

    def response(self, key=None, runtime=None, trusted=True, code=0):
        return subprocess.CompletedProcess(
            args=[],
            returncode=code,
            stdout=json.dumps({
                "trusted": trusted,
                "public_key": key or self.key,
                "runtime_hash": runtime or self.runtime,
                "archive_hash": "f4" * 32,
                "manifest_hash": "8e" * 32,
            }).encode(),
            stderr=self.spill.encode(),
        )

    def test_binds_reviewed_commit_assets_and_public_key_without_private_files(self):
        with patch.object(sr.subprocess, "run", return_value=self.response()) as verifier:
            result = sr.stage(**self.args)
        self.assertEqual(result["assets"], [sr.asset(x) for x in self.files])
        self.assertEqual(result["sourceCommit"], self.commit)
        self.assertEqual(result["run"]["id"], "123456")
        self.assertEqual(result["ed25519PublicKey"], self.key)
        self.assertFalse(result["authenticodeVerified"])
        self.assertFalse(result["nativeWindowsTested"])
        self.assertEqual(verifier.call_count, 2)
        for call, expected in zip(verifier.call_args_list, self.files[::2], strict=True):
            self.assertEqual(call.args[0], [str(self.tool), str(self.stage / expected.name), self.key])
        self.assertEqual(
            {x.name for x in self.stage.iterdir()},
            {x.name for x in self.files} | {
                "stage-receipt.json", "release-public-key.txt", "release-verification.md",
            },
        )
        for x in self.stage.iterdir():
            self.assertNotIn(self.spill.encode(), x.read_bytes())
        note = (self.stage / "release-verification.md").read_text()
        self.assertIn(self.key, note)
        self.assertIn("outside the installer", note)
        self.assertIn("does not prove", note)
        self.assertIn("Authenticode", note)
        self.assertEqual(json.loads((self.stage / "stage-receipt.json").read_text()), result)

    @patch.object(sr.subprocess, "run")
    def test_invalid_reviewed_identity_fails_before_copy(self, verifier):
        for field, bad in (("source", "main"), ("source", "0" * 40), ("attempt", 2),
                           ("run", "001"), ("version", "1.013.1"), ("version", "1.1.65536")):
            with self.subTest(field=field, bad=bad):
                with self.assertRaises(ValueError):
                    sr.stage(**(self.args | {field: bad}))
                self.assertFalse(self.stage.exists())
        verifier.assert_not_called()

    @patch.object(sr.subprocess, "run")
    def test_public_key_has_no_extra_lines_or_key_material(self, verifier):
        self.key_path.write_bytes(self.key.encode() + b"\n" + self.spill.encode())
        with self.assertRaisesRegex(ValueError, "one Ed25519 public key") as error:
            sr.stage(**self.args)
        self.assertNotIn(self.spill, str(error.exception))
        self.assertFalse(self.stage.exists())
        verifier.assert_not_called()

    @patch.object(sr.subprocess, "run")
    def test_changed_paf_fails_before_verifier(self, verifier):
        self.files[1].write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "exact package"):
            sr.stage(**self.args)
        verifier.assert_not_called()

    def test_different_key_and_untrusted_overlay_are_rejected_without_receipt(self):
        failures = [self.response(key="a2" * 32), self.response(trusted=False), self.response(code=2)]
        for i, failure in enumerate(failures):
            with self.subTest(i=i):
                path = self.root / f"failed-{i}"
                with patch.object(sr.subprocess, "run", side_effect=[self.response(), failure]):
                    with self.assertRaisesRegex(ValueError, "verify|rejected") as error:
                        sr.stage(**(self.args | {"output": path}))
                self.assertNotIn(self.spill, str(error.exception))
                self.assertFalse((path / "stage-receipt.json").exists())

    def test_runtime_must_be_identical_in_all_three(self):
        with patch.object(sr.subprocess, "run", side_effect=[self.response(), self.response(runtime="10" * 32)]):
            with self.assertRaisesRegex(ValueError, "share one runtime"):
                sr.stage(**self.args)

    def test_changed_bytes_after_verifier_fail_closed(self):
        def tamper(command, **_):
            Path(command[1]).write_bytes(b"changed by a mock verifier")
            return self.response()
        with patch.object(sr.subprocess, "run", side_effect=tamper):
            with self.assertRaisesRegex(ValueError, "asset changed"):
                sr.stage(**self.args)

    @patch.object(sr.subprocess, "run")
    def test_paf_requires_banner_and_both_small_icon_sizes(self, verifier):
        self.metadata["setup_icon"]["verified_pe_icon_sizes"] = [32]
        self.write_record()
        with self.assertRaisesRegex(ValueError, "banner or icon"):
            sr.stage(**self.args)
        verifier.assert_not_called()

    def test_msi_stage_reads_exact_cabinet_and_checks_only_sample_overlay(self):
        msi_dir = self.root / "native"
        msi_dir.mkdir()
        msi = msi_dir / self.files[0].name.replace(".exe", ".msi")
        msi.write_bytes(b"mocked MSI")
        wix = self.root / "wix.exe"
        wix.write_bytes(b"mocked tool")
        (msi_dir / "build-receipt.json").write_text(json.dumps({
            "version": self.version, "packaging_source": self.commit, "scope": "per-user",
            "architecture": "x64", "msi": msi.name, "msi_sha256": sr.asset(msi)["sha256"],
        }))
        self.metadata["verified_files"]["App/WebView2Loader.dll"] = "ad" * 32
        self.write_record()
        inspection = {"runtimeSha256": self.runtime, "webview2LoaderSha256": "ad" * 32,
                      "payloadReadbackVerified": True}
        with patch.object(sr, "verify_msi", return_value=inspection) as native, \
             patch.object(sr.subprocess, "run", return_value=self.response()) as overlay:
            result = sr.stage(**self.args, msi_dir=msi_dir, wix=wix)
        self.assertFalse((self.stage / self.files[0].name).exists())
        self.assertEqual(result["assets"][0], sr.asset(msi))
        self.assertEqual(result["verifiedMsi"], inspection)
        self.assertEqual(set(result["verifiedOverlays"]), {"sample"})
        self.assertEqual(overlay.call_count, 1)
        self.assertEqual(native.call_args[0][1], self.stage / msi.name)

    def test_msi_does_not_fall_back_to_exe_after_tool_or_receipt_error(self):
        (self.root / "native").mkdir()
        with self.assertRaisesRegex(ValueError, "requires both"):
            sr.stage(**self.args, msi_dir=self.root / "native")
        self.assertFalse(self.stage.exists())
        with self.assertRaisesRegex(ValueError, "No EXE fallback"):
            sr.stage(**(self.args | {"version": "1.14.0"}))
        self.assertFalse(self.stage.exists())

    def make_verified_stage(self, msi=False):
        if not msi:
            with patch.object(sr.subprocess, "run", return_value=self.response()):
                return sr.stage(**self.args)
        self.args["version"] = self.version = "1.17.0"
        for index, old in enumerate(self.files):
            new = self.packages / f"AppWrap-v{self.version}-x64-{('Setup.exe', 'Portable.paf.exe', 'Sample-Setup.exe')[index]}"
            old.rename(new)
            self.files[index] = new
        self.metadata["paf"] = sr.asset(self.files[1])
        self.metadata["verified_files"]["App/WebView2Loader.dll"] = "ad" * 32
        self.write_record()
        msi_dir = self.root / "native"
        msi_dir.mkdir()
        msi_file = msi_dir / self.files[0].name.replace(".exe", ".msi")
        msi_file.write_bytes(b"mocked MSI")
        wix = self.root / "wix.exe"
        wix.write_bytes(b"mocked tool")
        (msi_dir / "build-receipt.json").write_text(json.dumps({
            "version": self.version, "packaging_source": self.commit, "scope": "per-user",
            "architecture": "x64", "msi": msi_file.name, "msi_sha256": sr.asset(msi_file)["sha256"],
        }))
        inspection = {
            "productCode": "{BA938EAB-9050-5500-B9E9-64B56DDD5D5B}",
            "upgradeCode": "{865B9E61-26D8-4688-B889-1BD8E46D88A1}",
            "scope": "per-user", "runtimeSha256": self.runtime,
            "webview2LoaderSha256": "ad" * 32, "payloadFileCount": 37,
            "payloadReadbackVerified": True,
            "nativeTables": {"template": "x64;0", "installExecuteSequence": 6500,
                             "removeExistingProductsSequence": 6501},
        }
        with patch.object(sr, "verify_msi", return_value=inspection), \
             patch.object(sr.subprocess, "run", return_value=self.response()):
            return sr.stage(**self.args, msi_dir=msi_dir, wix=wix)

    def verify_args(self):
        return dict(version=self.version, source=self.commit, run="123456", attempt=1,
                    stage_dir=self.stage, receipt_sha256=sha256((self.stage / "stage-receipt.json").read_bytes()).hexdigest())

    def rewrite_receipt(self, receipt):
        (self.stage / "stage-receipt.json").write_bytes(json.dumps(receipt).encode())

    def test_verify_only_legacy_stage_exact_and_read_only(self):
        expected = self.make_verified_stage()
        before = {p.name: (p.read_bytes(), p.stat().st_mtime_ns) for p in self.stage.iterdir()}
        with patch.object(sr.subprocess, "run") as child, patch.object(sr, "verify_msi") as native:
            result = sr.verify_staged(**self.verify_args())
        child.assert_not_called()
        native.assert_not_called()
        self.assertEqual(result["assets"], expected["assets"])
        self.assertEqual(result["status"], "verified-staged-bytes")
        self.assertFalse(result["nativeWindowsTested"])
        self.assertFalse(result["authenticodeVerified"])
        self.assertEqual(before, {p.name: (p.read_bytes(), p.stat().st_mtime_ns) for p in self.stage.iterdir()})

    def test_verify_current_msi_stage_and_reject_bad_table_fact(self):
        expected = self.make_verified_stage(msi=True)
        with patch.object(sr.subprocess, "run") as child, patch.object(sr, "verify_msi") as native:
            self.assertEqual(sr.verify_staged(**self.verify_args())["assets"], expected["assets"])
            expected["verifiedMsi"]["nativeTables"]["removeExistingProductsSequence"] = 1
            self.rewrite_receipt(expected)
            with self.assertRaisesRegex(ValueError, "MSI table order"):
                sr.verify_staged(**self.verify_args())
        child.assert_not_called()
        native.assert_not_called()

    def test_verify_requires_independently_reviewed_identity_and_digest(self):
        self.make_verified_stage()
        expected = self.verify_args()
        for bad in ({"receipt_sha256": "00"*32}, {"receipt_sha256": "main"}, {"source": "d4"*20},
                    {"version": "1.13.2"}, {"run": "123457"}, {"attempt": 2}, {"attempt": True}):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                sr.verify_staged(**(expected | bad))
        path = self.stage / "stage-receipt.json"
        path.write_bytes(path.read_bytes() + b" ")
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            sr.verify_staged(**expected)

    def test_verify_rejects_malformed_duplicate_and_unsafe_receipt_even_when_hash_matches(self):
        receipt = self.make_verified_stage()
        path = self.stage / "stage-receipt.json"
        original = path.read_bytes()
        for raw in (b"[]", b"{", original.replace(b'"attempt": 1', b'"attempt": 1, "attempt": 1')):
            with self.subTest(raw=raw[:20]):
                path.write_bytes(raw)
                with self.assertRaises(ValueError):
                    sr.verify_staged(**self.verify_args())
        sentinel = self.root / "sentinel.exe"
        sentinel.write_bytes(b"do not inspect outside stage")
        cases = (
            lambda r: r["assets"][0].update(name="../sentinel.exe"),
            lambda r: r["assets"][1].update(name=r["assets"][0]["name"]),
            lambda r: r["assets"][0].update(bytes=True),
            lambda r: r["assets"][0].update(sha256="bad"),
            lambda r: r.update(nativeWindowsTested=True),
            lambda r: r.update(authenticodeVerified=True),
            lambda r: r.update(extra="unexpected"),
            lambda r: r.update(schemaVersion=True),
            lambda r: r["run"].update(attempt=True),
            lambda r: r["run"].update(url="https://invalid.example"),
            lambda r: r["verifiedOverlays"]["sample"].update(runtime_hash="e7"*32),
            lambda r: r["portableInspection"].update(appId="Other"),
        )
        for mutate in cases:
            r = json.loads(original)
            mutate(r)
            self.rewrite_receipt(r)
            with self.subTest(mutate=mutate), patch.object(sr, "asset", side_effect=AssertionError("unsafe asset read")):
                with self.assertRaises(ValueError):
                    sr.verify_staged(**self.verify_args())
        self.assertEqual(sentinel.read_bytes(), b"do not inspect outside stage")

    def test_verify_refuses_asset_and_metadata_mismatch_or_extra_files(self):
        receipt = self.make_verified_stage()
        expected = self.verify_args()
        for name, data in ((receipt["assets"][0]["name"], b"tampered"),
                           ("release-public-key.txt", b"wrong"),
                           ("release-verification.md", b"wrong")):
            p = self.stage / name
            saved = p.read_bytes()
            p.write_bytes(data)
            with self.subTest(name=name), self.assertRaises(ValueError):
                sr.verify_staged(**expected)
            p.write_bytes(saved)
        extra = self.stage / "unrelated.zip"; extra.write_bytes(b"not a release")
        with self.assertRaisesRegex(ValueError, "unexpected files"):
            sr.verify_staged(**expected)
        self.assertEqual(extra.read_bytes(), b"not a release")

    def test_verify_refuses_hardlinked_asset_file(self):
        receipt = self.make_verified_stage()
        path = self.stage / receipt["assets"][0]["name"]
        try:
            os.link(path, self.root / "alias.exe")
        except OSError:
            self.skipTest("hardlink fixture unavailable")
        with self.assertRaisesRegex(ValueError, "invalid staged file"):
            sr.verify_staged(**self.verify_args())

    def test_verify_refuses_parent_traversal_before_reading(self):
        self.make_verified_stage()
        args = self.verify_args()
        with patch.object(sr, "read_record") as reader:
            with self.assertRaisesRegex(ValueError, "parent traversal"):
                sr.verify_staged(**(args | {"stage_dir": self.root / ".." / self.root.name / self.stage.name}))
        reader.assert_not_called()

    @unittest.skipUnless(os.name == "nt", "Windows path fixture")
    def test_verify_refuses_unc_or_drive_relative_before_reading(self):
        # No remote filesystem access is needed to reject these path forms.
        args = {"version": self.version, "source": self.commit, "run": "123456", "attempt": 1,
                "stage_dir": self.stage, "receipt_sha256": "a"*64}
        with patch.object(sr, "directory") as directory:
            for path in (Path(r"\\invalid.example\share\stage"), Path("C:stage")):
                with self.subTest(path=path), self.assertRaises(ValueError):
                    sr.verify_staged(**(args | {"stage_dir": path}))
            directory.assert_not_called()
        with patch("ctypes.windll.kernel32.GetDriveTypeW", return_value=4), patch.object(sr, "directory") as directory:
            with self.assertRaisesRegex(ValueError, "local volume"):
                sr.verify_staged(**(args | {"stage_dir": Path(r"Z:\stage")}))
            directory.assert_not_called()

    def test_verify_refuses_linked_stage_ancestor_before_reading(self):
        self.make_verified_stage()
        alias = self.root / "parent-alias"
        try:
            os.symlink(self.root, alias, target_is_directory=True)
        except OSError:
            self.skipTest("directory symlink fixture unavailable")
        with patch.object(sr, "read_record") as reader:
            with self.assertRaises(ValueError):
                sr.verify_staged(**(self.verify_args() | {"stage_dir": alias / self.stage.name}))
        reader.assert_not_called()

    def test_verify_only_cli_refuses_creation_options(self):
        import sys
        argv = ["stage_release_receipt.py","--verify-only","--version",self.version,"--source",self.commit,
                "--run","123456","--attempt","1","--stage-dir",str(self.stage),"--receipt-sha256","a"*64,
                "--output",str(self.stage)]
        with patch.object(sys, "argv", argv), patch.object(sr, "stage") as create, \
             patch.object(sr, "verify_staged") as verify, contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as err:
                sr.main()
            self.assertEqual(err.exception.code,2)
        create.assert_not_called()
        verify.assert_not_called()

    @patch.object(sr.subprocess, "run")
    def test_existing_output_is_never_overwritten(self, verifier):
        self.stage.mkdir()
        sentinel = self.stage / "preserve.txt"
        sentinel.write_bytes(b"preserve")
        with self.assertRaises(FileExistsError):
            sr.stage(**self.args)
        self.assertEqual(sentinel.read_bytes(), b"preserve")
        verifier.assert_not_called()


if __name__ == "__main__":
    unittest.main()
