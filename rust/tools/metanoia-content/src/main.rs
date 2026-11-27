#![allow(clippy::print_stdout)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use metanoia_content::layer_pack::{build_packs, PackOptions};
use metanoia_content::pack::{build_content_pack, verify_pack, ContentPackOptions};
use metanoia_content::shard::{self, ShardSet};
use metanoia_content::witness_usfm::{self, UsfmSource};
use metanoia_content::{
    brenton, corpus, fts, index, lexicon, migrate, modernize, recover, rp, split, strongs, swete,
    swete_assemble, swete_margin, swete_proof, swete_run, sync, user_split, web, ContentError,
    Summary,
};
use metanoia_core::canon::Canon;

/// Build Metanoia content (WEB, Brenton LXXE, LXXM) and DB tools (split, FTS, packs).
#[derive(Debug, Parser)]
#[command(name = "metanoia-content", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Args)]
#[group(required = true, multiple = false, args = ["usfm_dir", "json_dir"])]
struct WebSource {
    /// Directory of eBible `*.usfm` files (e.g. unzipped eng-web_usfm.zip).
    #[arg(long, value_name = "DIR")]
    usfm_dir: Option<PathBuf>,
    /// Directory of per-book JSON files (`Books.json` optional).
    #[arg(long, value_name = "DIR")]
    json_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum CanonArg {
    All,
    Protestant,
    Catholic,
    Orthodox,
    Ethiopian,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Post-process tesseract TSV/hOCR of Swete scan pages into draft `grc-swete` verses (docs/SWETE_OCR.md).
    SweteOcrPost {
        /// Page OCR files (`.tsv` or `.hocr`) in book order.
        #[arg(required = true, value_name = "PAGE.tsv")]
        pages: Vec<PathBuf>,
        /// Work name as used in the corpus (for example Genesis, Psalms).
        #[arg(long)]
        work: String,
        /// archive.org identifier of the scan (provenance).
        #[arg(long)]
        scan_id: String,
        /// First verse that begins on the first page, `CHAPTER:VERSE`.
        #[arg(long, value_name = "C:V")]
        start: Option<String>,
        /// Words below this tesseract confidence go on the proofreading list.
        #[arg(long, default_value_t = 85.0)]
        low_conf: f32,
        /// Output directory (verses.jsonl, apparatus.jsonl, lowconf.tsv, optional corpus db, qa.json).
        #[arg(long, value_name = "DIR")]
        out_dir: PathBuf,
        /// Also write a corpus-v2-shaped SQLite file (witness grc-swete, ships = 0).
        #[arg(long, value_name = "OUT.db")]
        db: Option<PathBuf>,
        /// QA only: private reference USFM used to MEASURE character error rate. Never shipped or merged.
        #[arg(long, value_name = "FILE.usfm")]
        qa_ref_usfm: Option<PathBuf>,
        /// QA only: Brenton USFM for verse-structure agreement.
        #[arg(long, value_name = "FILE.usfm")]
        qa_brenton_usfm: Option<PathBuf>,
        /// QA only: chapters to compare, comma separated.
        #[arg(long, value_delimiter = ',')]
        qa_chapters: Vec<u32>,
        /// Structure prior: a USFM file read ONLY for verses-per-chapter counts (no text is used).
        #[arg(long, value_name = "FILE.usfm")]
        structure_usfm: Option<PathBuf>,
    },
    /// Download, preprocess and OCR Swete scan leaves with a worker pool (resumable; docs/SWETE_OCR.md).
    SweteOcrRun {
        /// Volume 1, 2 or 3.
        #[arg(long)]
        vol: u32,
        /// First leaf (default 1).
        #[arg(long, default_value_t = 1)]
        first: u32,
        /// Last leaf (default: end of the volume).
        #[arg(long)]
        last: Option<u32>,
        /// Scratch directory holding raw/, pre/, ocr/.
        #[arg(long, value_name = "DIR")]
        work_dir: PathBuf,
        /// Directory with grc.traineddata.
        #[arg(long, value_name = "DIR")]
        tessdata: PathBuf,
        #[arg(long, default_value_t = 6)]
        jobs: usize,
        /// Minimum milliseconds between archive.org requests.
        #[arg(long, default_value_t = 1500)]
        delay_ms: u64,
        /// Progress log file.
        #[arg(long, value_name = "FILE")]
        log: PathBuf,
    },
    /// Re-OCR the margin strips (verse/chapter numerals) of already OCR'd Swete leaves (docs/SWETE_OCR.md).
    SweteMarginOcr {
        #[arg(long)]
        vol: u32,
        #[arg(long, default_value_t = 1)]
        first: u32,
        #[arg(long)]
        last: Option<u32>,
        #[arg(long, value_name = "DIR")]
        work_dir: PathBuf,
        #[arg(long, value_name = "DIR")]
        tessdata: PathBuf,
        #[arg(long, default_value_t = 6)]
        jobs: usize,
        /// Tesseract psm for strips (7 line, 8 word).
        #[arg(long, default_value_t = 7)]
        psm: u32,
        /// Restrict characters to digits, roman capitals and old-style forms.
        #[arg(long)]
        digits: bool,
        /// Also add whitelisted psm 7 and psm 8 readings per strip.
        #[arg(long)]
        extra_digits: bool,
    },
    /// Assemble OCR'd Swete leaves into per-book drafts, `grc-swete.db` and the per-book report.
    SweteAssemble {
        /// Directory holding ocr/ (and pre/).
        #[arg(long, value_name = "DIR")]
        work_dir: PathBuf,
        #[arg(long, value_name = "DIR")]
        out_dir: PathBuf,
        /// Brenton USFM directory: verse counts only (structure prior).
        #[arg(long, value_name = "DIR")]
        brenton_dir: Option<PathBuf>,
        /// QA only: private grclxx USFM directory, used to measure error rates.
        #[arg(long, value_name = "DIR")]
        ref_dir: Option<PathBuf>,
        #[arg(long, value_delimiter = ',', default_value = "1,2,3")]
        vols: Vec<u32>,
        #[arg(long, default_value_t = 85.0)]
        low_conf: f32,
        /// Only these canon ids (comma separated).
        #[arg(long, value_delimiter = ',')]
        only: Option<Vec<String>>,
    },
    /// Export the proofreading queue: one record per flagged word with page id, bbox, line crop, OCR text, confidence.
    SweteProofQueue {
        /// Assembled `books/` directory (from swete-assemble).
        #[arg(long, value_name = "DIR")]
        books_dir: PathBuf,
        /// Directory of preprocessed page PNGs (`pre/`); needed for crops.
        #[arg(long, value_name = "DIR")]
        pre_dir: Option<PathBuf>,
        /// Output directory (queue.jsonl and crops/).
        #[arg(long, value_name = "DIR")]
        out_dir: PathBuf,
        /// Only these works (comma separated canon ids).
        #[arg(long, value_delimiter = ',')]
        only: Option<Vec<String>>,
        /// Keep words with confidence up to this value (validator hits are always kept).
        #[arg(long, default_value_t = 85.0)]
        max_conf: f32,
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Apply reviewed corrections (JSON) to a grc-swete.db with provenance, moving verses through statuses.
    SweteProofApply {
        #[arg(long, value_name = "grc-swete.db")]
        db: PathBuf,
        /// JSON array of corrections.
        #[arg(long, value_name = "FILE.json")]
        corrections: PathBuf,
        /// Validate and report without writing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Import the World English Bible (version WEB).
    ImportWeb {
        #[command(flatten)]
        source: WebSource,
        /// Output SQLite database (created if missing).
        #[arg(long, value_name = "OUT.db")]
        db: PathBuf,
    },
    /// Import Brenton's 1851 Septuagint (version LXXE) from an extracted eBible HTML directory.
    ImportBrenton {
        /// Directory of `CODENN.htm` chapter files.
        #[arg(long, value_name = "PATH")]
        src: PathBuf,
        #[arg(long, value_name = "OUT.db")]
        db: PathBuf,
    },
    /// Derive a modernised Brenton version (LXXM) from LXXE rows.
    Modernize {
        /// Database that receives the output version (and supplies the input rows unless --source is given).
        #[arg(long, value_name = "OUT.db")]
        db: PathBuf,
        /// Optional database holding the input version rows.
        #[arg(long, value_name = "SRC.db")]
        source: Option<PathBuf>,
        #[arg(long, default_value = "LXXE")]
        version_in: String,
        #[arg(long, default_value = "LXXM")]
        version_out: String,
    },
    /// Shard the content DB into per-version files plus manifest.json (split_db.py).
    Split {
        #[arg(long, default_value = "data/bible.db")]
        source: PathBuf,
        #[arg(long, default_value = "data/db")]
        out: PathBuf,
        /// Defaults to `<out>/manifest.json`.
        #[arg(long)]
        manifest: Option<PathBuf>,
    },
    /// Move user tables out of the content DB into library.db (split_user_data_db.py).
    SplitUser {
        #[arg(long, default_value = "data/bible.db")]
        content: PathBuf,
        #[arg(long, default_value = "data/library.db")]
        library: PathBuf,
    },
    /// Add and backfill interlinear.source (migrate_add_interlinear_source.py). Idempotent.
    MigrateInterlinearSource {
        #[arg(long, default_value = "data/bible.db")]
        db: PathBuf,
    },
    /// Report missing books, chapters and verse gaps for a version (DB side only).
    RecoverMissing {
        #[arg(long, default_value = "data/bible.db")]
        db: PathBuf,
        #[arg(long, default_value = "NKJV")]
        version: String,
        #[arg(long, value_enum, default_value = "all")]
        canon: CanonArg,
    },
    /// Build the verses_fts FTS5 index and its triggers.
    Fts {
        #[arg(long, default_value = "data/bible.db")]
        db: PathBuf,
    },
    /// Add interlinear.strongs_norm (G/H-prefixed Strong's numbers) for the lexicon join.
    StrongsNormalize {
        #[arg(long, default_value = "data/bible.db")]
        db: PathBuf,
    },
    /// Schema v2: import Robinson-Pierpont 2018 (NT, grc, CC0) with tokens into a v2 corpus DB.
    ImportRp {
        /// Extracted `editions/rp2018-2023` directory (contains `csv/`).
        #[arg(long, value_name = "DIR")]
        src: PathBuf,
        #[arg(long, value_name = "OUT.db")]
        db: PathBuf,
    },
    /// Schema v2: import an eBible USFM witness (WEB or Brenton) into a v2 corpus DB.
    ImportUsfmWitness {
        /// Extracted eBible USFM directory (e.g. unzipped eng-web_usfm.zip).
        #[arg(long, value_name = "DIR")]
        usfm_dir: PathBuf,
        #[arg(long, value_enum)]
        witness: UsfmWitnessArg,
        #[arg(long, value_name = "OUT.db")]
        db: PathBuf,
    },
    /// Schema v2: copy only shipping witnesses (open licenses) into a pack DB.
    CorpusExport {
        #[arg(long, value_name = "SRC.db")]
        src: PathBuf,
        #[arg(long, value_name = "OUT.db")]
        out: PathBuf,
    },
    /// Schema v2: print per-witness counts (books, chapters, verses, tokens).
    CorpusCounts {
        #[arg(long, value_name = "DB")]
        db: PathBuf,
    },
    /// Volatility shards: core.db, witness-<id>.db per shipping witness, analysis.db, index.db.
    Shard {
        #[arg(long, value_name = "CORPUS.db")]
        corpus: PathBuf,
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
    },
    /// Import the OpenScriptures Strong's Greek dictionary (CC-BY-SA) as lexicon-strongs-greek.db.
    ImportLexicon {
        #[arg(long, value_name = "FILE.js")]
        strongs_js: PathBuf,
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
    },
    /// Rebuild index.db in a shards directory from its witness shards.
    Reindex {
        #[arg(long, value_name = "DIR")]
        shards: PathBuf,
    },
    /// Group shards into layer packs (content-*, lexicon), each with a shards.json manifest.
    Packs {
        #[arg(long, value_name = "DIR")]
        shards: PathBuf,
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
        #[arg(long)]
        version: u32,
        /// Write Android OBB names (`patch.<ver>.<pkg>.<pack>.obb`).
        #[arg(long)]
        obb: bool,
        #[arg(long, default_value = "com.bytecats.metanoia")]
        pkg: String,
        #[arg(long, default_value = "0.1.0")]
        min_core: String,
    },
    /// Time a cold open of core plus one witness shard (ShardSet::open_with).
    OpenShards {
        #[arg(long, value_name = "DIR")]
        shards: PathBuf,
        #[arg(long)]
        witness: String,
    },
    /// Build or verify a versioned asset pack.
    Pack {
        #[command(subcommand)]
        kind: PackCommand,
    },
    /// Manifest-driven offline-capable ingestion pipeline (download, import, shards, layer packs).
    Sync {
        /// Optional TOML source manifest (defaults to Tier-A sources: rp2018, web, brenton, strongs).
        #[arg(long, value_name = "FILE.toml")]
        manifest: Option<PathBuf>,
        /// Local cache directory for downloaded/extracted sources.
        #[arg(long, value_name = "DIR")]
        cache_dir: PathBuf,
        /// Output directory (writes corpus.db, shards/, packs/).
        #[arg(long, value_name = "DIR")]
        out_dir: PathBuf,
        /// Never hit the network; fail if any enabled source is missing from --cache-dir.
        #[arg(long)]
        offline: bool,
        /// Minimum delay in milliseconds between remote downloads.
        #[arg(long, default_value_t = 500)]
        rate_limit_ms: u64,
        /// Pack version number.
        #[arg(long, default_value_t = 1)]
        version: u32,
        /// Write Android OBB names (`patch.<ver>.<pkg>.<pack>.obb`).
        #[arg(long)]
        obb: bool,
        #[arg(long, default_value = "com.bytecats.metanoia")]
        pkg: String,
        #[arg(long, default_value = "0.1.0")]
        min_core: String,
        /// Skip building layer packs (build corpus.db and shards only).
        #[arg(long)]
        skip_packs: bool,
        /// Run only these source ids (comma separated).
        #[arg(long, value_delimiter = ',')]
        only: Option<Vec<String>>,
        /// Optional Swete OCR work directory (containing `ocr/`) to run Swete assembly.
        #[arg(long, value_name = "DIR")]
        swete_work_dir: Option<PathBuf>,
        /// Also build `local-<id>.db` shards for `local_only = true` entries (never packed).
        #[arg(long)]
        include_local_only: bool,
        /// Print JSON summary.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum UsfmWitnessArg {
    Web,
    Brenton,
}

#[derive(Debug, Subcommand)]
enum PackCommand {
    /// Content pack: bible.db (+FTS, strongs_norm) + voices.json + WAVs.
    Content {
        #[arg(long, value_name = "FILE")]
        db: PathBuf,
        #[arg(long)]
        version: u32,
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
        /// Repo root for relative audio paths.
        #[arg(long, default_value = ".")]
        root: PathBuf,
        /// Defaults to `<root>/data/voices.json`.
        #[arg(long)]
        voices: Option<PathBuf>,
        /// Write the Android OBB name (`patch.<ver>.<pkg>.obb`) instead of `content-<ver>.pack`.
        #[arg(long)]
        obb: bool,
        #[arg(long, default_value = "com.bytecats.metanoia")]
        pkg: String,
        #[arg(long, default_value = "0.1.0")]
        min_core: String,
    },
    /// Verify every file of a pack against its manifest.
    Verify {
        #[arg(long, value_name = "FILE")]
        pack: PathBuf,
        #[arg(long, default_value = "0.1.0")]
        core_version: String,
    },
}

fn report(summary: &Summary, db: &Path) {
    for book in &summary.per_book {
        println!("{}: {} verses", book.book, book.verses);
    }
    for file in &summary.skipped {
        println!("skipped {file} (not a canonical book)");
    }
    for file in &summary.missing {
        println!("missing {file} in source -- skipping");
    }
    println!(
        "Done. {} total {} verses -> {}",
        summary.total,
        summary.version,
        db.display()
    );
}

fn canon_filter(arg: CanonArg) -> Option<Canon> {
    match arg {
        CanonArg::All => None,
        CanonArg::Protestant => Some(Canon::Protestant),
        CanonArg::Catholic => Some(Canon::Catholic),
        CanonArg::Orthodox => Some(Canon::Orthodox),
        CanonArg::Ethiopian => Some(Canon::Ethiopian),
    }
}

fn run(cli: Cli) -> Result<(), ContentError> {
    match cli.command {
        Command::SweteAssemble {
            work_dir,
            out_dir,
            brenton_dir,
            ref_dir,
            vols,
            low_conf,
            only,
        } => {
            let reports = swete_assemble::assemble(&swete_assemble::AssembleConfig {
                work_dir,
                out_dir: out_dir.clone(),
                brenton_dir,
                ref_dir,
                vols,
                low_conf,
                only,
            })?;
            let md = swete_assemble::report_markdown(&reports);
            let path = out_dir.join("report.md");
            std::fs::write(&path, &md).map_err(|e| ContentError::Io {
                path: path.display().to_string(),
                source: e,
            })?;
            println!("{md}");
        }
        Command::SweteProofQueue {
            books_dir,
            pre_dir,
            out_dir,
            only,
            max_conf,
            limit,
        } => {
            let mut items = swete_proof::build_queue(&books_dir, only.as_deref(), max_conf, limit)?;
            std::fs::create_dir_all(&out_dir).map_err(|e| ContentError::Io {
                path: out_dir.display().to_string(),
                source: e,
            })?;
            let crops = match &pre_dir {
                Some(p) => swete_proof::write_crops(&mut items, p, &out_dir.join("crops"))?,
                None => 0,
            };
            let mut body = String::new();
            for it in &items {
                body.push_str(&serde_json::to_string(it)?);
                body.push('\n');
            }
            let path = out_dir.join("queue.jsonl");
            std::fs::write(&path, body).map_err(|e| ContentError::Io {
                path: path.display().to_string(),
                source: e,
            })?;
            println!(
                "{} queue items, {crops} crops -> {}",
                items.len(),
                path.display()
            );
        }
        Command::SweteProofApply {
            db,
            corrections,
            dry_run,
        } => {
            let text = std::fs::read_to_string(&corrections).map_err(|e| ContentError::Io {
                path: corrections.display().to_string(),
                source: e,
            })?;
            let list: Vec<swete_proof::Correction> = serde_json::from_str(&text)?;
            let mut conn = rusqlite::Connection::open(&db)?;
            let rep = swete_proof::apply_corrections(&mut conn, &list, dry_run)?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
        }
        Command::SweteMarginOcr {
            vol,
            first,
            last,
            work_dir,
            tessdata,
            jobs,
            psm,
            digits,
            extra_digits,
        } => {
            let (scan_id, count) = swete_run::VOLUMES
                .iter()
                .find(|v| v.0 == vol)
                .map(|v| (v.1.to_string(), v.2))
                .ok_or_else(|| ContentError::UnknownWork(format!("volume {vol}")))?;
            let opts = swete_margin::MarginOptions {
                tessdata,
                psm,
                whitelist: digits.then(|| swete_margin::DIGIT_WHITELIST.to_string()),
                extra: if extra_digits {
                    vec![
                        (7, Some(swete_margin::DIGIT_WHITELIST.to_string())),
                        (8, Some(swete_margin::DIGIT_WHITELIST.to_string())),
                    ]
                } else {
                    Vec::new()
                },
            };
            let n = swete_margin::run_margin_pass(
                &work_dir,
                &scan_id,
                first,
                last.unwrap_or(count),
                jobs,
                &opts,
            )?;
            println!("margin pass wrote {n} pages");
        }
        Command::SweteOcrRun {
            vol,
            first,
            last,
            work_dir,
            tessdata,
            jobs,
            delay_ms,
            log,
        } => {
            let (scan_id, count) = swete_run::VOLUMES
                .iter()
                .find(|v| v.0 == vol)
                .map(|v| (v.1.to_string(), v.2))
                .ok_or_else(|| ContentError::UnknownWork(format!("volume {vol}")))?;
            let stats = swete_run::run(swete_run::RunConfig {
                scan_id,
                work_dir,
                tessdata,
                first,
                last: last.unwrap_or(count),
                jobs,
                delay_ms,
                log,
            })?;
            println!("{stats:?}");
        }
        Command::SweteOcrPost {
            pages,
            work,
            scan_id,
            start,
            low_conf,
            out_dir,
            db,
            qa_ref_usfm,
            qa_brenton_usfm,
            qa_chapters,
            structure_usfm,
        } => {
            let mut ocr = Vec::new();
            for p in &pages {
                let text = std::fs::read_to_string(p).map_err(|e| ContentError::Io {
                    path: p.display().to_string(),
                    source: e,
                })?;
                let label = p
                    .file_stem()
                    .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                let is_hocr = p.extension().is_some_and(|e| e == "hocr" || e == "html");
                let mut page = if is_hocr {
                    swete::parse_hocr(&label, &text)?
                } else {
                    swete::parse_tsv(&label, &text)?
                };
                // Margin-strip sidecar written by `swete-margin-ocr` (`..._grc.tsv` -> `..._margin.tsv`).
                if let Some(stem) = label.strip_suffix("_grc") {
                    let side = p.with_file_name(format!("{stem}_margin.tsv"));
                    if let Ok(t) = std::fs::read_to_string(&side) {
                        page.margin = swete_margin::parse_readings_tsv(&t);
                    }
                }
                ocr.push(page);
            }
            let start = start.and_then(|s| {
                let (c, v) = s.split_once(':')?;
                Some((c.parse().ok()?, v.parse().ok()?))
            });
            let prior_counts = match &structure_usfm {
                Some(p) => {
                    let text = std::fs::read_to_string(p).map_err(|e| ContentError::Io {
                        path: p.display().to_string(),
                        source: e,
                    })?;
                    swete::verse_counts_from_usfm(&text)
                }
                None => std::collections::BTreeMap::new(),
            };
            let opts = swete::PostOptions {
                work,
                scan_id,
                start,
                low_conf,
                layout: swete::LayoutOptions::default(),
                verse_counts: prior_counts,
            };
            let out = swete::post_process(&ocr, &opts);
            swete::write_outputs(&out, &out_dir)?;
            if let Some(db) = &db {
                swete::write_corpus_db(&out, &opts, db)?;
            }
            println!(
                "{} verses, {} apparatus lines, {} low-confidence words, {} noise lines dropped",
                out.verses.len(),
                out.apparatus.len(),
                out.lowconf.len(),
                out.dropped_noise_lines
            );
            for m in &out.head_mismatches {
                println!("running-head mismatch: {m}");
            }
            if qa_ref_usfm.is_some() || qa_brenton_usfm.is_some() {
                let read = |p: &Option<PathBuf>| -> Result<Option<String>, ContentError> {
                    p.as_ref()
                        .map(|p| {
                            std::fs::read_to_string(p).map_err(|e| ContentError::Io {
                                path: p.display().to_string(),
                                source: e,
                            })
                        })
                        .transpose()
                };
                let (r, b) = (read(&qa_ref_usfm)?, read(&qa_brenton_usfm)?);
                let rep = swete::qa_report(&out, &qa_chapters, r.as_deref(), b.as_deref());
                let raw_body = swete::raw_body_text(&ocr, &opts.layout);
                let raw_page = swete::raw_page_text(&ocr);
                let mut json = serde_json::to_value(&rep)?;
                if let Some(r) = &r {
                    let (cb, cp) = swete::qa_raw_cer(&out, &qa_chapters, r, &raw_body, &raw_page);
                    json["cer_folded_raw_body_text"] = cb.into();
                    json["cer_folded_raw_page_text"] = cp.into();
                }
                let path = out_dir.join("qa.json");
                std::fs::write(&path, serde_json::to_string_pretty(&json)?).map_err(|e| {
                    ContentError::Io {
                        path: path.display().to_string(),
                        source: e,
                    }
                })?;
                println!("{}", serde_json::to_string_pretty(&json)?);
            }
        }
        Command::ImportWeb { source, db } => {
            let summary = match (source.usfm_dir, source.json_dir) {
                (Some(dir), _) => web::import_usfm_dir(&dir, &db)?,
                (None, Some(dir)) => web::import_json_dir(&dir, &db)?,
                (None, None) => {
                    return Err(ContentError::MissingField {
                        path: "import-web arguments".to_string(),
                        field: "--usfm-dir or --json-dir",
                    })
                }
            };
            report(&summary, &db);
        }
        Command::ImportBrenton { src, db } => {
            let summary = brenton::import_brenton_dir(&src, &db)?;
            report(&summary, &db);
        }
        Command::Modernize {
            db,
            source,
            version_in,
            version_out,
        } => {
            let name = format!("{version_out} (modernized {version_in}, PD, deterministic)");
            let summary =
                modernize::modernize_db(&db, source.as_deref(), &version_in, &version_out, &name)?;
            report(&summary, &db);
        }
        Command::Split {
            source,
            out,
            manifest,
        } => {
            let manifest_path = manifest.unwrap_or_else(|| out.join("manifest.json"));
            let value = split::split_db(&source, &out, &manifest_path)?;
            if let Some(shards) = value["shards"].as_array() {
                for s in shards {
                    println!("  {}: {} bytes", s["file"], s["bytes"]);
                }
            }
            println!("Wrote {}", manifest_path.display());
        }
        Command::SplitUser { content, library } => {
            let log = user_split::split_user_data(&content, &library)?;
            print!("{}", log.stdout());
        }
        Command::MigrateInterlinearSource { db } => {
            let log = migrate::migrate_interlinear_source(&db)?;
            print!("{}", log.stdout());
        }
        Command::RecoverMissing { db, version, canon } => {
            let report = recover::recover_missing(&db, &version, canon_filter(canon))?;
            let text = serde_json::to_string_pretty(&report)?;
            println!("{text}");
        }
        Command::Fts { db } => {
            let report = fts::build_fts(&db)?;
            println!("verses_fts: {} rows indexed", report.indexed_rows);
        }
        Command::StrongsNormalize { db } => {
            let report = strongs::normalize_strongs(&db)?;
            println!(
                "strongs_norm: {} of {} rows resolved ({} unresolved)",
                report.resolved, report.rows_with_strongs, report.unresolved
            );
        }
        Command::ImportRp { src, db } => {
            let report = rp::import_rp(&src, &db)?;
            println!(
                "grc-rp2018: {} books, {} chapters, {} verses, {} tokens -> {}",
                report.counts.books,
                report.counts.chapters,
                report.counts.verses,
                report.counts.tokens,
                db.display()
            );
            if !report.missing_books.is_empty() {
                println!("missing books: {}", report.missing_books.join(", "));
            }
            println!("verses without tokens: {}", report.verses_without_tokens);
        }
        Command::ImportUsfmWitness {
            usfm_dir,
            witness,
            db,
        } => {
            let source = match witness {
                UsfmWitnessArg::Web => UsfmSource::Web,
                UsfmWitnessArg::Brenton => UsfmSource::Brenton,
            };
            let report = witness_usfm::import_usfm_dir(&usfm_dir, &db, source)?;
            for (work, (chapters, verses)) in &report.per_book {
                println!("{work}: {chapters} chapters, {verses} verses");
            }
            for file in &report.unmapped_files {
                println!("unmapped {file} -- skipped");
            }
            for note in &report.skipped_duplicates {
                println!("skipped duplicate {note}");
            }
            if !report.skipped_psalms.is_empty() {
                println!(
                    "skipped MT psalms (ambiguous LXX chapter): {:?}",
                    report.skipped_psalms
                );
            }
            println!(
                "{}: {} books, {} chapters, {} verses, {} tokens -> {}",
                report.counts.witness,
                report.counts.books,
                report.counts.chapters,
                report.counts.verses,
                report.counts.tokens,
                db.display()
            );
        }
        Command::CorpusExport { src, out } => {
            let ids = corpus::export_shipping(&src, &out)?;
            println!(
                "exported {} shipping witnesses: {}",
                ids.len(),
                ids.join(", ")
            );
        }
        Command::CorpusCounts { db } => {
            let conn = corpus::open_readonly(&db)?;
            let mut stmt = conn.prepare("SELECT id FROM witnesses ORDER BY id")?;
            let ids = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            for id in ids {
                let c = corpus::witness_counts(&conn, &id)?;
                println!(
                    "{}: ships={} books={} chapters={} verses={} tokens={}",
                    c.witness, c.ships, c.books, c.chapters, c.verses, c.tokens
                );
            }
        }
        Command::Shard { corpus, out } => {
            let report = shard::build_shards(&corpus, &out)?;
            for file in &report.files {
                println!("{}: {} bytes", file.name, file.bytes);
            }
            for id in &report.refused {
                println!("refused {id} (license does not ship): registry only");
            }
        }
        Command::ImportLexicon { strongs_js, out } => {
            let report = lexicon::import_strongs_greek(&strongs_js, &out)?;
            println!("{} entries -> {}", report.entries, report.path.display());
        }
        Command::Reindex { shards } => {
            let report = index::build_index(&shards, &shards.join(shard::INDEX_FILE))?;
            for w in &report.witnesses {
                println!("{}: {} fts rows", w.witness, w.fts_rows);
            }
            println!(
                "tokens: {} lemma, {} strongs",
                report.lemma_rows, report.strongs_rows
            );
        }
        Command::Packs {
            shards,
            out,
            version,
            obb,
            pkg,
            min_core,
        } => {
            let opts = PackOptions {
                shards,
                out,
                version,
                obb_package: obb.then_some(pkg),
                min_core,
            };
            for pack in build_packs(&opts)? {
                println!(
                    "{}: {} bytes, {} shards -> {}",
                    pack.pack_id,
                    pack.bytes,
                    pack.manifest.shards.len(),
                    pack.path.display()
                );
            }
        }
        Command::OpenShards { shards, witness } => {
            let start = std::time::Instant::now();
            let conn = ShardSet::open_with(&shards, &[witness.as_str()])?;
            let open_ms = start.elapsed().as_secs_f64() * 1000.0;
            let n: i64 = conn.query_row(
                &format!(
                    "SELECT COUNT(*) FROM {}.texts",
                    shard::witness_alias(&witness)
                ),
                [],
                |r| r.get(0),
            )?;
            println!("cold open core + {witness}: {open_ms:.2} ms ({n} texts)");
        }
        Command::Pack { kind } => match kind {
            PackCommand::Content {
                db,
                version,
                out,
                root,
                voices,
                obb,
                pkg,
                min_core,
            } => {
                let voices = voices.unwrap_or_else(|| root.join("data/voices.json"));
                let opts = ContentPackOptions {
                    db,
                    version,
                    out_dir: out,
                    voices,
                    root,
                    obb_package: obb.then_some(pkg),
                    min_core,
                };
                let path = build_content_pack(&opts)?;
                println!("{}", path.display());
            }
            PackCommand::Verify { pack, core_version } => {
                verify_pack(&pack, &core_version)?;
                println!("ok {}", pack.display());
            }
        },
        Command::Sync {
            manifest,
            cache_dir,
            out_dir,
            offline,
            rate_limit_ms,
            version,
            obb,
            pkg,
            min_core,
            skip_packs,
            only,
            swete_work_dir,
            include_local_only,
            json,
        } => {
            let manifest = match manifest {
                Some(path) => sync::load_manifest(&path)?,
                None => sync::default_manifest(),
            };
            let opts = sync::SyncOptions {
                manifest,
                cache_dir,
                out_dir,
                offline,
                rate_limit_ms,
                pack_version: version,
                obb_package: obb.then_some(pkg),
                min_core,
                skip_packs,
                only,
                swete_work_dir,
                include_local_only,
            };
            let report = sync::sync(&opts)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                for src in &report.sources {
                    println!(
                        "source {:<12} {:?}{}",
                        src.id,
                        src.status,
                        if src.local_only { " (local-only)" } else { "" }
                    );
                }
                println!(
                    "shards: {} file(s) -> {}",
                    report.shard_files.len(),
                    report.shards_dir.display()
                );
                if let Some(n) = report.lexicon_entries {
                    println!("lexicon: {n} entries");
                }
                if !report.local_shards.is_empty() {
                    println!("local-only shards: {}", report.local_shards.len());
                }
                if let Some(sw) = &report.swete {
                    println!(
                        "swete: {} book(s) -> {}",
                        sw.books_assembled,
                        sw.out_dir.display()
                    );
                }
                for pack in &report.packs {
                    println!(
                        "pack {:<20} {} bytes -> {}",
                        pack.pack_id,
                        pack.bytes,
                        pack.path.display()
                    );
                }
            }
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
