use super::*;
use std::{
    os::windows::{
        fs::MetadataExt,
        io::{FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Command, Stdio},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{ERROR_DISK_FULL, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Threading::{
            CREATE_NO_WINDOW, OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
            TerminateProcess, WaitForSingleObject,
        },
    },
};

pub(crate) struct DestinationWriter<'a> {
    file: &'a mut File,
    remaining: Option<usize>,
}

impl<'a> DestinationWriter<'a> {
    pub(crate) fn new(file: &'a mut File, remaining: Option<usize>) -> Self {
        Self { file, remaining }
    }
}

impl Write for DestinationWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match &mut self.remaining {
            None => self.file.write(bytes),
            Some(0) => Err(io::Error::from_raw_os_error(ERROR_DISK_FULL as i32)),
            Some(remaining) => {
                let count = self.file.write(&bytes[..bytes.len().min(*remaining)])?;
                *remaining -= count;
                Ok(count)
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn stamp(path: &Path) -> ([u8; 32], u64) {
    let metadata = fs::metadata(path).unwrap();
    let mut file = File::open(path).unwrap();
    let digest = transfer(&mut file, &mut io::sink(), metadata.len(), || Ok(())).unwrap();
    (digest, metadata.last_write_time())
}

fn source_stamps(scratch: &Scratch) -> Vec<([u8; 32], u64)> {
    (0..scratch.assets.len())
        .map(|i| stamp(&scratch.source.join(format!("合成-{i}.png"))))
        .collect()
}

struct Process {
    pid: u32,
    parent: u32,
    name: String,
}

fn children_of(parents: &[u32]) -> Vec<Process> {
    let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    assert_ne!(handle, INVALID_HANDLE_VALUE, "test process snapshot");
    let _snapshot = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    assert_ne!(unsafe { Process32FirstW(handle, &mut entry) }, 0);
    let mut rows = Vec::new();
    loop {
        if parents.contains(&entry.th32ParentProcessID) {
            let length = entry
                .szExeFile
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(entry.szExeFile.len());
            rows.push(Process {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(&entry.szExeFile[..length]),
            });
        }
        if unsafe { Process32NextW(handle, &mut entry) } == 0 {
            break;
        }
    }
    rows
}

fn await_encoder_termination(control: &Control) -> (u32, u32) {
    let deadline = Instant::now() + Duration::from_secs(240);
    loop {
        let progress = control.progress();
        assert!(
            progress.phase != Phase::Completed && Instant::now() < deadline,
            "the tested encoder must stop during a frame run: {progress:?}"
        );
        if progress.phase == Phase::Encode && (1..progress.total).contains(&progress.completed) {
            let parent = std::process::id();
            let children: Vec<_> = children_of(&[parent])
                .into_iter()
                .filter(|p| p.name.eq_ignore_ascii_case("ffmpeg.exe"))
                .collect();
            assert_eq!(
                children.len(),
                1,
                "the exclusive acceptance renderer owns one ffmpeg child"
            );
            let encoder = &children[0];
            let handle =
                unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, encoder.pid) };
            assert!(!handle.is_null(), "test-owned encoder handle");
            let _held = unsafe { OwnedHandle::from_raw_handle(handle) };
            assert!(
                children_of(&[parent])
                    .iter()
                    .any(|p| { p.pid == encoder.pid && p.name.eq_ignore_ascii_case("ffmpeg.exe") }),
                "confirm the open process is the test-owned encoder"
            );
            const TEST_EXIT: u32 = 0xe100_0009;
            assert_ne!(unsafe { TerminateProcess(handle, TEST_EXIT) }, 0);
            assert_eq!(unsafe { WaitForSingleObject(handle, 5_000) }, WAIT_OBJECT_0);
            // The production Runner owns the job; only the direct child is
            // explicitly terminated here to exercise its unexpected-exit path.
            return (progress.completed, encoder.pid);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn assert_no_media_children(terminated: u32) {
    let parent = std::process::id();
    assert!(
        !children_of(&[parent, terminated]).iter().any(|p| {
            p.parent == terminated
                || ["ffmpeg.exe", "ffprobe.exe"]
                    .iter()
                    .any(|name| p.name.eq_ignore_ascii_case(name))
        }),
        "a renderer child remains after returning to its caller"
    );
}

fn disk_headroom(root: &Path) {
    let root = winfs::wide(root.as_os_str());
    let mut available = 0;
    assert_ne!(
        unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut available, null_mut(), null_mut()) },
        0
    );
    assert!(
        available >= 3 * 1024 * 1024 * 1024,
        "require 3 GiB free for one bounded attempt and preserve volume headroom"
    );
}

#[test]
#[ignore = "run this separately with the verified P0-B suite and available scratch space"]
fn release_acceptance_120_slots_survives_unexpected_encoder_exit() {
    let scratch = Scratch::new(120);
    disk_headroom(&scratch.work);
    let before = source_stamps(&scratch);
    let renderer = verified_renderer(&scratch);
    let timeout = Duration::from_secs(240);
    let spec = plan(90, Preset::Landscape1080p, &scratch.assets);
    let output = scratch.output.join("合成120秒.mp4");
    let control = Control::default();
    let started = Instant::now();
    let (first, (frame, terminated)) = thread::scope(|scope| {
        let supervisor = scope.spawn(|| await_encoder_termination(&control));
        let first = renderer.render(
            spec.clone(),
            &output,
            &scratch.protected(),
            timeout,
            &control,
            |key| scratch.resolve(key),
        );
        if !matches!(
            first,
            Err(Error::EncoderExit {
                phase: Phase::Encode,
                ..
            })
        ) {
            // Wake/finish the supervisor on a staging failure instead of waiting its deadline.
            control.set(Phase::Completed, 0, 0);
        }
        (first, supervisor.join().unwrap())
    });
    assert_eq!(
        first,
        Err(Error::EncoderExit {
            phase: Phase::Encode,
            status: 0xe100_0009
        })
    );
    assert!(!output.exists());
    assert!(fs::read_dir(&scratch.output).unwrap().next().is_none());
    assert_no_media_children(terminated);
    let first_elapsed = started.elapsed();
    let retry = Instant::now();
    let result = renderer
        .render(
            spec.clone(),
            &output,
            &scratch.protected(),
            timeout,
            &Control::default(),
            |_| panic!("retry must use all verified staging"),
        )
        .unwrap();
    let retry_elapsed = retry.elapsed();
    assert_eq!(
        (
            result.frame_count,
            result.duration_seconds,
            result.reused_frames
        ),
        (3600, 120, 120)
    );
    let published = stamp(&output);
    assert_eq!(published.0, result.sha256);
    let bytes = fs::metadata(&output).unwrap().len();

    let conflict = renderer.render(
        plan(91, Preset::Landscape1080p, &scratch.assets),
        &output,
        &scratch.protected(),
        timeout,
        &Control::default(),
        |_| panic!("no source reads on conflict"),
    );
    assert_eq!(conflict, Err(Error::OutputExists));
    let receipt = renderer
        .render(
            spec,
            &output,
            &scratch.protected(),
            timeout,
            &Control::default(),
            |_| panic!("no source reads on receipt recovery"),
        )
        .unwrap();
    assert!(receipt.recovered_publication);
    assert_eq!(source_stamps(&scratch), before);
    assert_no_media_children(terminated);
    println!(
        "unexpected exit after frame {frame}, {first_elapsed:?}; retry {retry_elapsed:?}, 3600 frames/120s, {bytes} bytes, 120 reused slots"
    );
    native_playback(&output, 120);
    assert_eq!(stamp(&output), published);
}

fn native_playback(output: &Path, seconds: u32) {
    let windows = std::env::var_os("SystemRoot").expect("Windows system directory");
    let mut child =
        Command::new(Path::new(&windows).join("System32/WindowsPowerShell/v1.0/powershell.exe"))
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-STA", "-File"])
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/NativePlayback.ps1"))
            .arg("-Path")
            .arg(output)
            .arg("-Seconds")
            .arg(seconds.to_string())
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
    let deadline = Instant::now() + Duration::from_secs(40);
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
        child.wait().unwrap();
        panic!("WPF native playback timed out");
    }
    let report = child.wait_with_output().unwrap();
    assert!(
        report.status.success(),
        "WPF native playback: {}",
        String::from_utf8_lossy(&report.stderr)
    );
    println!("{}", String::from_utf8_lossy(&report.stdout).trim());
}

#[test]
#[ignore = "requires the verified P0-B suite"]
fn release_acceptance_simulated_destination_full_does_not_publish() {
    let scratch = Scratch::new(1);
    let before = source_stamps(&scratch);
    let mut renderer = verified_renderer(&scratch);
    let spec = plan(91, Preset::Landscape1080p, &scratch.assets);
    let output = scratch.output.join("容量不足.mp4");
    let timeout = Duration::from_secs(60);
    renderer.destination_write_limit = Some(1024);
    assert_eq!(
        renderer.render(
            spec.clone(),
            &output,
            &scratch.protected(),
            timeout,
            &Control::default(),
            |key| scratch.resolve(key)
        ),
        Err(Error::Io(io::ErrorKind::StorageFull))
    );
    assert!(!output.exists());
    assert!(fs::read_dir(&scratch.output).unwrap().next().is_none());
    assert!(
        !scratch
            .work
            .join("job-000000000000005b/publication.json")
            .exists()
    );
    assert_eq!(source_stamps(&scratch), before);
    renderer.destination_write_limit = None;
    let released = renderer
        .render(
            spec,
            &output,
            &scratch.protected(),
            timeout,
            &Control::default(),
            |_| panic!("retry should recover verified staging"),
        )
        .unwrap();
    assert_eq!((released.frame_count, released.reused_frames), (30, 1));
    assert_eq!(stamp(&output).0, released.sha256);
    assert_eq!(source_stamps(&scratch), before);
    println!(
        "simulated ERROR_DISK_FULL after 1024 destination bytes; no output/receipt; real retry succeeded"
    );
}
