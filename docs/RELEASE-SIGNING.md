# Release signing and asset verification

This document describes how AppWrap release artifacts are signed and how anyone
can verify a published release. v1.3.1 was published **without** Authenticode
signatures; v1.4.0, v1.5.0, v1.6.0, v1.7.0, v1.8.0, v1.9.0, v1.10.0, v1.11.0 and v1.12.0 are likewise unsigned; see "Release status" below. Do not add `.pfx`/`.p12` files, signing
keys, hardware secrets, or passwords to this repository.

## Artifacts

From v1.10.0 on, every release publishes exactly three files (earlier releases published two — no Sample installer):

| File | Purpose |
| ---- | ------- |
| `AppWrap-<version>-x64-Setup.exe` | Per-user Windows installer (overlay-signed with Ed25519) |
| `AppWrap-<version>-x64-Portable.paf.exe` | PortableApps.com installer built with the official PAF 3.9.26 tool |
| `AppWrap-<version>-x64-Sample-Setup.exe` | Inert demonstration of the generated installer UI (overlay-signed with Ed25519) |

The embedded Ed25519 package signature authenticates the *payload* of the
Setup executable. It is **not** an Authenticode signature, and it does not make
Windows SmartScreen treat the file as a known publisher.

## How future releases are signed

Signing is gated on secrets that only exist in the release environment —
never in the repository. `.github/workflows/sign-release.yml` is a reusable
workflow (`workflow_call`) that:

1. Decodes the Base64-encoded PFX held in the `WINDOWS_SIGNING_CERTIFICATE`
   secret to a temporary file with restricted ACLs, and wipes it afterwards.
2. Fails closed unless the PFX and `WINDOWS_SIGNING_CERT_PASSWORD` are present
   and the certificate subject matches the required `expected_subject` input
   (RFC 2253 form, e.g. `CN=Example Corp, O=Example Corp, ...`).
3. Signs the artifacts with `signtool sign /fd SHA256 /tr <timestamp> /td SHA256`.
4. Verifies each artifact with `signtool verify /pa` and
   `Get-AuthenticodeSignature`, requiring `Status == Valid` and the expected
   subject before the job succeeds.
5. When the secrets are absent, the job fails with a clear message — it never
   silently publishes unsigned binaries from a signing-labeled job.

A future release workflow opts in with one job block:

```yaml
jobs:
  sign:
    uses: ./.github/workflows/sign-release.yml
    with:
      artifacts: artifacts/release/vX.Y.Z/AppWrap-vX.Y.Z-x64-Setup.exe
                 artifacts/release/vX.Y.Z/AppWrap-vX.Y.Z-x64-Portable.paf.exe
      expected_subject: CN=<your legal entity>, O=<your organization>
    secrets: inherit
```

### Certificate handling on the signing host

- Prefer an HSM- or CA-backed certificate (for example Azure Trusted Signing
  or a hardware token) over an exportable PFX.
- When a PFX must be used, keep it outside the repository, ACL it to the
  signing identity only, and prefer DPAPI-protected storage
  (`ConvertFrom-SecureString`) on the signing host.
- `appwrap keygen` protects the generated Ed25519 private key with Windows
  DPAPI (current-user scope, no UI prompts) and restricts the file ACL to the
  owner via `icacls`; keys created by older versions (plain hex) remain
  readable. Move keys off shared machines by re-running `keygen` per host —
  a DPAPI blob does not roam with the account profile.
- The timestamp countersignature keeps signatures valid after the certificate
  expires; always use `/tr ... /td SHA256`.

## Release status

### v1.15.0

- v1.15.0 is published without Authenticode because no certificate is available;
  this is intentional and is not presented as a trusted Windows publisher claim.
- The exact public asset set is `AppWrap-v1.15.0-x64-Setup.msi`,
  `AppWrap-v1.15.0-x64-Portable.paf.exe`, and
  `AppWrap-v1.15.0-x64-Sample-Setup.exe`.
- The MSI and Sample payloads use embedded Ed25519 verification; all three assets
  are checked with SHA-256 hashes recorded in the release notes.
- The release workflow does not invoke the certificate-dependent signing workflow.

### v1.10.0

- v1.10.0 assets are published unsigned for the same reason as v1.3.1
  through v1.9.0: no Authenticode certificate is available. This document
  does not claim one.
- Their integrity can be verified against the SHA-256 hashes recorded in the
  release notes (and mirrored in docs/VERIFICATION.md).
- The Setup and Sample payloads additionally verify themselves through the
  embedded Ed25519 signature before any staging or host mutation occurs.
- v1.10.0 is the first release with three assets; the Sample installer is
  inert (four small text files, no executables, no shortcuts, no actions)
  and is built, signed, and verified by the same pipeline as the Setup.

### v1.11.0

- v1.11.0 assets are published unsigned for the same reason as v1.3.1
  through v1.10.0: no Authenticode certificate is available. This document
  does not claim one.
- Their integrity can be verified against the SHA-256 hashes recorded in the
  release notes (and mirrored in docs/VERIFICATION.md).
- The Setup and Sample payloads additionally verify themselves through the
  embedded Ed25519 signature before any staging or host mutation occurs.
- v1.11.0 carries the read-only Inno Setup importer (Migration Assistant
  CLI) as an automation-verified preview; it is not a drop-in replacement
  for any installer compiler and is not yet qualified end-to-end on a live
  Windows host. See docs/VERIFICATION.md.

### v1.12.0

- v1.12.0 assets are published unsigned for the same reason as v1.3.1
  through v1.11.0: no Authenticode certificate is available. This document
  does not claim one.
- Their integrity can be verified against the SHA-256 hashes recorded in the
  release notes (and mirrored in docs/VERIFICATION.md).
- The Setup and Sample payloads additionally verify themselves through the
  embedded Ed25519 signature before any staging or host mutation occurs.
- v1.12.0 is a design release (the bespoke AppWrap Dark studio
  interface). The installer payload semantics are unchanged relative to
  v1.11.0; the redesign was verified by static gates and a JSDOM smoke
  harness only — see docs/VERIFICATION.md and docs/ui-layout.md.
- v1.13.0 is a design release (the Classic Desktop wizard: caption bar,
  classic menu bar + toolbar, Setup stages list, Back/Next/Cancel/Build
  footer). The installer payload semantics are unchanged relative to
  v1.12.0; the redesign was verified by static gates and a JSDOM smoke
  harness only — see docs/VERIFICATION.md and docs/ui-layout.md.

### v1.9.0

- v1.9.0 assets are published unsigned for the same reason as v1.3.1,
  v1.4.0, v1.5.0, v1.6.0, v1.7.0 and v1.8.0: no Authenticode certificate is available. This document does not claim one.
- Their integrity can be verified against the SHA-256 hashes recorded in the
  release notes (and mirrored in docs/VERIFICATION.md).
- The Setup payload additionally verifies itself through the embedded Ed25519
  signature before any staging or host mutation occurs.

### v1.8.0

- v1.8.0 assets are published unsigned for the same reason as v1.3.1,
  v1.4.0, v1.5.0, v1.6.0 and v1.7.0: no Authenticode certificate is available. This document does not claim one.
- Their integrity can be verified against the SHA-256 hashes recorded in the
  release notes (and mirrored in docs/VERIFICATION.md).
- The Setup payload additionally verifies itself through the embedded Ed25519
  signature before any staging or host mutation occurs.

### v1.7.0

- v1.7.0 assets are published unsigned for the same reason as v1.3.1,
  v1.4.0, v1.5.0 and v1.6.0: no Authenticode certificate is available. This document does not claim one.
- Their integrity can be verified against the SHA-256 hashes recorded in the
  release notes (and mirrored in docs/VERIFICATION.md):

  - `AppWrap-v1.7.0-x64-Setup.exe` `f67c5654676cb9cf35510cbc703e8967f44afad7e73e35132827a7fd668debc2`
  - `AppWrap-v1.7.0-x64-Portable.paf.exe` `483c5484288aede5fa67bc1417defea0a5064cc52d84bb599121e92c4805f309`

- The Setup payload additionally verifies itself through the embedded Ed25519
  signature before any staging or host mutation occurs.

### v1.6.0

- v1.6.0 assets are published unsigned for the same reason as v1.3.1,
  v1.4.0 and v1.5.0: no Authenticode certificate is available. This document does not claim one.
- Their integrity can be verified against the SHA-256 hashes recorded in the
  release notes (and mirrored in docs/VERIFICATION.md):

  - `AppWrap-v1.6.0-x64-Setup.exe` `da59cdfa63ca85f25f7e724ce99355238f3419be40bc193eb8a7e8a8fe4d00cc`
  - `AppWrap-v1.6.0-x64-Portable.paf.exe` `258771355ce98a9029a81330ed1b1be6748993c24b4d277894cc4d2bc223c0fe`

- The Setup payload additionally verifies itself through the embedded Ed25519
  signature before any staging or host mutation occurs.

### v1.5.0

- v1.5.0 assets are published unsigned for the same reason as v1.3.1 and
  v1.4.0: no Authenticode certificate is available. This document does not claim one.
- Their integrity can be verified against the SHA-256 hashes recorded in the
  release notes (and mirrored in docs/VERIFICATION.md):

  - `AppWrap-v1.5.0-x64-Setup.exe` `b230c812a7eb872db7db2599e6e64e970a9c52f524bf21285f7062b0e4d5eefd`
  - `AppWrap-v1.5.0-x64-Portable.paf.exe` `982c0639d94c744b5cdcc08998847e767387a9d1f924a9ad4ae81284cad3504f`

- The Setup payload additionally verifies itself through the embedded Ed25519
  signature before any staging or host mutation occurs.

### v1.4.0

- v1.4.0 assets are published unsigned for the same reason as v1.3.1: no
  Authenticode certificate is available. This document does not claim one.
- Their integrity can be verified against the SHA-256 hashes recorded in the
  release notes (and mirrored below):

  - `AppWrap-v1.4.0-x64-Setup.exe` `4549e33d928590db253f0c4bd53694392cd831386c2ffbaa8d86f63594629149`
  - `AppWrap-v1.4.0-x64-Portable.paf.exe` `a7eb798987696abedb4a75a4144231e9bb0a272aa9a36fe98922ae30bf180b40`

- The Setup payload additionally verifies itself through the embedded Ed25519
  signature before any staging or host mutation occurs.

### v1.3.1

- v1.3.1 assets are immutable. They remain unsigned because no Authenticode
  certificate was available at release time; this document does not claim one.
- Their integrity can be verified against the SHA-256 hashes recorded in the
  release notes (and mirrored below):

  - `AppWrap-v1.3.1-x64-Setup.exe` `ccce54ac9944c5d60ba023955d443f833ee40fd629c5f4b6a7cdf7ead503863b`
  - `AppWrap-v1.3.1-x64-Portable.paf.exe` `f71ef543b75cf951e36f1e1160b6b308f483256a18c695bcea32d6fa6494dbd9`

- The Setup payload additionally verifies itself through the embedded Ed25519
  signature before any staging or host mutation occurs.

## Verifying a published release

From any Windows machine with [GitHub CLI](https://cli.github.com/) installed:

```powershell
./scripts/verify-release-assets.ps1 -ReleaseTag v1.12.0 `
  -ExpectedSetupSha256 <setup-sha256> `
  -ExpectedPortableSha256 <portable-sha256> `
  -ExpectedSampleSha256 <sample-sha256>
```

For v1.9.0 and earlier, omit `-ExpectedSampleSha256`; the script then checks
for exactly two assets.

Or without a local Windows machine, dispatch the read-only
`verify-release.yml` workflow from the Actions tab (or with
`gh workflow run verify-release.yml`), passing the same tag and hashes; it
downloads the published assets on a GitHub-hosted Windows runner and fails on
any mismatch. Pass `require_authenticode: true` and `expected_subject: ...`
for future signed releases. The workflow never modifies the release.

The script checks that the release contains exactly the expected asset
names (two before v1.10.0, three from v1.10.0), downloads them to a temporary
directory, verifies their SHA-256 hashes,
and reports — but does not require — Authenticode status (v1.3.1 is unsigned;
future signed releases can pass `-RequireAuthenticode` to fail on anything
but a valid signature with the expected subject).

## What CI verifies today

- `rust-checks.yml` (every push/PR): formatting, core/compiler/runtime/service
  CLI tests, clippy, MSVC release build, CLI/MCP stdio smoke, portable-launcher
  lifecycle including descendant-process cleanup, WCAG AA contrast tokens, and a
  static accessibility-structure check (`scripts/test-ui-a11y.mjs`).
- `inspect-paf.yml` (on PAF tooling changes): re-downloads the official PAF
  3.9.26 installer, verifies the pinned SHA-256, extracts inertly, and records
  the receipt.
- The tag-driven release workflow rebuilds the three artifacts and verifies the
  overlay/PAF structure before uploading; it rejects any ref other than the
  exact release tag.

## What still requires manual qualification

Installer UI rendering on WebView2, interactive lifecycle on clean Windows
10/11 hosts, services/firewall integration under elevation, PAF upgrade
behavior, rollback/update flows in the field, and Authenticode reputation for
SmartScreen. None of these are claimed by CI alone; see `docs/VERIFICATION.md`.
