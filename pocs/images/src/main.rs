use std::env;
use std::path::Path;
use std::process::ExitCode;

use momentia_image_poc::{
    CaptureTime, ExifSource, ExifStatus, HASH_VERSION, NORMALIZATION_VERSION, OffsetStatus,
    WorkerBudget, analyze, count_extensions, write_new_thumbnail,
};

fn main() -> ExitCode {
    // Decoder panics are caught and converted to a fixed status by the library.
    std::panic::set_hook(Box::new(|_| {}));
    let mut args = env::args_os().skip(1);
    let command = args.next();
    let input = args.next();
    match (command.as_deref().and_then(|arg| arg.to_str()), input) {
        (Some("analyze"), Some(input)) => {
            let mut output = None;
            let mut fingerprints = false;
            for arg in args {
                if arg == "--show-hashes" && !fingerprints {
                    fingerprints = true;
                } else if arg != "--show-hashes" && output.is_none() {
                    output = Some(arg);
                } else {
                    return usage();
                }
            }
            inspect(
                Path::new(&input),
                output.as_deref().map(Path::new),
                fingerprints,
            )
        }
        (Some("inventory"), Some(root)) if args.next().is_none() => {
            match count_extensions(Path::new(&root)) {
                Ok(counts) => {
                    for (extension, count) in counts.iter() {
                        println!("{extension} {count}");
                    }
                    ExitCode::SUCCESS
                }
                Err(reason) => skipped(&reason.to_string()),
            }
        }
        _ => usage(),
    }
}

fn inspect(input: &Path, output: Option<&Path>, fingerprints: bool) -> ExitCode {
    let budget = WorkerBudget::default();
    let analysis = match analyze(input, &budget) {
        Ok(analysis) => analysis,
        Err(reason) => return skipped(&reason.to_string()),
    };
    if let Some(path) = output
        && write_new_thumbnail(path, &analysis).is_err()
    {
        return skipped("output_failed");
    }
    let exif = match analysis.exif {
        ExifStatus::Missing => "missing",
        ExifStatus::Valid => "valid",
        ExifStatus::Invalid => "invalid",
    };
    let (capture, offset) = match analysis.capture {
        CaptureTime::Exif {
            source,
            offset_status,
            ..
        } => (
            match source {
                ExifSource::Original => "exif_original",
                ExifSource::Digitized => "exif_digitized",
                ExifSource::Modified => "exif_modified",
            },
            match offset_status {
                OffsetStatus::Missing => "missing",
                OffsetStatus::Valid => "valid",
                OffsetStatus::Invalid => "invalid",
            },
        ),
        CaptureTime::FileModified(_) => ("file_mtime", "unavailable"),
        CaptureTime::Unknown => ("unknown", "unavailable"),
    };
    println!(
        "format={} size={}x{} orientation={} thumbnail={}x{} color={} exif={exif} capture={capture} offset={offset} reserved_bytes={} normalization={} hash_version={}",
        analysis.format.name(),
        analysis.encoded_dimensions.0,
        analysis.encoded_dimensions.1,
        analysis.orientation,
        analysis.thumbnail_dimensions.0,
        analysis.thumbnail_dimensions.1,
        analysis.color.name(),
        analysis.reserved_bytes(),
        NORMALIZATION_VERSION,
        HASH_VERSION,
    );
    if fingerprints {
        println!(
            "sha256={} dhash={} phash={}",
            hex(&analysis.sha256),
            hex(&analysis.dhash),
            hex(&analysis.phash)
        );
    }
    ExitCode::SUCCESS
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn skipped(reason: &str) -> ExitCode {
    eprintln!("skip={reason}");
    ExitCode::from(2)
}

fn usage() -> ExitCode {
    eprintln!("Usage: momentia-image-poc analyze INPUT [NEW_THUMBNAIL_PNG] [--show-hashes]");
    eprintln!("       momentia-image-poc inventory FOLDER");
    ExitCode::from(64)
}
