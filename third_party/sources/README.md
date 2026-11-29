# Engine source material

These exact-version upstream source archives accompany AppWrap's prepared extraction engines. `manifest.json` records their source URLs, resolved Git tag commits where applicable, observed SHA-256 values, retained license identities, and the existing binary identities. The sources were downloaded and inspected as data; none was built or executed. No engine version or binary was upgraded.

| Runtime component | Available matching source | Retained notices |
| --- | --- | --- |
| lessmsi 2.12.9 | `lessmsi-v2.12.9.tar.gz` | `../engines/lessmsi/licenses/lessmsi.MIT.txt` |
| LessIO 1.0.34 | `LessIO-v1.0.34.tar.gz` | `../engines/lessmsi/licenses/LessIO.MIT.txt` |
| libmspack4n 0.9.10, including its modified native libmspack fork | `libmspack4n-v0.9.10.tar.gz`; native code, wrapper and build controls are retained inside it | `../engines/lessmsi/licenses/libmspack4n.LGPL-2.1.txt` and `libmspack.LGPL-2.1-full.txt` |
| 7-Zip Extra 26.06 | `7z2606-src.tar.xz` | Original Extra `../engines/7zip/License.txt`, plus `licenses/LGPL-2.1-full.txt` and `licenses/source-license.txt` |
| innoextract 1.9 | `innoextract-1.9.tar.gz` | All original files in `../engines/innoextract/license/`, including GPL, GCC runtime exception, Boost and liblzma notices |

SHA-256 values are locally observed identities, not claimed independently published checksums. The innoextract source MD5 matches the publisher's `964f39bb3f8fd2313629e69ffd3dab9f`; MD5 alone is not a security guarantee. The three reviewed Git license blob identities are verified independently of archive filenames.

Historical `wix.dll` 2.0.2110.0 and `wixcab.dll` bundled with lessmsi remain an explicit source/license provenance gap. Their presence in the upstream lessmsi tag does not establish matching WiX source or redistribution permission. Local offline qualification may proceed; public binary/source-bundle publication stays held separately until that gap is resolved. This inventory is not a claim of complete corresponding source for every bundled backend or plugin.

The full AppWrap source archive must retain this directory alongside the exact runtime engine tree. A future runtime-only assembly must not silently omit the accompanying source archive or notices. Maintainer source preparation can use the network; AppWrap authoring and builds remain offline.
Available official WiX CVS history is retained in `wix-cvs-history.zip`. Its actual CPL 1.0 license body is retained as `../engines/lessmsi/licenses/WiX.CPL-1.0.txt`; manifest metadata identifies the exact historical RCS revision. The exact 2.0.2110 binary source revision remains unverified.
