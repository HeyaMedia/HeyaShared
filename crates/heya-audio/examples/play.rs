//! Plays songs one after the other: `play song.flac next.flac …`

use std::{sync::mpsc, time::Duration};

use heya_audio::engine::{Engine, Track, Update};

fn main() -> Result<(), String> {
    let mut songs = std::env::args().skip(1).map(|path| Track {
        id: path.clone(),
        path: path.into(),
        ..Track::default()
    });
    let engine = Engine::start()?;
    // Songs meet where the first gets quiet and the next gets loud.
    engine.set_crossfade(0.0, false, true, false);
    let (sender, updates) = mpsc::channel();
    engine.listen(move |update| sender.send(update.clone()).is_ok());
    engine.play(songs.next().ok_or("Name a song.")?, 0.0);
    loop {
        match updates.recv_timeout(Duration::from_secs(60)) {
            Ok(Update::Track { id, duration }) => {
                println!("{id} ({duration:.0} s)");
                engine.queue_next(songs.next());
            }
            Ok(Update::Ended { .. }) | Err(_) => return Ok(()),
            Ok(Update::Error { message, .. }) => return Err(message),
            Ok(_) => {}
        }
    }
}
