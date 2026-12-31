//! Explicit, offline exchange of Greek study progress. The wire model excludes
//! app settings, reminders, personal notes and all other profile contents.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use egui::{RichText, Role, TextEdit, Ui};
use serde::{Deserialize, Serialize};

use super::super::{passages, LESSONS};
use super::{button, set_label, Deck, Progress, Schedule, CARDS, DAY};

const FORMAT: &str = "metanoia.greek.v1";
const LIMIT: usize = 8 * 1024 * 1024;
type Ids = BTreeSet<String>;

#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Identity {
    learner: String,
    device: String,
}

impl Identity {
    fn checked(&self) -> Result<Self, &'static str> {
        let alias = |raw: &str| {
            let value = raw.trim().to_ascii_lowercase();
            if (3..=40).contains(&value.len())
                && value.as_bytes()[0].is_ascii_alphanumeric()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                Ok(value)
            } else {
                Err("Use 3–40 letters, digits, dashes or underscores. Start with a letter or digit.")
            }
        };
        Ok(Self {
            learner: alias(&self.learner)?,
            device: alias(&self.device)?,
        })
    }

    fn read(db: &Path) -> Result<Option<Self>, &'static str> {
        match std::fs::read(db.with_file_name("greek_identity.json")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Ok(bytes) => serde_json::from_slice::<Self>(&bytes)
                .map_err(|_| "The local learner profile is damaged.")?
                .checked()
                .map(Some),
            Err(_) => Err("Could not check the local learner profile."),
        }
    }

    fn bind(&self, db: &Path) -> Result<Self, &'static str> {
        let identity = self.checked()?;
        let existing = Self::read(db)?;
        if existing
            .as_ref()
            .is_some_and(|old| old.learner != identity.learner)
        {
            return Err("This profile is already linked to another learner.");
        }
        if existing.as_ref() != Some(&identity) {
            super::super::save_json(&db.with_file_name("greek_identity.json"), &identity)
                .map_err(|_| "Could not save learner details.")?;
        }
        Ok(identity)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileData {
    format: String,
    learner: String,
    device: String,
    lessons: Ids,
    completed_units: Ids,
    cards: BTreeMap<String, Review>,
    units: BTreeMap<String, Review>,
    history: BTreeMap<i64, Day>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Day {
    lessons: Ids,
    cards: Ids,
    units: Ids,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
struct Review {
    due: i64,
    days: i64,
}

impl Review {
    fn rank(self) -> (i64, i64) {
        let interval = if self.days == 0 { 600 } else { self.days * DAY };
        (self.due / 1000 - interval, self.days)
    }

    fn valid(&self) -> bool {
        (0..=365).contains(&self.days)
            && (0..=253_402_300_799_000).contains(&self.due)
            && self.due % 1000 == 0
    }
}

impl From<&Schedule> for Review {
    fn from(s: &Schedule) -> Self {
        Self {
            due: s.due.saturating_mul(1000),
            days: (s.interval + DAY / 2) / DAY,
        }
    }
}

fn merge_schedule(local: &mut BTreeMap<String, Schedule>, incoming: BTreeMap<String, Review>) {
    for (id, review) in incoming {
        if local
            .get(&id)
            .is_none_or(|old| Review::from(old).rank() < review.rank())
        {
            local.insert(
                id,
                Schedule {
                    due: review.due / 1000,
                    interval: if review.days == 0 {
                        600
                    } else {
                        review.days * DAY
                    },
                },
            );
        }
    }
}

static UNIT_IDS: LazyLock<Ids> = LazyLock::new(passages::valid_keys);
static CARD_IDS: LazyLock<Ids> =
    LazyLock::new(|| CARDS.iter().flatten().map(|c| c.id.clone()).collect());
static LESSON_IDS: LazyLock<Ids> =
    LazyLock::new(|| LESSONS.iter().flatten().map(|l| l.id.clone()).collect());

impl FileData {
    fn parse(bytes: &[u8], local: &Identity) -> Result<Self, &'static str> {
        if bytes.len() > LIMIT {
            return Err("The progress file exceeds 8 MiB.");
        }
        let mut data: Self = serde_json::from_slice(bytes)
            .map_err(|_| "Expected a complete Greek progress JSON file.")?;
        let source = Identity {
            learner: data.learner,
            device: data.device,
        }
        .checked()?;
        if local.checked()?.learner != source.learner {
            return Err("Learner code mismatch. No progress was changed.");
        }
        data.learner = source.learner;
        data.device = source.device;
        if data.format != FORMAT {
            return Err("Unsupported Greek progress format.");
        }
        if !data.lessons.is_subset(&LESSON_IDS)
            || !data.completed_units.is_subset(&UNIT_IDS)
            || !data
                .cards
                .iter()
                .all(|(k, v)| CARD_IDS.contains(k) && v.valid())
            || !data
                .units
                .iter()
                .all(|(k, v)| UNIT_IDS.contains(k) && v.valid())
            || !data.history.iter().all(|(d, a)| {
                (-719_162..=2_932_896).contains(d)
                    && a.lessons.is_subset(&LESSON_IDS)
                    && a.cards.is_subset(&CARD_IDS)
                    && a.units.is_subset(&UNIT_IDS)
            })
        {
            return Err("Unknown study item or invalid date. Check the file and app version.");
        }
        Ok(data)
    }

    fn encode(lessons: &Ids, p: &Progress, identity: &Identity) -> Result<Vec<u8>, &'static str> {
        let map = |entries: &BTreeMap<String, Schedule>| {
            entries
                .iter()
                .map(|(k, v)| (k.clone(), Review::from(v)))
                .collect()
        };
        let identity = identity.checked()?;
        let out = Self {
            learner: identity.learner,
            device: identity.device,
            format: FORMAT.into(),
            lessons: lessons.clone(),
            completed_units: p.completed_units.clone(),
            cards: map(&p.saved),
            units: map(&p.units),
            history: p
                .history
                .iter()
                .map(|(&day, a)| {
                    (
                        day,
                        Day {
                            lessons: a.lessons.clone(),
                            cards: a.cards.clone(),
                            units: a.units.clone(),
                        },
                    )
                })
                .collect(),
        };
        let bytes = serde_json::to_vec(&out).map_err(|_| "Could not encode progress.")?;
        if bytes.len() > LIMIT {
            return Err("Progress exceeds the 8 MiB transfer limit.");
        }
        Ok(bytes)
    }

    fn merge(self, lessons: &mut Ids, p: &mut Progress) {
        lessons.extend(self.lessons);
        p.completed_units.extend(self.completed_units);
        merge_schedule(&mut p.saved, self.cards);
        merge_schedule(&mut p.units, self.units);
        for (date, incoming) in self.history {
            let day = p.today_mut(date);
            day.cards.extend(incoming.cards);
            day.lessons.extend(incoming.lessons);
            day.units.extend(incoming.units);
        }
    }
}

fn read_file(path: &Path, identity: &Identity) -> Result<FileData, &'static str> {
    let mut bytes = Vec::new();
    let file = File::open(path).map_err(|_| "Could not open the file. Check the path.")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("Choose a regular JSON file.");
    }
    file.take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read progress.")?;
    FileData::parse(&bytes, identity)
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<&'static str, &'static str> {
    let mut file = File::create_new(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => {
            "File exists. Choose another name to keep the previous copy."
        }
        _ => "Could not create the file. Choose a writable folder.",
    })?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|_| "Could not finish writing. Discard the incomplete copy.")?;
    Ok("Exported. Send this file to your other device and import it there.")
}

#[derive(Clone, Default)]
struct Transfer {
    path: String,
    identity: Identity,
    bound: bool,
    preview: Option<Arc<FileData>>,
    result: Option<Result<&'static str, &'static str>>,
}

impl Deck {
    pub(in super::super) fn transfer(&mut self, ui: &mut Ui, lessons: &mut Ids, db: &Path) {
        let id = ui.make_persistent_id("greek_transfer");
        let mut transfer = ui.data(|d| d.get_temp::<Transfer>(id)).unwrap_or_else(|| {
            let folder = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(|home| Path::new(&home).join("Downloads"))
                .filter(|f| f.is_dir())
                .unwrap_or_else(|| db.parent().unwrap_or(Path::new(".")).to_owned());
            let existing = Identity::read(db);
            Transfer {
                bound: !matches!(existing, Ok(None)),
                result: existing.as_ref().err().map(|e| Err(*e)),
                identity: existing.ok().flatten().unwrap_or_default(),
                preview: None,
                path: folder
                    .join("greek-progress.json")
                    .to_string_lossy()
                    .into_owned(),
            }
        });
        ui.label(RichText::new("Transfer progress").heading());
        ui.label("Use one private learner code on your devices, for example olive-42. Give each device a different nickname. Your first transfer locks the learner code.");
        ui.label("Learner code");
        let learner = ui.add_enabled(
            !transfer.bound,
            TextEdit::singleline(&mut transfer.identity.learner),
        );
        set_label(&learner, Role::TextInput, "Learner code");
        ui.label("This device");
        let device = ui.text_edit_singleline(&mut transfer.identity.device);
        set_label(&device, Role::TextInput, "This device");
        ui.label("JSON file path · local folder or mounted private share");
        let path_edit =
            ui.add(TextEdit::singleline(&mut transfer.path).desired_width(f32::INFINITY));
        set_label(&path_edit, Role::TextInput, "Progress file path");
        if path_edit.changed() || learner.changed() || device.changed() {
            transfer.result = None;
            transfer.preview = None;
        }
        let path = Path::new(transfer.path.trim());
        if let Some(preview) = transfer.preview.clone() {
            ui.separator();
            ui.label(format!(
                "From {} · learner {}",
                preview.device, preview.learner
            ));
            ui.label(format!(
                "{} lessons · {} completed thoughts · {} cards · {} thought schedules · {} days",
                preview.lessons.len(),
                preview.completed_units.len(),
                preview.cards.len(),
                preview.units.len(),
                preview.history.len()
            ));
            ui.label("Merge with current progress and keep the latest review for each item?");
            ui.horizontal_wrapped(|ui| {
                if button(ui, "Confirm merge", true) {
                    transfer.result = Some(transfer.identity.bind(db).map(|identity| {
                        transfer.identity = identity;
                        transfer.bound = true;
                        Arc::unwrap_or_clone(preview).merge(lessons, self.edit());
                        "Merged progress."
                    }));
                    transfer.preview = None;
                }
                if button(ui, "Cancel", false) {
                    transfer.preview = None;
                }
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                if button(ui, "Export new file", true) {
                    transfer.result = Some(
                        FileData::encode(lessons, &self.progress, &transfer.identity).and_then(
                            |bytes| {
                                if path.exists() {
                                    return Err("File exists. Choose a new filename.");
                                }
                                transfer.identity = transfer.identity.bind(db)?;
                                transfer.bound = true;
                                write_file(path, &bytes)
                            },
                        ),
                    );
                }
                if button(ui, "Preview import", false) {
                    match transfer
                        .identity
                        .checked()
                        .and_then(|local| read_file(path, &local))
                    {
                        Ok(data) => {
                            transfer.preview = Some(Arc::new(data));
                            transfer.result = None;
                        }
                        Err(e) => transfer.result = Some(Err(e)),
                    }
                }
            });
        }
        if let Some(result) = transfer.result {
            match result {
                Ok(message) => {
                    ui.label(message);
                }
                Err(error) => {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            }
        }
        ui.small("Only share with devices you trust. The file includes your study dates and is unencrypted.");
        ui.data_mut(|d| d.insert_temp(id, transfer));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIXTURE: &[u8] = br#"{"format":"metanoia.greek.v1","lessons":["first"],"completedUnits":["race:0"],"cards":{"G3056":{"due":1800000000000,"days":1}},"units":{"race:0":{"due":1800000000000,"days":1}},"history":{"20800":{"lessons":["first"],"cards":["G3056"],"units":["race:0"]}},"learner":"olive-42","device":"phone"}"#;
    fn source() -> Identity {
        Identity {
            learner: "olive-42".into(),
            device: "phone".into(),
        }
    }
    #[test]
    fn require_matching_identity_and_validate_before_binding() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("user.db");
        let mut local = Identity {
            learner: " OLIVE-42 ".into(),
            device: "desktop".into(),
        };
        let Ok(snapshot) = FileData::parse(FIXTURE, &local) else {
            unreachable!()
        };
        assert_eq!(snapshot.device, "phone");
        assert!(matches!(Identity::read(&db), Ok(None)));
        assert!(local.bind(&db).is_ok());
        local.learner = "another".into();
        assert!(FileData::parse(FIXTURE, &local).is_err());
        assert!(local.bind(&db).is_err());
        assert!(FileData::parse(&FIXTURE[..FIXTURE.len() - 1], &source()).is_err());
        let raw = String::from_utf8_lossy(FIXTURE);
        for bad in [
            raw.replace("learner", "missing"),
            raw.replace("device", "missing"),
            raw.replace("phone", "!"),
            raw.replace("olive-42", ""),
        ] {
            assert!(FileData::parse(bad.as_bytes(), &source()).is_err());
        }
        assert!(FileData::encode(&Ids::new(), &Progress::default(), &Identity::default()).is_err());
        Ok(())
    }
    #[test]
    fn portable_progress_round_trips_and_preserves_local_settings() -> std::io::Result<()> {
        let mut lessons = Ids::new();
        let mut p = Progress {
            remind: true,
            ..Progress::default()
        };
        let Ok(data) = FileData::parse(FIXTURE, &source()) else {
            unreachable!()
        };
        data.merge(&mut lessons, &mut p);
        let Ok(bytes) = FileData::encode(&lessons, &p, &source()) else {
            unreachable!()
        };
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).ok(),
            serde_json::from_slice::<serde_json::Value>(FIXTURE).ok()
        );
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("greek-progress.json");
        assert!(write_file(&path, &bytes).is_ok());
        assert!(write_file(&path, b"do not replace").is_err());
        let Ok(data) = read_file(&path, &source()) else {
            unreachable!()
        };
        data.merge(&mut lessons, &mut p);
        assert_eq!(p.history[&20800].lessons.len(), 1);
        assert_eq!(p.history[&20800].units.len(), 1);
        assert!(p.remind);
        Ok(())
    }

    #[test]
    fn newer_review_wins_even_if_due_earlier_and_longer_interval_breaks_ties() {
        let mut map = BTreeMap::new();
        let mut add = |days, due| {
            merge_schedule(
                &mut map,
                BTreeMap::from([("A1".into(), Review { days, due })]),
            )
        };
        add(4, 4 * DAY * 1000);
        add(0, 601000);
        add(1, (DAY + 1) * 1000);
        add(0, 601000);
        assert_eq!(map["A1"].interval, DAY);
    }

    #[test]
    fn reject_invalid_payloads_before_merge() {
        let s = String::from_utf8_lossy(FIXTURE);
        for invalid in [
            s.replace("G3056", "G999999"),
            s.replace("\"days\":1", "\"days\":366"),
            s.replace("race:0", "race:999"),
            s.replace("1800000000000", "1800000000001"),
            s.replace("history", "junk"),
        ] {
            assert!(FileData::parse(invalid.as_bytes(), &source()).is_err());
        }
        assert!(FileData::parse(&vec![0; LIMIT + 1], &source()).is_err());
    }
}
