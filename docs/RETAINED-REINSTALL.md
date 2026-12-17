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

A fresh admission test also checks three simulated interruption states.
It closes the old handles, then tries the retained folder with an empty,
partial, or complete payload file. Without a trustworthy record that binds
the file to the attempt, it refuses all three and leaves the files in place.
This does not test a process crash or power loss. A file name and matching
bytes do not prove ownership.

## Test-only removal record

`cargo test --locked -p appwrap-core retained_removal_record` verifies a
small signed record with a test issuer. A caller must pin the issuer outside
the record and supply independently checked identity values: the exact
signed package hash, default per-user folder, parent and root IDs, retained
top-level names and IDs, and an expected request nonce. The verifier checks
the exact signed bytes and stops on changed fields, an unknown issuer,
invalid structure, or a stale completion time.

This test does not identify an issuer that can attest to a live uninstall.
Another process in the user's account can create ordinary user files or
produce a user-bound DPAPI marker. Neither proves that AppWrap finished
removal. The package signing key must not ship with the installer. Do not use
this format for live reinstall until an independent issuer and reliable nonce
consumption are available and tested. There is no live issuer or receipt
persistence in this prototype.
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

## Test-only one-time claim

The scratch ledger creates a new marker only after it verifies the signed
record. Creation never overwrites an existing name. The marker stores a hash
of the exact verified record and flushes its contents. A marker that is empty
or incomplete still blocks the nonce. No retry can read, reset, or delete it.
The marker does not prove that a payload was created or that removal finished.

This trace assumes an existing ledger outside the retained folder under
independent control. The tests use a disposable folder and a test issuer.
They do not prove that a same-user program cannot change or remove the
ledger. They also do not prove persistence across a system power loss or
rollback to an earlier disk state. No recovery or reinstall code uses the
ledger. Do not ship the test key or use a user-writable marker to authorize
reinstall. Keep the installed-product guard in place.
