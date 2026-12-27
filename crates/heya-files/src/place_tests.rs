use super::*;
use crate::smb::{Password, Server};

const DATA: &[u8] = b"the sound of an invented song";

async fn bring(place: &Place, to: &str) -> Result<Step, Error> {
    let cancel = CancellationToken::new();
    let size = DATA.len() as u64;
    place
        .bring(DATA, size, Path::new(to), &cancel, |_| {})
        .await
}

async fn names(place: &Place, dir: &str) -> Vec<String> {
    let mut names: Vec<String> = match place.volume().list(Path::new(dir)).await {
        Ok(found) => found
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect(),
        Err(crate::Error::NotFound(_)) => Vec::new(),
        Err(error) => panic!("{error}"),
    };
    names.sort();
    names
}

/// The same for a local folder and for a share.
async fn a_file_comes_moves_leaves_and_returns(place: Place) {
    let (old, new) = ("Loose/song.flac", "Band/First Album/01 Song.flac");
    let step = bring(&place, old).await.unwrap();
    assert_eq!(step.sha256, Some(Sha256::digest(DATA).into()));
    assert_eq!((step.from.as_ref(), step.size), (None, 29));
    // Nothing but the file is there, and its name is taken now.
    assert_eq!(names(&place, "Loose").await, ["song.flac"]);
    assert!(matches!(bring(&place, old).await, Err(Error::Taken)));

    let file = place.seen(Path::new(old)).await.unwrap().unwrap();
    let moved = place.relocate(Path::new(old), Path::new(new), file).await;
    let moved = moved.unwrap();
    assert_eq!(moved.file_before, moved.file_after);
    assert!(place.seen(Path::new(old)).await.unwrap().is_none());

    // A taken name, a missing file and another file are all refused.
    bring(&place, old).await.unwrap();
    let again = place.seen(Path::new(old)).await.unwrap().unwrap();
    let result = place.relocate(Path::new(old), Path::new(new), again).await;
    assert!(matches!(result, Err(Error::Taken)), "{result:?}");
    let result = place.relocate(Path::new("Loose/no.flac"), Path::new("x"), file);
    assert!(matches!(result.await, Err(Error::Gone)));
    let wrong = Seen {
        size: 5,
        modified_us: 0,
    };
    let result = place.relocate(Path::new(old), Path::new("x"), wrong).await;
    assert!(matches!(result, Err(Error::Changed)));
    for path in ["../x", "/x", "a/../../x", ""] {
        let result = place.relocate(Path::new(old), Path::new(path), again).await;
        assert!(matches!(result, Err(Error::Outside)), "{path}");
    }

    // Into the trash and back, twice moved and back to the first name.
    let removal = Uuid::new_v4();
    let gone = place.discard(removal, Path::new(new), file).await.unwrap();
    assert!(gone.to.starts_with(TRASH));
    place.tidy(Path::new(new)).await.unwrap();
    assert!(names(&place, "Band").await.is_empty());
    place.undo(&gone, removal).await.unwrap();
    assert_eq!(names(&place, "Band/First Album").await, ["01 Song.flac"]);
    // A full folder stays.
    place
        .tidy(Path::new("Band/First Album/02 No.flac"))
        .await
        .unwrap();
    assert_eq!(names(&place, "Band").await, ["First Album"]);
    // The old name is taken by the second copy: nothing is lost.
    assert!(matches!(
        place.undo(&moved, removal).await,
        Err(Error::Taken)
    ));
    let away = Uuid::new_v4();
    let second = place.discard(away, Path::new(old), again).await.unwrap();
    place.undo(&moved, removal).await.unwrap();
    assert_eq!(names(&place, "Loose").await, ["song.flac"]);
    assert!(place.seen(&second.to).await.unwrap().is_some());

    // A copy that is cancelled or too short leaves nothing.
    let cancel = CancellationToken::new();
    let to = Path::new("Half/a.flac");
    let result = place.bring(DATA, 100, to, &cancel, |_| {}).await;
    assert!(matches!(result, Err(Error::Changed)));
    cancel.cancel();
    let result = place.bring(tokio::io::empty(), 1, to, &cancel, |_| {});
    assert!(matches!(
        result.await,
        Err(Error::Cancelled | Error::Changed)
    ));
    assert!(names(&place, "Half").await.is_empty());

    let large = vec![7; 5 * CHUNK + 3];
    let (to, mut last) = (Path::new("Films/large.mkv"), 0);
    let cancel = CancellationToken::new();
    let size = large.len() as u64;
    let step = place.bring(&large[..], size, to, &cancel, |done| last = done);
    assert_eq!((step.await.unwrap().size, last), (size, size));

    let (all, free) = place.space().await.unwrap();
    assert!(all >= free && free > 0);

    let known = place.volume().identity().await.unwrap().stable;
    let same = place.clone().known_as(known);
    bring(&same, "Known/a.flac").await.unwrap();
    let other = place.clone().known_as("another folder".into());
    assert!(matches!(
        bring(&other, "Known/b.flac").await,
        Err(Error::OtherFolder)
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn in_a_local_folder() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let place = Place::local(&root);
    a_file_comes_moves_leaves_and_returns(place.clone()).await;

    let from = Path::new("Loose/song.flac");
    let file = place.seen(from).await.unwrap().unwrap();
    let link = place
        .hardlink(from, Path::new("Linked/song.flac"), file)
        .await;
    let link = link.unwrap();
    assert_eq!(link.file_before, link.file_after);
    // Taking the second name back leaves the first.
    place.undo(&link, Uuid::new_v4()).await.unwrap();
    assert!(place.seen(from).await.unwrap().is_some());

    // No name leads through a link.
    std::os::unix::fs::symlink("/tmp", root.join("away")).unwrap();
    assert!(matches!(
        bring(&place, "away/a.flac").await,
        Err(Error::Outside)
    ));
}

/// `HEYA_TEST_SHARE` is `PORT/SHARE/USER/PASSWORD` of an empty share on this
/// computer that may be filled. `scripts/test-share` starts one.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a share, see scripts/test-share"]
async fn on_a_share() {
    let share = std::env::var("HEYA_TEST_SHARE").expect("HEYA_TEST_SHARE");
    let [port, share, user, password] = share.split('/').collect::<Vec<_>>()[..] else {
        panic!("PORT/SHARE/USER/PASSWORD");
    };
    let server = Server {
        id: Uuid::new_v4(),
        host: "127.0.0.1".into(),
        port: port.parse().unwrap(),
        share: share.into(),
        username: Some(Password::new(user.into())),
        password: Some(Password::new(password.into())),
        blocked: false,
        updated_at: chrono::Utc::now(),
    };
    let root = format!("run {}", Uuid::new_v4().simple());
    let client = smb::client(&server, Purpose::Scan);
    client.make_folder(&root).await.unwrap();
    let place = Place::share(&server, &root);
    a_file_comes_moves_leaves_and_returns(place.clone()).await;

    let from = Path::new("Loose/song.flac");
    let file = place.seen(from).await.unwrap().unwrap();
    let link = place.hardlink(from, Path::new("Linked/song.flac"), file);
    assert!(matches!(link.await, Err(Error::Unsupported)));
    // A share takes names that differ only in case for the same.
    let result = bring(&place, "Loose/SONG.flac").await;
    assert!(matches!(result, Err(Error::Taken)), "{result:?}");
    // Names with a dot at the end stay reachable, also as a folder.
    for name in ["Odd./a.flac", "Odd./Vol. 1./b."] {
        bring(&place, name).await.unwrap();
        let file = place.seen(Path::new(name)).await.unwrap().unwrap();
        let gone = place.discard(Uuid::new_v4(), Path::new(name), file).await;
        place.undo(&gone.unwrap(), Uuid::new_v4()).await.unwrap();
        assert!(place.seen(Path::new(name)).await.unwrap().is_some());
    }
    let found = names(&place, "").await;
    assert!(found.contains(&"Odd.".to_owned()), "{found:?}");
}

#[test]
fn names_that_every_disk_keeps() {
    let clean = |name| clean_name(name).unwrap_or_default();
    assert_eq!(clean("What: A/B \"Test\"?"), "What - A-B 'Test'");
    assert_eq!(clean("  The  End... "), "The End");
    assert_eq!(clean("con.mkv"), "_con.mkv");
    assert_eq!(clean("Com9"), "_Com9");
    assert_eq!(clean("Comb.mkv"), "Comb.mkv");
    assert_eq!(clean("Vol. 1.flac"), "Vol. 1.flac");
    assert_eq!(clean("..."), "");
    let long = clean(&format!("{}.flac", "é".repeat(300)));
    assert!(long.len() <= 240 && long.ends_with("é.flac"));
}
