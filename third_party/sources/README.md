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

Unchanged historical `wix.dll` 2.0.2110.0 and `wixcab.dll` bundled with lessmsi retain the Common Public License 1.0. Available official CVS source/build material is supplied in `wix-cvs-history.zip`, SHA-256 `7704D8BBA066EAED184BCA4C8D50D2130DEF5DB8DEF18485E0513F8AFCB56FB9`. AppWrap's MIT license does not relicense these components. RCS revision `1.13` in `wix/wix/src/common/Attic/wixv2ver.cs,v` (2004-09-10 15:49:07; author `robmen`) sets `AssemblyVersion` to `2.0.2110.0`; AppWrap's DLL hashes match LessMsi v2.12.9's tracked copies, and its project references that same version. This establishes version and package lineage only, not the full WiX source tree or build inputs. The exact historical binary-to-source revision mapping remains unverified; no exact rebuild or complete source certification is claimed.

The full AppWrap source archive must retain this directory alongside the exact runtime engine tree. A future runtime-only assembly must not silently omit the accompanying source archive or notices. Maintainer source preparation can use the network; AppWrap authoring and builds remain offline.
Available official WiX CVS history is retained in `wix-cvs-history.zip`. Its actual CPL 1.0 license body is retained as `../engines/lessmsi/licenses/WiX.CPL-1.0.txt`; manifest metadata identifies the exact historical RCS revision. RCS revision 1.13 identifies the version declaration, but the full source tree and build inputs for the binaries remain unverified.

The AppWrap distributor provides this complete source directory in the [same-release source ZIP](https://github.com/SeanShaffer88/AppWrap/releases/download/v0.4.0-beta.1/AppWrap-source.zip). See [SOURCE-AVAILABILITY.md](../../SOURCE-AVAILABILITY.md) for the archive inventory, practical CVS checkout instructions and the distinction between available module heads and an unverified matching historical revision. Preserve the original CPL/copyright notices when redistributing source. The CPL warranty/liability disclaimers and distributor-only additional provisions are stated in [THIRD-PARTY-NOTICES.md](../../THIRD-PARTY-NOTICES.md).
