//! Pure logic behind the "Clone a voice" wizard: step transitions, validation, time parsing
//! and formatting, link timestamps, the audio window fetched around a start time, and the
//! duration guidance colours. No egui here, so every rule is unit-tested; the views stay thin.

/// Smallest selection (seconds) the wizard lets the user continue with.
pub const MIN_SELECTION_SECS: f32 = 1.0;
/// Start of the "ideal" reference-clip length band.
pub const IDEAL_MIN_SECS: f32 = 8.0;
/// End of the "ideal" reference-clip length band.
pub const IDEAL_MAX_SECS: f32 = 15.0;
/// Below this the clip is too short to clone well.
pub const WARN_SHORT_SECS: f32 = 5.0;
/// Above this the clip is longer than needed.
pub const WARN_LONG_SECS: f32 = 20.0;
/// Handle nudge step in seconds.
pub const NUDGE_SECS: f32 = 0.1;
/// Seconds of context fetched before the user's start time.
pub const WINDOW_LEAD_SECS: f64 = 25.0;
/// Length of the audio window fetched around a start time.
pub const WINDOW_SECS: f64 = 60.0;
/// With no start time, how much of the source is fetched (whole thing when shorter).
pub const WHOLE_SOURCE_CAP_SECS: f64 = 180.0;

/// The four wizard pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Step {
    #[default]
    Source,
    Trim,
    Transcript,
    Save,
}

impl Step {
    pub const ALL: [Step; 4] = [Step::Source, Step::Trim, Step::Transcript, Step::Save];

    /// 1-based position for the step indicator.
    pub fn number(self) -> usize {
        match self {
            Step::Source => 1,
            Step::Trim => 2,
            Step::Transcript => 3,
            Step::Save => 4,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Step::Source => "Source",
            Step::Trim => "Trim",
            Step::Transcript => "Transcript",
            Step::Save => "Save",
        }
    }

    pub fn next(self) -> Option<Step> {
        match self {
            Step::Source => Some(Step::Trim),
            Step::Trim => Some(Step::Transcript),
            Step::Transcript => Some(Step::Save),
            Step::Save => None,
        }
    }

    pub fn prev(self) -> Option<Step> {
        match self {
            Step::Source => None,
            Step::Trim => Some(Step::Source),
            Step::Transcript => Some(Step::Trim),
            Step::Save => Some(Step::Transcript),
        }
    }
}

/// Which source card is showing its inputs on step 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SourceKind {
    #[default]
    Link,
    File,
    Mic,
}

/// Facts the transitions depend on, gathered from the capture state each frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Gate {
    pub has_audio: bool,
    pub busy: bool,
    pub recording: bool,
    pub selection_secs: f32,
    pub name_ok: bool,
    pub consent: bool,
}

/// Why the user cannot move on, as a short sentence, or `Ok` when they can.
pub fn can_leave(step: Step, gate: &Gate) -> Result<(), &'static str> {
    match step {
        Step::Source => {
            if gate.busy {
                Err("Still fetching audio.")
            } else if gate.recording {
                Err("Stop recording first.")
            } else if !gate.has_audio {
                Err("Add some audio first.")
            } else {
                Ok(())
            }
        }
        Step::Trim => {
            if !gate.has_audio {
                Err("Add some audio first.")
            } else if gate.selection_secs < MIN_SELECTION_SECS {
                Err("Select at least 1 second.")
            } else {
                Ok(())
            }
        }
        Step::Transcript => Ok(()),
        Step::Save => {
            if !gate.name_ok {
                Err("Give the voice a name.")
            } else if !gate.consent {
                Err("Confirm you have permission.")
            } else {
                Ok(())
            }
        }
    }
}

/// A voice that was just saved (shown on the success screen).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedVoice {
    pub id: String,
    pub label: String,
}

/// Wizard navigation state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WizardState {
    pub open: bool,
    pub step: Step,
    pub source: SourceKind,
    /// Optional "start near" text typed on the link card.
    pub start_near: String,
    /// Set after a successful save; switches step 4 to the success screen.
    pub saved: Option<SavedVoice>,
    /// A Paste click is waiting for the clipboard text to arrive.
    pub awaiting_paste: bool,
    /// Short note under the success buttons (export result or error).
    pub export_note: Option<(String, bool)>,
}

impl WizardState {
    /// Opens the wizard on step 1 (keeps any audio already loaded).
    pub fn open(&mut self) {
        self.open = true;
        self.step = Step::Source;
        self.saved = None;
        self.export_note = None;
        self.awaiting_paste = false;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.awaiting_paste = false;
    }

    /// Moves to the next step when `gate` allows it. Step 4 has no Next (it saves instead).
    pub fn advance(&mut self, gate: &Gate) -> Result<Step, &'static str> {
        can_leave(self.step, gate)?;
        match self.step.next() {
            Some(next) => {
                self.step = next;
                Ok(next)
            }
            None => Err("Nothing after Save."),
        }
    }

    /// Moves to the previous step. Not possible from step 1 or from the success screen.
    pub fn back(&mut self) -> Option<Step> {
        if self.saved.is_some() {
            return None;
        }
        let prev = self.step.prev()?;
        self.step = prev;
        Some(prev)
    }

    /// A new clip finished loading: from step 1 jump straight to the trimmer.
    pub fn on_clip_loaded(&mut self) {
        if self.open && self.step == Step::Source {
            self.step = Step::Trim;
        }
    }

    /// Clipboard text arrived after a Paste click. Returns the text to use as the link.
    pub fn take_paste(&mut self, text: &str) -> Option<String> {
        if !self.awaiting_paste {
            return None;
        }
        self.awaiting_paste = false;
        let t = text.trim();
        (!t.is_empty()).then(|| t.to_string())
    }
}

/// How the selection length reads against the guidance band.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guidance {
    /// 8 to 15 s.
    Ideal,
    /// Usable but outside the ideal band.
    Fine,
    /// Under 5 s or over 20 s.
    Warn,
}

pub fn duration_guidance(secs: f32) -> Guidance {
    if !(WARN_SHORT_SECS..=WARN_LONG_SECS).contains(&secs) {
        Guidance::Warn
    } else if (IDEAL_MIN_SECS..=IDEAL_MAX_SECS).contains(&secs) {
        Guidance::Ideal
    } else {
        Guidance::Fine
    }
}

/// Short guidance sentence for a selection of `secs`.
pub fn guidance_text(secs: f32) -> &'static str {
    if secs < WARN_SHORT_SECS {
        "Too short. Aim for 8-15 s."
    } else if secs > WARN_LONG_SECS {
        "Too long. Aim for 8-15 s."
    } else if (IDEAL_MIN_SECS..=IDEAL_MAX_SECS).contains(&secs) {
        "Ideal length."
    } else {
        "Fine. 8-15 s is ideal."
    }
}

/// Parses a time such as `1:44`, `104`, `1:44.5`, `1:02:03`, `1m44s`, `104s`, or `1m`.
/// Returns seconds, or `None` for empty, negative, or malformed input.
pub fn parse_time(input: &str) -> Option<f32> {
    let s = input.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    let value = if s.contains(':') {
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() > 3 || parts.iter().any(|p| p.trim().is_empty()) {
            return None;
        }
        let mut total = 0.0_f64;
        for (i, part) in parts.iter().enumerate() {
            let v: f64 = part.trim().parse().ok()?;
            // Only the last part may carry a fraction; the rest are whole numbers.
            if i + 1 < parts.len() && v.fract() != 0.0 {
                return None;
            }
            total = total * 60.0 + v;
        }
        total
    } else if s.chars().any(|c| matches!(c, 'h' | 'm' | 's')) {
        parse_hms(&s)?
    } else {
        s.parse::<f64>().ok()?
    };
    (value.is_finite() && value >= 0.0).then_some(value as f32)
}

/// `1h2m3s`-style durations; a trailing bare number counts as seconds (`1m44`).
fn parse_hms(s: &str) -> Option<f64> {
    let mut total = 0.0;
    let mut num = String::new();
    let mut seen_any = false;
    for c in s.chars() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
            continue;
        }
        let mult = match c {
            'h' => 3600.0,
            'm' => 60.0,
            's' => 1.0,
            _ => return None,
        };
        let v: f64 = num.parse().ok()?;
        num.clear();
        total += v * mult;
        seen_any = true;
    }
    if !num.is_empty() {
        total += num.parse::<f64>().ok()?;
        seen_any = true;
    }
    seen_any.then_some(total)
}

/// Formats seconds as `m:ss.s` (`1:44.0`), or `h:mm:ss.s` from one hour.
pub fn format_time(secs: f32) -> String {
    let tenths = (secs.max(0.0) * 10.0).round() as u64;
    let whole = tenths / 10;
    let frac = tenths % 10;
    let (h, m, s) = (whole / 3600, (whole / 60) % 60, whole % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}.{frac}")
    } else {
        format!("{m}:{s:02}.{frac}")
    }
}

/// Reads a `t=` / `start=` timestamp from a link's query or fragment.
pub fn link_start_time(url: &str) -> Option<f32> {
    let tail = url.split_once('?').map_or(url, |(_, q)| q);
    let tail = tail.replace('#', "&");
    tail.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        matches!(k, "t" | "start").then(|| parse_time(v)).flatten()
    })
}

/// What to ask the grabber for, and where that window starts on the source's timeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrabPlan {
    pub start_sec: f64,
    pub end_sec: Option<f64>,
    pub max_duration_sec: Option<f64>,
}

/// With a start time: 60 s starting 25 s before it (clamped at 0). Without: the source from 0,
/// capped at three minutes (so a shorter source comes back whole).
pub fn plan_grab(near: Option<f32>) -> GrabPlan {
    match near {
        Some(t) => {
            let start = (f64::from(t) - WINDOW_LEAD_SECS).max(0.0);
            GrabPlan {
                start_sec: start,
                end_sec: Some(start + WINDOW_SECS),
                max_duration_sec: None,
            }
        }
        None => GrabPlan {
            start_sec: 0.0,
            end_sec: None,
            max_duration_sec: Some(WHOLE_SOURCE_CAP_SECS),
        },
    }
}

/// The start time to honour: the typed "start near" field wins, then the link's own timestamp.
pub fn effective_start(url: &str, typed: &str) -> Option<f32> {
    parse_time(typed).or_else(|| link_start_time(url))
}

/// Default selection (local seconds) once a window is fetched: 10 s from the start time.
pub fn default_selection(near_local: f32, duration: f32) -> (f32, f32) {
    let start = near_local.clamp(0.0, (duration - 1.0).max(0.0));
    (start, (start + 10.0).min(duration))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> Gate {
        Gate {
            has_audio: true,
            selection_secs: 10.0,
            name_ok: true,
            consent: true,
            ..Gate::default()
        }
    }

    #[test]
    fn parses_common_time_forms() {
        assert_eq!(parse_time("1:44"), Some(104.0));
        assert_eq!(parse_time("104"), Some(104.0));
        assert_eq!(parse_time("1:44.5"), Some(104.5));
        assert_eq!(parse_time(" 0:05 "), Some(5.0));
        assert_eq!(parse_time("1:02:03"), Some(3723.0));
        assert_eq!(parse_time("1m44s"), Some(104.0));
        assert_eq!(parse_time("104s"), Some(104.0));
        assert_eq!(parse_time("2m"), Some(120.0));
        assert_eq!(parse_time("1m44"), Some(104.0));
        assert_eq!(parse_time("104.5"), Some(104.5));
    }

    #[test]
    fn rejects_bad_times() {
        for bad in [
            "", "  ", "abc", "-5", "1:", ":30", "1.5:30", "1:2:3:4", "1x2", "nan",
        ] {
            assert_eq!(parse_time(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn formats_times() {
        assert_eq!(format_time(104.0), "1:44.0");
        assert_eq!(format_time(104.5), "1:44.5");
        assert_eq!(format_time(0.0), "0:00.0");
        assert_eq!(format_time(3723.0), "1:02:03.0");
        assert_eq!(format_time(-3.0), "0:00.0");
        assert_eq!(parse_time(&format_time(104.5)), Some(104.5));
    }

    #[test]
    fn reads_link_timestamps() {
        assert_eq!(
            link_start_time("https://youtu.be/Qh0KZNozuUw?t=104"),
            Some(104.0)
        );
        assert_eq!(
            link_start_time("https://youtu.be/Qh0KZNozuUw?t=1m44s"),
            Some(104.0)
        );
        assert_eq!(
            link_start_time("https://www.youtube.com/watch?v=Qh0KZNozuUw&t=104s"),
            Some(104.0)
        );
        assert_eq!(
            link_start_time("https://www.youtube.com/watch?v=Qh0KZNozuUw&start=90"),
            Some(90.0)
        );
        assert_eq!(
            link_start_time("https://youtu.be/Qh0KZNozuUw#t=1m"),
            Some(60.0)
        );
        assert_eq!(link_start_time("https://youtu.be/Qh0KZNozuUw"), None);
    }

    #[test]
    fn plans_a_window_around_the_start() {
        let p = plan_grab(Some(104.0));
        assert_eq!(p.start_sec, 79.0);
        assert_eq!(p.end_sec, Some(139.0));
        let early = plan_grab(Some(10.0));
        assert_eq!(early.start_sec, 0.0);
        assert_eq!(early.end_sec, Some(60.0));
        let whole = plan_grab(None);
        assert_eq!(whole.start_sec, 0.0);
        assert_eq!(whole.end_sec, None);
        assert_eq!(whole.max_duration_sec, Some(180.0));
    }

    #[test]
    fn typed_start_beats_link_timestamp() {
        let url = "https://youtu.be/x?t=30";
        assert_eq!(effective_start(url, "1:44"), Some(104.0));
        assert_eq!(effective_start(url, ""), Some(30.0));
        assert_eq!(effective_start(url, "junk"), Some(30.0));
        assert_eq!(effective_start("https://youtu.be/x", ""), None);
    }

    #[test]
    fn default_selection_is_ten_seconds_from_the_start() {
        assert_eq!(default_selection(25.0, 60.0), (25.0, 35.0));
        assert_eq!(default_selection(58.0, 60.0), (58.0, 60.0));
        assert_eq!(default_selection(100.0, 60.0), (59.0, 60.0));
    }

    #[test]
    fn guidance_bands() {
        assert_eq!(duration_guidance(4.9), Guidance::Warn);
        assert_eq!(duration_guidance(6.0), Guidance::Fine);
        assert_eq!(duration_guidance(8.0), Guidance::Ideal);
        assert_eq!(duration_guidance(15.0), Guidance::Ideal);
        assert_eq!(duration_guidance(17.0), Guidance::Fine);
        assert_eq!(duration_guidance(20.5), Guidance::Warn);
    }

    #[test]
    fn steps_walk_forward_and_back() {
        let mut w = WizardState::default();
        w.open();
        assert_eq!(w.step, Step::Source);
        assert_eq!(w.step.number(), 1);
        assert_eq!(w.advance(&gate()), Ok(Step::Trim));
        assert_eq!(w.advance(&gate()), Ok(Step::Transcript));
        assert_eq!(w.advance(&gate()), Ok(Step::Save));
        assert!(w.advance(&gate()).is_err());
        assert_eq!(w.back(), Some(Step::Transcript));
        assert_eq!(w.back(), Some(Step::Trim));
        assert_eq!(w.back(), Some(Step::Source));
        assert_eq!(w.back(), None);
    }

    #[test]
    fn cannot_leave_source_without_audio_or_while_busy() {
        let mut w = WizardState::default();
        w.open();
        let none = Gate::default();
        assert_eq!(w.advance(&none), Err("Add some audio first."));
        let busy = Gate {
            busy: true,
            ..gate()
        };
        assert_eq!(w.advance(&busy), Err("Still fetching audio."));
        let rec = Gate {
            recording: true,
            ..gate()
        };
        assert_eq!(w.advance(&rec), Err("Stop recording first."));
        assert_eq!(w.step, Step::Source);
    }

    #[test]
    fn cannot_leave_trim_with_selection_under_one_second() {
        let mut w = WizardState::default();
        w.open();
        w.step = Step::Trim;
        let short = Gate {
            selection_secs: 0.9,
            ..gate()
        };
        assert_eq!(w.advance(&short), Err("Select at least 1 second."));
        let ok = Gate {
            selection_secs: 1.0,
            ..gate()
        };
        assert_eq!(w.advance(&ok), Ok(Step::Transcript));
    }

    #[test]
    fn save_needs_name_and_consent() {
        assert_eq!(
            can_leave(
                Step::Save,
                &Gate {
                    name_ok: false,
                    ..gate()
                }
            ),
            Err("Give the voice a name.")
        );
        assert_eq!(
            can_leave(
                Step::Save,
                &Gate {
                    consent: false,
                    ..gate()
                }
            ),
            Err("Confirm you have permission.")
        );
        assert_eq!(can_leave(Step::Save, &gate()), Ok(()));
    }

    #[test]
    fn success_screen_blocks_back_and_loaded_clip_jumps_to_trim() {
        let mut w = WizardState::default();
        w.open();
        w.on_clip_loaded();
        assert_eq!(w.step, Step::Trim);
        // A clip arriving later (e.g. on another step) does not yank the user around.
        w.step = Step::Transcript;
        w.on_clip_loaded();
        assert_eq!(w.step, Step::Transcript);
        w.step = Step::Save;
        w.saved = Some(SavedVoice {
            id: "a".into(),
            label: "A".into(),
        });
        assert_eq!(w.back(), None);
        // Closed wizard ignores loads.
        let mut closed = WizardState::default();
        closed.on_clip_loaded();
        assert_eq!(closed.step, Step::Source);
    }

    #[test]
    fn paste_only_lands_after_a_paste_click() {
        let mut w = WizardState::default();
        assert_eq!(w.take_paste("https://youtu.be/x"), None);
        w.awaiting_paste = true;
        assert_eq!(
            w.take_paste("  https://youtu.be/x \n"),
            Some("https://youtu.be/x".into())
        );
        assert!(!w.awaiting_paste);
        w.awaiting_paste = true;
        assert_eq!(w.take_paste("   "), None);
    }
}
