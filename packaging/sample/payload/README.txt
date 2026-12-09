AppWrap Sample — README
=======================

This installer was built with the AppWrap compiler and verified before
publication. It contains:

  Sample.txt   (core, required)
  README.txt   (core, required)
  LICENSE.txt  (core, required)
  Extras.txt   (optional "Extras" component)

Verify the installer against the published checksums before running it:

  Get-FileHash .\AppWrap-v<version>-x64-Sample-Setup.exe -Algorithm SHA256

Compare the result with SHA256SUMS-<version>.txt (or the release notes) on the
GitHub release page. The embedded Ed25519 overlay can be checked with:

  AppWrap.exe --cli verify .\AppWrap-v<version>-x64-Sample-Setup.exe `
    --trusted-key <public-key-hex>

The release public key is included in the release as release-public-key.txt
and inside the portable package as App/TrustedReleaseKey.txt.
