# heya-scan

Rules that a scan of media folders needs, whatever database it writes to.

- `Version` is the size and the time of a file. `Version::is` says whether a file on the disk is the saved one. A share and the disk behind it tell the same time with another precision, and that is no change.
- `prove` looks at a sample of saved files in a folder. `Proof::holds` says whether it is the folder that was scanned: another disk in its place has other files. Use it when the number of a folder changed, or when a library gets a new address.
- `too_many` says when so much is gone at once that a person has to answer. A disk may be away.

A folder that does not answer is an error and never a proof. The crate knows no database: who uses it brings the saved files and keeps the result.

## Tests

`cargo test -p heya-scan` needs nothing else.
