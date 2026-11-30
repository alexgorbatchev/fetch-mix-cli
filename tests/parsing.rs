mod common;
use fetch_mix_cli::{cache::Cache, parser};

#[test]
fn real_tracklist_formats_and_skips() {
    let (tracks, skipped) = parser::parse(
        "Ignored - Header\n== Tracklist ==\n# [00:00] Intro - Welcome\n# [00:31] Bicep - Glue [Label]\n* 02. Artist – Another – Remix\n03. ID - ID\n04. Untitled - Untitled\n=== Related mixes\nOther - Ignore",
    );
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].artist, "Bicep");
    assert_eq!(tracks[0].timestamp, "00:31");
    assert_eq!(tracks[1].title, "Another - Remix");
    assert_eq!(skipped.len(), 3);
    let (tracks, _) = parser::parse(
        "1. [Artist](https://example.com) - [Title](https://example.org)\n02:30 Other - Tune\nNo separator",
    );
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].artist, "Artist");
    assert_eq!(tracks[0].title, "Title");
    assert_eq!(tracks[1].timestamp, "02:30");
    assert_eq!(parser::normalize_timestamp("05:30", true), "00:05:30");
    assert_eq!(parser::normalize_timestamp("bad", true), "bad");
    assert_eq!(parser::format_duration(3661.8), "1:01:01");
    assert_eq!(parser::format_duration(61.0), "1:01");
}

#[test]
fn section_headings_numbers_and_unknown_names() {
    let names = |text: &str| {
        parser::parse(text)
            .0
            .into_iter()
            .map(|track| track.raw_string)
            .collect::<Vec<_>>()
    };
    // Deeper headings divide a section; its own level ends it.
    assert_eq!(
        names(
            "Skip - This\n== Tracklist ==\n=== Part 1 ===\n# 808 State - Pacific\n# ID\n=== Part 2 ===\n# [010] 2 Bad Mice - Bombscare\n== Notes ==\nNot - A Track"
        ),
        ["808 State - Pacific", "2 Bad Mice - Bombscare"]
    );
    assert_eq!(
        names("## Tracklist\n### Disc 1\n1. A - B\n### Disc 2\n# C - D\n## Links\nE - F"),
        ["A - B", "C - D"]
    );
    assert_eq!(names("Tracklist\n---------\nA - B\n---\nC - D"), ["A - B"]);
    assert_eq!(
        names("### Tracklist\nA - B\nRelated mixes\nC - D"),
        ["A - B"]
    );
    // Without a tracklist heading the whole page is read.
    assert_eq!(names("A - B\n---\n## Part 2\nC - D"), ["A - B", "C - D"]);
    assert_eq!(
        names("1\\. A - B\\_C\n\\[05:00\\] D \\- E"),
        ["A - B_C", "D - E"]
    );
    assert_eq!(
        names("Artist - ?\n? - Title\nGroove Chronicles - Stone Cold?"),
        ["Groove Chronicles - Stone Cold"]
    );
}

#[test]
fn cache_round_trip_corruption_atomicity_and_safe_names() {
    let dir = common::scratch();
    let cache = Cache::new(dir.path().join("cache"));
    assert!(!cache.dir().exists());
    assert!(cache.get::<Vec<String>>("tracks.json").is_none());
    cache.put("tracks.json", &vec!["A - B"]).unwrap();
    assert_eq!(cache.get::<Vec<String>>("tracks.json").unwrap(), ["A - B"]);
    std::fs::write(cache.dir().join("broken.json"), "{").unwrap();
    assert!(cache.get::<String>("broken.json").is_none());
    assert!(cache.put("../outside", &42).is_err());
    cache.delete("tracks.json").unwrap();
    cache.delete("tracks.json").unwrap();
    assert_eq!(Cache::hash("set"), Cache::hash("set"));
    assert_ne!(Cache::hash("set"), Cache::hash("other"));
}
