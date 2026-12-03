# Generated portable INI encoding

Generated appinfo/plugininstaller, installer and launcher INIs use strict UTF16LE
with one BOM. Payload INIs, user overrides, JSON and runtime scripts retain their
own encoding. Physical lines are limited to 1021 UTF16 units, leaving room for
CRLF and NUL in the pinned reader's minimum 1024-unit string buffer. Source bundles
use the same encoder, so generated configuration copies retain the compiled bytes.

Windows profile APIs recognize Unicode INIs; a UTF8 BOM before the first section
did not produce the expected first-section value in the retained fixed-query
diagnostic. This observation alone does not prove every cause of launcher Exit2.
See Microsoft's [GetPrivateProfileStringW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getprivateprofilestringw)
and [WritePrivateProfileStringW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-writeprivateprofilestringw).

PAL 2.2.9's ForEachINIPair also uses byte-oriented FileRead. AppWrap applies its
original `appwrap-pal-ini-utf16-v1` transformation only to the private tools clone,
after original snapshot verification. Original include SHA256 is
`477C94F595A316EA03ADC4087EACB037F8906BC09F2AC69E6CA7FAF634EF6E0A`.
The first open reads two bytes: FFFE selects FileReadUTF16LE and rewind byte2;
otherwise both reads retain legacy FileRead and rewind byte0. Mode is cached for
the handle. Existing iterator, whitespace, quote and close semantics are retained.
Unknown source hashes or occurrence counts fail before compilation. The original
third_party tree is never modified. NSIS documents the [UTF16 read opcode](https://nsis.sourceforge.io/Docs/Chapter4.html#filereadutf16le)
and [byte-position FileSeek](https://nsis.sourceforge.io/Docs/Chapter4.html#fileseek).

The staged adapter retains original and modified includes plus a hash manifest in
`Other/Source/AppWrap-IniAdapter`. Corresponding source carries these records and
the exact compiled include; replay uses that include. Engine and compiler pins and
GPL notices stay unchanged. Compiler input evidence records the include and manifest.
This is a modified-source build, not a claim of upstream byte identity.

Corresponding source preserves its hierarchy: only top-level launcher includes
map to the bundle root; segments, languages, adapter evidence and nested plugins
retain relative paths. The root Registry.nsh wrapper and Segments/Registry.nsh
are separate files. All canonical destinations are preflighted case-insensitively
before the first write, and CreateNew prevents a later competing file from being
overwritten. Duplicate or conflicting recipe inventory paths are rejected.

Pure encoder/transform/bundle checks and a separately reviewed original pinned
NSIS scalar/enumerator fixture must pass before a whole application retry. That
fixture covers canonical non-ASCII UTF16 and legacy ASCII, repeated enumeration
and rewinds. Documentation and source review are not runtime proof.
