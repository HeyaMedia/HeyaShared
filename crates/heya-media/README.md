# heya-media

Reads what media files, and the files beside them, say about themselves. It needs FFmpeg and FFprobe on the `PATH`.

- `files` tells what a file is by its name and place: a video, an extra, a subtitle, a poster, or nothing of interest.
- `probe` reads streams, chapters and tags. It also runs programs such as FFmpeg with a limit for time and output. Implement `Tools` to start them at a low priority or one after another.
- `sidecar` reads NFO and `.plexmatch` files, and `nfo` writes NFO files. A file of another program keeps its values and gets only what is missing.
- `low` lets a program or a thread give way to everything else on the computer.
- `companions` finds the files that belong to a video, a song or a book.
- `subtitles` reads the language and the video of a subtitle file from its name.

Files come from `heya-files`, so that a folder and an SMB share read alike.
