# Retained-folder reinstall safety gate

The normal installer still refuses an existing folder without an AppWrap
install receipt. Do not use the normal new-install rollback on a retained
folder. That rollback can remove the root recursively.

The Windows test-only prerequisite in
`crates/runtime/src/retained_directory.rs` holds the exact root and its
ancestors, then verifies the approved top-level names. It does not enumerate
inside retained data or read a retained legacy file. It rejects links,
unexpected entries, changed identities, missing entries, and files with
additional hard links. A native test proves that a late unknown file stops
the recheck and remains intact. The proof is not a lock on creating new files
in the root.

A second test-only check writes one small top-level payload with a reviewed
name, size, and digest. Windows creates it only if the name is free. The check
keeps its new file handle, verifies the written bytes, and uses only that
handle for rollback. The tests inject failure before creation and after
writing, add a file with the same name just before creation, and add a late
unknown file. The new payload is the only file eligible for rollback. Existing
file contents remain unchanged.
Run the native tests with:

    cargo test --locked -p appwrap-runtime retained_directory

Before using this check in a live installation:

1. Bind a bounded removal record to the exact default per-user path, signed
   package identity, and retained entries. Verify the current paths even
   when the record matches. The record is not permission to modify retained
   files.
2. Write only reviewed payload files. Open new names without replacement.
   Keep the root and relevant parents held. Do not use the general upgrade
   backup to copy the retained tree.
3. Journal exact created entries and qualify rollback before and after output
   exists. Use a separate cleanup path that never removes the root or
   descends into retained directories. If interrupted recovery cannot prove
   ownership of a file, keep it and stop.
4. Use a disposable Windows VM to verify normal removal, immediate
   reinstall, saved-data readback, and repeated removal. Keep the current
   installer workflow until those checks pass.

This source change does not write or trust a removal record, install an
application, qualify live rollback, or recover after a process stops.
