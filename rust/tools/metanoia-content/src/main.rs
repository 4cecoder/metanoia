#![allow(clippy::print_stdout)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use metanoia_content::{brenton, modernize, web, ContentError, Summary};

/// Build Metanoia content shards (WEB, Brenton LXXE, modernised LXXM) in SQLite.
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

#[derive(Debug, Subcommand)]
enum Command {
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

fn run(cli: Cli) -> Result<(), ContentError> {
    match cli.command {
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
