# Release packaging

Inputs are a clean, exact source revision, version metadata, verified native runtime/launcher files, and reviewed packaging tools. Outputs are the standard MSI, PortableApps package, and signed Sample. Verify exact byte identity and publish only after applicable gates pass.

- [package_release.py](../scripts/package_release.py) and [build_standard_msi.py](../scripts/build_standard_msi.py): packaging entry points.
- [stage_release_receipt.py](../scripts/stage_release_receipt.py) and [verify-release-assets.ps1](../scripts/verify-release-assets.ps1): receipt and verification.
- [stage-release-candidate.yml](../.github/workflows/stage-release-candidate.yml): hosted nonpublishing stage; publication is a separate approved operation.

Follow [AGENTS.md](../AGENTS.md), [VERIFICATION.md](../docs/VERIFICATION.md), and [RELEASE-SIGNING.md](../docs/RELEASE-SIGNING.md). Keep private fixture keys outside output and public assets. Do not replace staged bytes or reuse a tag. Hosted Windows Server staging is not Windows 11 client qualification; retain actual installation, upgrade, removal, portability, and signature evidence. Verify workflow inputs and release triggers for each candidate.
