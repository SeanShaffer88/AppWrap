# Stage an AppWrap release candidate

Use this workflow to build Setup, the PortableApps installer, and Sample
Setup in one GitHub Actions run. It does not create a tag or a release.
It does not run the generated installers.

## Stage the reviewed source

GitHub requires the workflow file on the default branch before a
`workflow_dispatch` event can start it. An isolated draft does not offer a
runnable manual workflow. See [Triggering a workflow](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow#defining-inputs-for-manually-triggered-workflows).

1. Review and land the staging workflow and its helper on the default
   branch. That change does not publish anything.
2. Review the exact source commit and proposed version. Use a new numeric
   version that matches the committed Cargo and Tauri versions. Do not use a
   tag or release that already exists.
3. Open **Actions > Stage AppWrap release candidate > Run workflow**.
   Select the branch at the reviewed commit, then enter the version without
   `v` and the full reviewed commit SHA. Use a fresh run, not **Re-run jobs**.
4. Confirm that the run checked out that commit and passed. Download the
   `appwrap-staged-v<VERSION>` artifact for that run. Compare the archive
   digest with GitHub's artifact record. Compare all three files with the
   SHA-256 values and byte counts in `stage-receipt.json`. Keep the run ID,
   attempt, archive digest, and receipt with the test evidence.

The artifact contains exactly these files:

- Setup, the PortableApps installer, and Sample Setup.
- `stage-receipt.json`, which records the source, run, asset hashes, Ed25519
  public key, and the checks done by the packaging tools.
- `release-public-key.txt` and `release-verification.md`. The latter is a
  verification section for the reviewed release notes. It does not replace
  the notes about what changed.

## Verify the downloaded stage without running it

Use the archive digest from the trusted GitHub artifact record to verify the
download **before** extracting it into a clean folder. Keep a separately
reviewed SHA-256 of the original `stage-receipt.json` alongside the exact
reviewed source, version, run and attempt. Do not derive a replacement digest
from a potentially changed local receipt just to make a check pass.

From the reviewed AppWrap source, run the existing stage helper in read-only
mode (replace the placeholders with those independently reviewed values):

```text
python scripts/stage_release_receipt.py --verify-only --stage-dir <extracted-stage-folder> --receipt-sha256 <reviewed-receipt-sha256> --version <version> --source <full-commit-sha> --run <staging-run-id> --attempt 1
```

Exit 0 emits JSON `verified-staged-bytes` only after verifying the exact
reviewed receipt bytes and identity, three fixed asset names, sizes and SHA-256
digests, and that the public-key and verification-note files match the receipt.
It refuses extra files, linked or reparse paths, malformed/duplicate receipt
fields, inconsistent recorded runtime/package facts, and changed stage bytes.
Nonzero means verification or invocation failed; no files are changed or
programs launched. The original creation mode and workflow are unchanged.

This is a readback of a reviewed, extracted stage, not verification of the
archive download digest itself, the original packaging tools, new signature
checks, a native installation or release authorization. It is not an atomic
snapshot of a folder being edited concurrently. Keep the stage closed and
verify again after transfer, before promotion; the normal native gates remain
required.

## Check the exact installers

Use the files from this run in a disposable Windows test environment.
Verify the files again after transfer. Get the public key from the separately
reviewed receipt or verification note, not from the Setup file. Enter it
in **Check the publisher signature**. Check that a wrong key fails, then
test the approved key and the installed result. Test the PAF wizard and
upgrade separately. See [verification](VERIFICATION.md).

The Setup and Sample overlays both use the compiler-produced key. The
packaging verifier checks their contents against this key. The PAF is
checked against its SHA-256 and its packaging report. The key from a
run does not establish a continuing publisher identity. None of these
checks proves an Authenticode signature or a native Windows install.

The workflow does not upload the private key, build logs, or the full
packaging directory. If the source, installer bytes, signing, or build run
changes, stage the new files and repeat the affected checks. A release
owner must separately approve publication and use the exact tested bytes.

## Check the receipt tool without a Windows build

Use Python 3.11 or later:

```text
python scripts/test-stage-release-receipt.py
```

These tests use synthetic files and a stub for the archive verifier. They do
not prove that the GitHub build or any installer ran.
