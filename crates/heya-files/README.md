# heya-files

Folders with media files, on this computer or in an SMB share.

- `Volume` is one folder. `Volume::local` opens a local one. `Volume::Remote(Arc::new(Share::new(…)))` opens a folder of a share, without a mount and with the credentials as a value.
- List, stat, open, and read by ranges or as a stream. FFmpeg reads a file of a share through a private address on this computer.
- A stamp names the version of a file. An object key finds the same file again after a move.
- `Error` tells a file that is gone from a share that does not answer. Never take the second for the first.
- `place` brings files into a folder, moves them and takes them out again, here or on a share without a mount. It never writes over a file and never deletes one: what has to go moves into `.heya-trash`. Each step returns what is needed to undo it. A copy is read back and compared before it gets its name. A share can make no hardlinks through this client.
- `write` changes files in a local folder, on Unix. It replaces or removes only the file that was seen, never writes over another one and never follows a link.
- `mirror` reads a share from a local folder, once saved files prove that both are the same.

The crate knows no database. What a scan saved comes in through `mirror::Book`, `mirror::Prepare` and `Share::reconcile_device`.

`vendor/smb2` is a copy of the SMB client with two changes. See its `HEYA.md`.

## Tests

`cargo test -p heya-files` needs nothing else. `scripts/test-share` also writes to a share, in a container that is gone afterwards. It needs Docker.
