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
