# Prepared extraction engines

The existing 7-Zip Extra 26.06, lessmsi 2.12.9 and innoextract 1.9 binaries are unchanged. Each engine retains its own `provenance.json`; these receipts distinguish observed archive hashes from publisher pins.

Licenses remain beside each engine. The lessmsi `licenses` folder includes exact upstream MIT notices for lessmsi and LessIO and the LGPL notices for libmspack4n/native libmspack. 7-Zip keeps its original Extra license and the full LGPL and source notice text. All original innoextract dependency license files remain in its `license` folder.

Available source archives and their identity map are in `../../sources` relative to an individual engine folder, or `../sources` relative to this directory in the complete accompanying source ZIP. Unchanged WiX 2.0.2110.0 components retain CPL 1.0; the available official CVS source/build history and full license are supplied, while exact binary-to-revision mapping remains unverified. See [SOURCE-AVAILABILITY.md](../../SOURCE-AVAILABILITY.md) for the same-release source download and practical CVS checkout instructions, and [THIRD-PARTY-NOTICES.md](../../THIRD-PARTY-NOTICES.md) for CPL disclaimers. A runtime binary hash or upstream URL alone does not establish exact source correspondence or settle unrelated component obligations.
