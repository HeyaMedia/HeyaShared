//! Individual decisions for callers that receive catalog data in stages.
pub use crate::evidence::{
    AlbumTitle, EVERYONE, TitleEvidence, after_number, agreed_shop_id, album_readings, bare_song,
    base, combine_numbers, disc, everyone, fold, isrc, issued, leads, name_key, plain, same_name,
    same_volume, shop_number, store_number, tagged_number, title_pick, unguested, unique_barcode,
    unique_isrc, untagged,
};
pub use crate::release::{held, on_release, same_title, supports_identifier};

pub use crate::acoustic::{Assessment, Local, Verdict, assess, judge as fingerprint};
pub use crate::release::{barcode_target, credited as barcode_credit, holds as barcode_holds};

pub use crate::edition::{
    Score as EditionScore, Tags as EditionTags, select as select_edition, stays as edition_stays,
};

pub use crate::storefront::{
    ALIKE, Compare, Coverage, Held, Proof, against_list, album_credit, comparison, song_check,
    song_credit, store_title, winner,
};
pub use crate::versions::{
    Agreement, Rule, SAME_CUT_MS, SAME_ENTRY_MS, Word, agreement, same_cut, words,
};

/// Rules for comparing files with lists of recordings.
pub mod listed {
    pub use crate::listed::tagged::{alike, another_remixer, lengths_differ};
    pub use crate::listed::{
        Advisory, Offer, Song, Version, accepts, agreement, alone, base, chosen, contradicts, key,
        offered_by, own_place, supported, titled,
    };
}

/// Compare alternative versions without doing a lookup.
pub mod version {
    pub use crate::song_version::crossed::{crossed, dj_release, live_album, replacement, sides};
    pub use crate::song_version::rules::File;
    pub use crate::song_version::takes::{Place, joined, leaves, near_album, on_album, take};
    pub use crate::song_version::{Search, letters, on_named_album, parts};
}
