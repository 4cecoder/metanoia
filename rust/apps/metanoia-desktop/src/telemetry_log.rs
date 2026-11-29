//! Voice and system log: the newest telemetry events shown in the Voice tab's log panel.
//!
//! The desktop records navigation and narration state changes into `metanoia-telemetry`;
//! this module only selects and formats what the panel shows. Clearing the panel hides
//! events up to a timestamp rather than emptying the journal.

use metanoia_telemetry::{Event, EventKind, Filter, Telemetry};

/// Rows shown when the panel is collapsed.
pub const LOG_LIMIT: usize = 8;
/// Rows shown when the panel is expanded.
pub const LOG_LIMIT_EXPANDED: usize = 60;

/// Newest-first events from `oldest_first`, skipping anything at or before `cleared_at_ms`,
/// capped at `limit`.
pub fn visible(oldest_first: &[Event], cleared_at_ms: Option<u64>, limit: usize) -> Vec<Event> {
    oldest_first
        .iter()
        .rev()
        .filter(|e| cleared_at_ms.is_none_or(|t| e.ts_ms > t))
        .take(limit)
        .cloned()
        .collect()
}

/// One printable row: `name`, its fields as `key=value`, then the result and duration when
/// the event has them.
pub fn line(event: &Event) -> String {
    let mut out = event.name.clone();
    for (key, value) in &event.fields {
        let text = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_string);
        out.push_str(&format!(" {key}={text}"));
    }
    match event.ok {
        Some(true) => out.push_str("  ok"),
        Some(false) => out.push_str("  fail"),
        None => {}
    }
    if let Some(dur) = event.dur_ms {
        out.push_str(&format!("  {dur:.1} ms"));
    }
    out
}

/// The newest `limit` events from `telemetry`, filtered by `cleared_at_ms`, newest first.
pub fn recent_for_panel(
    telemetry: &Telemetry,
    cleared_at_ms: Option<u64>,
    limit: usize,
) -> Vec<Event> {
    // Over-fetch so clearing does not leave the panel shorter than it could be.
    let all = telemetry.recent(limit * 4 + 64, &Filter::default());
    visible(&all, cleared_at_ms, limit)
}

/// Records a navigation (passage change) into telemetry.
pub fn record_passage(telemetry: &Telemetry, book: &str, chapter: u16) {
    let event = telemetry
        .event(EventKind::Screen, "nav.passage")
        .with_field("book", book)
        .with_field("chapter", chapter);
    telemetry.record(event.with_ok(true));
}

/// Records a narration status change into telemetry.
pub fn record_tts_status(telemetry: &Telemetry, status: &str) {
    let event = telemetry
        .event(EventKind::Action, "tts.status")
        .with_field("status", status);
    telemetry.record(event.with_ok(true));
}

#[cfg(test)]
mod tests {
    use super::{line, visible};
    use metanoia_telemetry::{Event, EventKind};

    fn at(ts: u64) -> Event {
        Event::new(ts, EventKind::Action, format!("e{ts}"))
    }

    #[test]
    fn visible_is_newest_first_and_capped() {
        let events: Vec<Event> = (1..=5).map(at).collect();
        let names: Vec<String> = visible(&events, None, 3)
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["e5", "e4", "e3"]);
    }

    #[test]
    fn visible_hides_events_at_or_before_the_clear_timestamp() {
        let events: Vec<Event> = (1..=5).map(at).collect();
        let names: Vec<String> = visible(&events, Some(3), 10)
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["e5", "e4"]);
    }

    #[test]
    fn line_shows_result_and_duration_when_present() {
        let plain = at(1);
        assert_eq!(line(&plain), "e1");
        let timed = at(2).with_ok(false).with_dur(12.34);
        assert_eq!(line(&timed), "e2  fail  12.3 ms");
        assert_eq!(line(&at(3).with_ok(true)), "e3  ok");
    }

    #[test]
    fn line_lists_fields_so_navigations_are_distinguishable() {
        let event = at(4)
            .with_field("book", "John")
            .with_field("chapter", 3)
            .with_ok(true);
        assert_eq!(line(&event), "e4 book=John chapter=3  ok");
    }
}
