# heya-keys

Seals saved passwords and tokens with a key in a private file. The database holds only the sealed text.

- `Keys::load` reads the key, or makes it once. It refuses a file that others may read.
- `seal` and `open` bind each text to a scope, such as the account that it belongs to. A text that is copied to another row does not open.
- `mac` signs with a key of its own for each purpose.

Without the file, nobody can open what was sealed. Keep it in the backup, and out of the database and the log.
