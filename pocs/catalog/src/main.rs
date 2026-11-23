#[cfg(feature = "decode-benchmark")]
use momentia_catalog_poc::MAX_PAGE;
use momentia_catalog_poc::{Catalog, ScanMode, ScanStats, new_id};
use std::error::Error;
use std::io::{self, Write};
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessIoCounters, GetProcessTimes, IO_COUNTERS,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn process_metrics() -> io::Result<(u64, u64, usize)> {
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    let mut io_counts = IO_COUNTERS::default();
    let mut memory = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // The pseudo handle belongs to this process. All output buffers remain
    // writable for the Win32 calls and have the size specified by the ABI.
    unsafe {
        let process = GetCurrentProcess();
        if GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) == 0
            || GetProcessIoCounters(process, &mut io_counts) == 0
            || GetProcessMemoryInfo(
                process,
                (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                memory.cb,
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    Ok((
        ticks(kernel) + ticks(user),
        io_counts.ReadTransferCount,
        memory.PrivateUsage,
    ))
}

fn print_phase(
    label: &str,
    phase: &str,
    operation: impl FnOnce() -> Result<(ScanStats, u64, u64, u64)>,
) -> Result<()> {
    let start = Instant::now();
    let (cpu_before, io_before, initial) = process_metrics()?;
    let (outcome, peak) = thread::scope(|scope| {
        let (done, receive) = mpsc::channel::<()>();
        let monitor = scope.spawn(move || -> io::Result<usize> {
            let mut peak = initial;
            while receive.recv_timeout(Duration::from_millis(10)) == Err(RecvTimeoutError::Timeout)
            {
                peak = peak.max(process_metrics()?.2);
            }
            Ok(peak.max(process_metrics()?.2))
        });
        let outcome = operation();
        drop(done);
        (
            outcome,
            monitor.join().expect("metric sampler never panics"),
        )
    });
    let elapsed = start.elapsed().as_secs_f64();
    let (cpu_after, io_after, _) = process_metrics()?;
    let (stats, decoded, decode_bytes, budget_peak) = outcome?;
    if !stats.completed {
        return Err(io::Error::other("synthetic scan did not complete").into());
    }
    println!(
        concat!(
            "{{\"fixture\":\"{}\",\"phase\":\"{}\",\"candidates\":{},\"changed\":{},",
            "\"wall_seconds\":{:.3},\"cpu_seconds\":{:.3},\"scanner_payload_bytes\":{},\"process_read_bytes\":{},",
            "\"private_bytes_sampled_peak\":{},\"hashed\":{},\"decode_calls\":{},\"decode_payload_bytes\":{},",
            "\"worker_budget_peak_bytes\":{}}}"
        ),
        label,
        phase,
        stats.candidates,
        stats.new_or_changed,
        elapsed,
        (cpu_after - cpu_before) as f64 / 10_000_000.0,
        stats.payload_bytes,
        io_after - io_before,
        peak?,
        stats.hashed,
        decoded,
        decode_bytes,
        budget_peak
    );
    Ok(())
}

#[cfg(feature = "decode-benchmark")]
fn decode_fixture(catalog: &Catalog, source: &str, root: &Path) -> Result<(u64, u64, u64)> {
    let budget = momentia_image_poc::WorkerBudget::default();
    let (mut cursor, mut decoded, mut bytes) = (0, 0, 0);
    loop {
        let page = catalog.page(source, cursor, MAX_PAGE)?;
        if page.is_empty() {
            break;
        }
        for item in page {
            let result = momentia_image_poc::analyze(&root.join(&item.relative), &budget)
                .map_err(|skip| io::Error::other(format!("fixture decode failed: {skip:?}")))?;
            if result.encoded_dimensions != (4000, 3000)
                || item.sha256.as_deref() != Some(result.sha256.as_slice())
            {
                return Err(io::Error::other(
                    "unexpected fixture dimensions or decoded-input digest",
                )
                .into());
            }
            if result.thumbnail_png().is_empty() {
                return Err(io::Error::other("empty fixture thumbnail").into());
            }
            decoded += 1;
            bytes += u64::try_from(item.byte_size)?;
            cursor = item.id;
        }
    }
    Ok((decoded, bytes, budget.peak_reserved_bytes()))
}

#[cfg(not(feature = "decode-benchmark"))]
fn decode_fixture(_: &Catalog, _: &str, _: &Path) -> Result<(u64, u64, u64)> {
    Err(io::Error::other("12 MP benchmark requires --features decode-benchmark").into())
}

fn benchmark(root: &Path, fixture: &str) -> Result<()> {
    let mut catalog = Catalog::open_named(&new_id()?)?;
    let source = catalog.register_local(root)?;
    // Only generated fixtures have this marker. The standalone analysis path
    // is used here for measurement. Production workers need a held snapshot.
    let marker = std::fs::symlink_metadata(root.join("momentia-generated-fixtures"))?;
    if !marker.is_file() || marker.len() != 0 {
        return Err(io::Error::other("synthetic fixture marker missing").into());
    }
    let mode = if fixture == "12mp-100" {
        ScanMode::HashChanges
    } else {
        ScanMode::Metadata
    };
    print_phase(fixture, "initial", || {
        let stats = catalog.scan(&source, mode, |_| Ok(()))?;
        let (decoded, bytes, budget) = if fixture == "12mp-100" {
            decode_fixture(&catalog, &source, root)?
        } else {
            (0, 0, 0)
        };
        Ok((stats, decoded, bytes, budget))
    })?;
    print_phase(fixture, "warm", || {
        let stats = catalog.scan(&source, mode, |_| Ok(()))?;
        if stats.new_or_changed != 0 || stats.hashed != 0 {
            return Err(io::Error::other("fixture unexpectedly changed before warm scan").into());
        }
        Ok((stats, 0, 0, 0))
    })?;
    eprintln!(
        "SQLite {} ({})",
        catalog.sqlite_version()?.0,
        catalog.sqlite_version()?.1
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [subcommand, catalog, source] if subcommand == "stall-after-batch" => {
            let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
            let mut catalog = Catalog::open_named(catalog.to_str().ok_or_else(invalid)?)?;
            let source = source.to_str().ok_or_else(invalid)?;
            let mut files = 0;
            catalog.scan(source, ScanMode::Metadata, |path| {
                if path.extension().is_some_and(|ext| ext == "jpg") {
                    files += 1;
                }
                if files == 270 {
                    println!("stalled");
                    io::stdout().flush()?;
                    loop {
                        thread::park();
                    }
                }
                Ok(())
            })?;
            Ok(())
        }
        [subcommand, root, fixture]
            if subcommand == "benchmark"
                && matches!(
                    fixture.to_str(),
                    Some("tiny-100" | "tiny-1000" | "tiny-10000" | "tiny-50000" | "12mp-100")
                ) =>
        {
            benchmark(
                Path::new(root),
                fixture.to_str().expect("matched an ASCII label"),
            )
        }
        _ => Err(io::Error::other("use benchmark <synthetic directory> <fixture label>").into()),
    }
}
