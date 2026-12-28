# smb2 0.44.0 with two changes

A copy of [smb2](https://github.com/vdavid/smb2) 0.44.0 from crates.io, under its MIT or Apache 2.0 license.

The crate sends a period or space at the end of a name as the private-use character that Macs write (U+F029, U+F028), with no way to turn that off. A NAS that was filled by other programs stores the plain character, so the server answered "not found" for 37 album folders. 0.45.2 does the same.

`encode_name` in `src/name.rs` now sends a name followed by NUL with that last character as itself. NUL cannot be part of a file name. `crates/heya-files/src/smb/client.rs` tries the Mac form first, then the plain one.

A caller that gives up while the crate reconnects could leave the connection open but without a session. Every later call then failed, and nothing dialed again. `HalfBuilt` in `src/client/connection.rs` marks such a connection as dead, so the next call starts over.

The manifest also has no examples, development dependencies or `smol` and `serde` features. Heya uses none, and they would have entered the lockfiles.

`SHA256SUMS` records every file. Remove this copy when the crate can do the same.
`rustfmt.toml` keeps formatting off, so the files stay as published.
