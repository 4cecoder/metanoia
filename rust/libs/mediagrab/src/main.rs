//! Tiny CLI for `mediagrab`.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use mediagrab::url::parse_url;
use mediagrab::GrabRequest;

#[derive(Debug, Parser)]
#[command(
    name = "mediagrab",
    version,
    about = "Extract a short 24 kHz mono WAV audio clip from a YouTube or direct media URL"
)]
struct Args {
    /// YouTube URL or direct audio URL.
    url: String,

    /// Clip start time in seconds (defaults to URL t=/start= timestamp if present).
    #[arg(long)]
    start: Option<f64>,

    /// Clip end time in seconds.
    #[arg(long)]
    end: Option<f64>,

    /// Maximum clip duration in seconds.
    #[arg(long)]
    max_duration: Option<f64>,

    /// Output WAV file path.
    #[arg(short, long, default_value = "clip.wav")]
    output: PathBuf,

    /// Only parse and print target info as JSON without downloading.
    #[arg(long)]
    info: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(std::io::stderr(), "mediagrab error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> mediagrab::error::Result<()> {
    let parsed = parse_url(&args.url)?;
    if args.info {
        let json = serde_json::to_string_pretty(&parsed)
            .map_err(|e| mediagrab::error::GrabError::PlayerChanged(e.to_string()))?;
        let mut out = std::io::stdout().lock();
        writeln!(out, "{json}")?;
        return Ok(());
    }

    #[cfg(feature = "net")]
    {
        let client = mediagrab::download::ReqwestHttpClient::default();
        let grabber = mediagrab::MediaGrabber::new(client);
        let req = GrabRequest {
            url: args.url,
            start_sec: args.start,
            end_sec: args.end,
            max_duration_sec: args.max_duration,
        };
        let res = grabber.grab(&req)?;
        res.clip.write_wav(&args.output)?;
        let mut out = std::io::stdout().lock();
        writeln!(
            out,
            "wrote {} ({:.2}s, {} Hz, {} samples)",
            args.output.display(),
            res.clip.duration_secs(),
            res.clip.sample_rate,
            res.clip.samples.len()
        )?;
        Ok(())
    }

    #[cfg(not(feature = "net"))]
    {
        Err(mediagrab::error::GrabError::Network(
            "mediagrab was compiled without the 'net' feature".to_string(),
        ))
    }
}
