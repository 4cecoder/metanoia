use mediagrab::url::{
    extract_youtube_video_id, is_valid_youtube_id, parse_timestamp, parse_url, MediaKind,
    ParsedTarget,
};

#[test]
fn youtube_url_table_45_forms() {
    let cases: &[(&str, &str, Option<f64>)] = &[
        // Standard watch URLs
        ("https://www.youtube.com/watch?v=dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("http://www.youtube.com/watch?v=dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("https://youtube.com/watch?v=dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("https://m.youtube.com/watch?v=dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("https://music.youtube.com/watch?v=dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL123&index=2", "dQw4w9WgXcQ", None),
        ("https://www.youtube.com/watch?feature=player_embedded&v=dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("www.youtube.com/watch?v=dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("youtube.com/watch?v=dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("m.youtube.com/watch?v=dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("music.youtube.com/watch?v=dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        // Timestamps on watch URLs
        ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42", "dQw4w9WgXcQ", Some(42.0)),
        ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42s", "dQw4w9WgXcQ", Some(42.0)),
        ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1m30s", "dQw4w9WgXcQ", Some(90.0)),
        ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1h2m3s", "dQw4w9WgXcQ", Some(3723.0)),
        ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&start=15", "dQw4w9WgXcQ", Some(15.0)),
        ("https://www.youtube.com/watch?v=dQw4w9WgXcQ#t=2m10s", "dQw4w9WgXcQ", Some(130.0)),
        ("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=12.5", "dQw4w9WgXcQ", Some(12.5)),
        // youtu.be short URLs
        ("https://youtu.be/dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("http://youtu.be/dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("https://youtu.be/dQw4w9WgXcQ?t=95", "dQw4w9WgXcQ", Some(95.0)),
        ("https://youtu.be/dQw4w9WgXcQ?si=abc123&t=1m05s", "dQw4w9WgXcQ", Some(65.0)),
        ("https://youtu.be/dQw4w9WgXcQ#t=30s", "dQw4w9WgXcQ", Some(30.0)),
        ("youtu.be/dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("https://www.youtu.be/BaW_jenozKc", "BaW_jenozKc", None),
        // Shorts
        ("https://www.youtube.com/shorts/BaW_jenozKc", "BaW_jenozKc", None),
        ("https://youtube.com/shorts/BaW_jenozKc?feature=share", "BaW_jenozKc", None),
        ("https://m.youtube.com/shorts/BaW_jenozKc?t=5", "BaW_jenozKc", Some(5.0)),
        ("youtube.com/shorts/BaW_jenozKc", "BaW_jenozKc", None),
        // Embed / nocookie
        ("https://www.youtube.com/embed/dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("https://www.youtube.com/embed/dQw4w9WgXcQ?start=120", "dQw4w9WgXcQ", Some(120.0)),
        ("https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("https://youtube-nocookie.com/embed/dQw4w9WgXcQ?start=33", "dQw4w9WgXcQ", Some(33.0)),
        ("youtube-nocookie.com/embed/dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        // Legacy /v/, /e/, /live/
        ("https://www.youtube.com/v/dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("https://www.youtube.com/e/dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("https://www.youtube.com/live/dQw4w9WgXcQ", "dQw4w9WgXcQ", None),
        ("https://www.youtube.com/live/dQw4w9WgXcQ?t=10", "dQw4w9WgXcQ", Some(10.0)),
        // Attribution link
        (
            "https://www.youtube.com/attribution_link?a=abc&u=%2Fwatch%3Fv%3DdQw4w9WgXcQ%26feature%3Dshare",
            "dQw4w9WgXcQ",
            None,
        ),
        // IDs with hyphens and underscores
        ("https://youtu.be/abc-123_XYZ", "abc-123_XYZ", None),
        ("https://www.youtube.com/watch?v=_-09AZaz-_1", "_-09AZaz-_1", None),
        ("https://music.youtube.com/watch?v=_-09AZaz-_1&t=3m", "_-09AZaz-_1", Some(180.0)),
    ];

    for (raw, expected_id, expected_start) in cases {
        let parsed = parse_url(raw);
        assert!(
            matches!(parsed, Ok(ParsedTarget::YouTube(_))),
            "expected YouTube target for {raw}: {parsed:?}"
        );
        if let Ok(ParsedTarget::YouTube(yt)) = parsed {
            assert_eq!(yt.video_id, *expected_id, "video_id mismatch for {raw}");
            assert_eq!(
                yt.start_sec, *expected_start,
                "start_sec mismatch for {raw}"
            );
        }
        assert_eq!(
            extract_youtube_video_id(raw).ok().as_deref(),
            Some(*expected_id),
            "extract_youtube_video_id mismatch for {raw}"
        );
    }
}

#[test]
fn invalid_urls_and_youtube_ids_rejected() {
    let invalid = [
        "",
        "   ",
        "not-a-url",
        "ftp://example.com/audio.mp3",
        "https://www.youtube.com/watch?v=short",
        "https://www.youtube.com/watch?v=toolong123456",
        "https://www.youtube.com/watch?v=bad!char123",
        "https://www.youtube.com/playlist?list=PL12345",
        "https://www.youtube.com/@channelname",
        "https://youtu.be/",
        "https://youtu.be/tooshort",
    ];
    for raw in invalid {
        assert!(
            parse_url(raw).is_err(),
            "expected error for invalid URL: {raw}"
        );
    }
    assert!(is_valid_youtube_id("dQw4w9WgXcQ"));
    assert!(!is_valid_youtube_id("short"));
    assert!(!is_valid_youtube_id("dQw4w9WgXc!"));
}

#[test]
fn direct_media_urls_and_sniffing() {
    let cases = [
        ("https://cdn.example.org/clips/voice.wav", MediaKind::Wav),
        (
            "https://cdn.example.org/clips/voice.mp3?token=1",
            MediaKind::Mp3,
        ),
        ("https://cdn.example.org/clips/voice.m4a", MediaKind::M4a),
        ("https://cdn.example.org/clips/voice.ogg", MediaKind::Ogg),
        ("https://cdn.example.org/clips/voice.opus", MediaKind::Opus),
        ("https://cdn.example.org/clips/voice.flac", MediaKind::Flac),
        ("https://cdn.example.org/clips/voice.webm", MediaKind::Webm),
        ("https://cdn.example.org/clips/voice.aac", MediaKind::Aac),
        ("https://cdn.example.org/download?id=99", MediaKind::Unknown),
    ];

    for (raw, expected) in cases {
        let parsed = parse_url(raw);
        assert!(
            matches!(parsed, Ok(ParsedTarget::DirectMedia { .. })),
            "expected DirectMedia for {raw}: {parsed:?}"
        );
        if let Ok(ParsedTarget::DirectMedia { hint, .. }) = parsed {
            assert_eq!(hint, expected, "hint mismatch for {raw}");
        }
    }

    assert_eq!(
        MediaKind::from_content_type("audio/mpeg; charset=binary"),
        MediaKind::Mp3
    );
    assert_eq!(MediaKind::from_content_type("audio/x-wav"), MediaKind::Wav);
    assert_eq!(
        MediaKind::from_content_type("audio/webm; codecs=opus"),
        MediaKind::Webm
    );
    assert_eq!(MediaKind::from_content_type("audio/mp4"), MediaKind::M4a);
    assert_eq!(
        MediaKind::from_magic_bytes(b"RIFF\x24\x00\x00\x00WAVEfmt "),
        MediaKind::Wav
    );
    assert_eq!(MediaKind::from_magic_bytes(b"OggS\x00\x02"), MediaKind::Ogg);
    assert_eq!(
        MediaKind::from_magic_bytes(b"fLaC\x00\x00"),
        MediaKind::Flac
    );
    assert_eq!(MediaKind::from_magic_bytes(b"ID3\x03\x00"), MediaKind::Mp3);
    assert_eq!(parse_timestamp("1h2m3s"), Some(3723.0));
    assert_eq!(parse_timestamp("invalid"), None);
}
