# Source availability for AppWrap 0.4.0 Beta 1

The AppWrap distributor provides the complete accompanying source bundle in this release:

[Download AppWrap-source.zip](https://github.com/SeanShaffer88/AppWrap/releases/download/v0.4.0-beta.1/AppWrap-source.zip)

The same full source ZIP is included under `source/` in the portable distribution and setup payload. GitHub's automatic tag source download is not a substitute: it does not include the prepared dependency archives. Check the release's [SHA256SUMS-v0.4.0-beta.1.txt](https://github.com/SeanShaffer88/AppWrap/releases/download/v0.4.0-beta.1/SHA256SUMS-v0.4.0-beta.1.txt) before using downloaded assets. AppWrap authoring and builds remain offline; obtaining this source download is a separate recipient action.

## Included engine source

`third_party/sources/manifest.json` records source URLs, observed hashes, retained notices and binary identities for these six supplied archives:

- `lessmsi-v2.12.9.tar.gz`
- `LessIO-v1.0.34.tar.gz`
- `libmspack4n-v0.9.10.tar.gz`, including its native fork and build controls
- `7z2606-src.tar.xz`
- `innoextract-1.9.tar.gz`
- `wix-cvs-history.zip`

Other prepared backend sources, modifications, recipes and licenses are also retained in the source bundle. Original copyrights and license notices are preserved. AppWrap's original code is MIT licensed; independent components keep their respective licenses.

## Historical WiX source and CPL

Unchanged `third_party/engines/lessmsi/wix.dll` identifies version 2.0.2110.0; `wixcab.dll` accompanies it. These components retain the historical Common Public License 1.0, with the full original text at `third_party/engines/lessmsi/licenses/WiX.CPL-1.0.txt`. The AppWrap distributor supplies available official historical CVS source/build material in `third_party/sources/wix-cvs-history.zip`:

SHA-256: `7704D8BBA066EAED184BCA4C8D50D2130DEF5DB8DEF18485E0513F8AFCB56FB9`

Original snapshot location: <https://sourceforge.net/code-snapshots/cvs/w/wi/wix.zip>.

This is a CVS/RCS repository snapshot, not an already checked-out source tree. Extract it to a new directory. With a separately installed CVS client, use the local repository rooted at the extracted `wix` directory, for example:

```sh
# Replace this absolute path with the extracted snapshot directory.
cvs -d :local:/absolute/path/wix-history/wix checkout -d wix-source wix
cvs -d :local:/absolute/path/wix-history/wix checkout -d wix2-source wix2.0
```

The archive contains the `wix` and `wix2.0` module directories, their RCS history, source and build files. The checkout commands above obtain available module heads; they do not select a revision tied to the bundled binary bytes.

The archived version file `wix/wix/src/common/Attic/wixv2ver.cs,v` identifies RCS revision `1.13` (2004-09-10 15:49:07; author `robmen`) as the revision that sets `[assembly: AssemblyVersion("2.0.2110.0")]`; revision `1.14` sets `2.0.2217.0`. This establishes the version-declaration revision, not the complete source tree used for either binary. The relevant RCS file has no symbolic names, and this snapshot contains no `wix.dll,v` entry.

AppWrap's recorded `wix.dll` and `wixcab.dll` SHA-256 values match the tracked files in LessMsi v2.12.9 ([`wix.dll`](https://github.com/activescott/lessmsi/blob/f7a51d66d47ad0d5debd7690b469bc698a0cfeb2/lib/wix.dll), [`wixcab.dll`](https://github.com/activescott/lessmsi/blob/f7a51d66d47ad0d5debd7690b469bc698a0cfeb2/lib/wixcab.dll)). The [LessMsi project reference](https://github.com/activescott/lessmsi/blob/f7a51d66d47ad0d5debd7690b469bc698a0cfeb2/src/LessMsi.Gui/LessMsi.Gui.csproj) names `wix, Version=2.0.2110.0`, and LessMsi's [2009 import commit](https://github.com/activescott/lessmsi/commit/cca50d4d122a9844312679a86fe69cd0cacc1aef) records both files. This establishes a binary-package and version trail, not a hash-linked WiX source build. The archived `wixcab.dll,v` entries are not shown to match the bundled `wixcab.dll` bytes.

The exact full binary-to-source revision remains unverified. No matching-head, byte-identical rebuild, or complete-source certification is claimed. The retained CPL text was extracted from `wix/wix/CPL.TXT,v`, revision 1.1 dated April 4, 2004; that license revision is not a binary source-revision identification.

The full CPL remains authoritative. Its redistribution grant and object-code requirements are described in [CPL 1.0 sections 2(a) and 3](https://opensource.org/license/CPL-1.0); the [WiX maintainer's licensing explanation](https://robmensching.com/blog/posts/2012/8/20/the-wix-toolset-license/) provides additional context. The required warranty/liability disclaimers and distributor-only additional provisions are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). Source remains under its original license, with original notices unchanged. This source-access notice does not claim universal legal clearance, exact rebuilding of every dependency, payload rights or trademark permission.
