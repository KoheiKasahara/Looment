#![cfg(target_os = "windows")]

use momentia_catalog_poc::{Catalog, MAX_PAGE, ScanMode, new_id};
use rusqlite::{Connection, OpenFlags};
use std::fs::{self, FileTimes, OpenOptions};
use std::io::{self, BufRead, BufReader};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn fixture() -> (String, PathBuf) {
    let name = new_id().unwrap();
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
        .join(format!("catalog-test-{name}"));
    fs::create_dir(&path).unwrap();
    (name, path)
}

#[test]
fn same_stamp_overwrite_and_local_root_rebind() -> Result {
    let (name, rig) = fixture();
    let source = rig.join("元のルート");
    let relative = PathBuf::from("写".repeat(100))
        .join("真".repeat(100))
        .join("資料 & 入力.JPEG");
    let original = source.join(&relative);
    assert!(original.as_os_str().len() > 260);
    fs::create_dir_all(original.parent().unwrap())?;
    fs::write(&original, b"frame-a")?;
    let mut catalog = Catalog::open_named(&name)?;
    assert!(Catalog::open_named(&name).is_err());
    let id = catalog.register_local(&source)?;
    assert!(catalog.register_local(&source).is_err());
    assert!(catalog.register_local(original.parent().unwrap()).is_err());
    assert!(catalog.register_local(&rig).is_err());
    let before = fs::metadata(&original)?;
    let stats = catalog.scan(&id, ScanMode::HashChanges, |_| Ok(()))?;
    assert!(stats.completed);
    assert_eq!(
        (stats.candidates, stats.new_or_changed, stats.payload_bytes),
        (1, 1, 7)
    );
    let first = catalog.page(&id, 0, MAX_PAGE)?.pop().unwrap();
    assert_eq!(first.relative, relative);
    assert_eq!(first.identity.len(), 24);
    assert_eq!(fs::metadata(&original)?.modified()?, before.modified()?);
    assert_eq!(fs::read(&original)?, b"frame-a");

    // The fixture simulates editing in place while retaining file id/size/mtime.
    fs::write(&original, b"frame-b")?;
    OpenOptions::new()
        .write(true)
        .open(&original)?
        .set_times(FileTimes::new().set_modified(before.modified()?))?;
    let warm = catalog.scan(&id, ScanMode::HashChanges, |_| Ok(()))?;
    assert_eq!(
        (warm.new_or_changed, warm.hashed, warm.payload_bytes),
        (0, 0, 0)
    );
    let verify = catalog.scan(&id, ScanMode::VerifyAll, |_| Ok(()))?;
    assert_eq!(
        (verify.new_or_changed, verify.hashed, verify.payload_bytes),
        (1, 1, 7)
    );
    let second = catalog.page(&id, 0, MAX_PAGE)?.pop().unwrap();
    assert_eq!(
        (
            second.id,
            &second.identity,
            second.byte_size,
            second.mtime_100ns
        ),
        (
            first.id,
            &first.identity,
            first.byte_size,
            first.mtime_100ns
        )
    );
    assert_eq!(second.revision, first.revision + 1);
    assert_ne!(second.sha256, first.sha256);

    let moved = rig.join("再接続したルート");
    fs::rename(&source, &moved)?;
    assert!(catalog.scan(&id, ScanMode::Metadata, |_| Ok(())).is_err());
    fs::create_dir(&source)?;
    assert!(catalog.rebind_local(&id, &source).is_err());
    assert!(catalog.scan(&id, ScanMode::Metadata, |_| Ok(())).is_err());
    assert!(!catalog.page(&id, 0, MAX_PAGE)?[0].missing);
    catalog.rebind_local(&id, &moved)?;
    let resumed = catalog.scan(&id, ScanMode::HashChanges, |_| Ok(()))?;
    assert!(resumed.completed);
    assert_eq!((resumed.new_or_changed, resumed.hashed), (0, 0));
    assert_eq!(catalog.page(&id, 0, MAX_PAGE)?[0].id, first.id);
    assert_eq!(fs::read(moved.join(relative))?, b"frame-b");
    Ok(())
}

fn prepare_batch() -> (String, PathBuf, Catalog, String) {
    let (name, root) = fixture();
    for index in 0..300 {
        fs::write(root.join(format!("{index:03}.jpg")), b"synthetic").unwrap();
    }
    let mut catalog = Catalog::open_named(&name).unwrap();
    let id = catalog.register_local(&root).unwrap();
    assert!(
        catalog
            .scan(&id, ScanMode::Metadata, |_| Ok(()))
            .unwrap()
            .completed
    );
    (name, root, catalog, id)
}

#[test]
fn interrupted_scans_keep_previous_rows_and_online_backup_restores() -> Result {
    let (_, root, mut catalog, id) = prepare_batch();
    fs::remove_file(root.join("299.jpg"))?;
    let mut paths = 0;
    let error = catalog
        .scan(&id, ScanMode::Metadata, |_| {
            paths += 1;
            if paths == 270 {
                Err(io::ErrorKind::Interrupted.into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<io::Error>().unwrap().kind(),
        io::ErrorKind::Interrupted
    );
    assert!(
        catalog
            .page(&id, 0, u32::MAX)?
            .iter()
            .all(|file| !file.missing)
    );

    let fault = root.join("read-error.jpg");
    fs::write(&fault, b"synthetic")?;
    let locked = OpenOptions::new().read(true).share_mode(0).open(&fault)?;
    assert!(catalog.scan(&id, ScanMode::VerifyAll, |_| Ok(())).is_err());
    drop(locked);
    assert!(
        catalog
            .page(&id, 0, MAX_PAGE)?
            .iter()
            .all(|file| !file.missing)
    );
    let mut removed = false;
    assert!(
        catalog
            .scan(&id, ScanMode::Metadata, |path| {
                if path
                    .file_name()
                    .is_some_and(|name| name == "read-error.jpg")
                {
                    fs::remove_file(path)?;
                    removed = true;
                }
                Ok(())
            })
            .is_err()
    );
    assert!(removed);
    assert!(
        catalog
            .page(&id, 0, MAX_PAGE)?
            .iter()
            .all(|file| !file.missing)
    );

    let mut root_checkpoints = 0;
    let error = catalog
        .scan(&id, ScanMode::Metadata, |path| {
            if path.file_name() == root.file_name() {
                root_checkpoints += 1;
                if root_checkpoints == 2 {
                    return Err(io::ErrorKind::NotConnected.into());
                }
            }
            Ok(())
        })
        .unwrap_err();
    assert_eq!(
        (
            root_checkpoints,
            error.downcast_ref::<io::Error>().unwrap().kind()
        ),
        (2, io::ErrorKind::NotConnected)
    );
    assert!(
        catalog
            .page(&id, 0, MAX_PAGE)?
            .iter()
            .all(|file| !file.missing)
    );

    let resumed = catalog.scan(&id, ScanMode::HashChanges, |_| Ok(()))?;
    assert!(resumed.completed);
    assert_eq!((resumed.candidates, resumed.missing), (299, 1));
    let page = catalog.page(&id, 0, 200)?;
    let next = catalog.page(&id, page.last().unwrap().id, 200)?;
    assert_eq!((page.len(), next.len()), (200, 100));
    let missing: Vec<_> = page
        .iter()
        .chain(&next)
        .filter(|file| file.missing)
        .collect();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].relative, PathBuf::from("299.jpg"));
    let backup = catalog.backup()?;
    let image = Connection::open_with_flags(&backup, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let summary: (i64, i64) =
        image.query_row("SELECT count(*), sum(missing) FROM location", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    assert_eq!(summary, (300, 1));
    Ok(())
}

#[test]
fn killed_worker_releases_lock_and_resumes_without_false_missing() -> Result {
    let (name, root, catalog, id) = prepare_batch();
    fs::remove_file(root.join("299.jpg"))?;
    drop(catalog);
    let mut worker = Command::new(env!("CARGO_BIN_EXE_momentia-catalog-poc"))
        .args(["stall-after-batch", &name, &id])
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = worker.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        let mut line = String::new();
        let result = BufReader::new(stdout).read_line(&mut line).map(|_| line);
        let _ = tx.send(result);
    });
    let stalled = rx.recv_timeout(Duration::from_secs(8));
    let kill_result = worker.kill();
    let exit = worker.wait()?;
    reader.join().unwrap();
    assert_eq!(stalled??.trim(), "stalled");
    kill_result?;
    assert!(!exit.success());

    let mut resumed = Catalog::open_named(&name)?;
    assert!(
        resumed
            .page(&id, 0, MAX_PAGE)?
            .iter()
            .all(|file| !file.missing)
    );
    let stats = resumed.scan(&id, ScanMode::Metadata, |_| Ok(()))?;
    assert!(stats.completed);
    assert_eq!(stats.missing, 1);
    Ok(())
}

fn junction(link: &Path, target: &Path) -> Result {
    let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let status = Command::new(powershell).args(["-NoProfile", "-NonInteractive", "-Command",
        "$ErrorActionPreference = 'Stop'; New-Item -ItemType Junction -Path $env:MOMENTIA_FIXTURE_LINK -Target $env:MOMENTIA_FIXTURE_TARGET | Out-Null"])
        .env("MOMENTIA_FIXTURE_LINK", link).env("MOMENTIA_FIXTURE_TARGET", target).status()?;
    assert!(status.success());
    Ok(())
}

#[test]
fn junction_withholds_missing_and_unknown_provider_has_no_io() -> Result {
    let (name, rig) = fixture();
    let root = rig.join("source");
    let external = rig.join("excluded");
    fs::create_dir(&root)?;
    fs::create_dir(&external)?;
    fs::write(root.join("before.jpg"), b"synthetic")?;
    fs::write(external.join("escape.jpg"), b"excluded")?;
    let mut catalog = Catalog::open_named(&name)?;
    let id = catalog.register_local(&root)?;
    assert!(catalog.scan(&id, ScanMode::Metadata, |_| Ok(()))?.completed);
    fs::remove_file(root.join("before.jpg"))?;
    let link = root.join("junction");
    junction(&link, &external)?;
    assert!(catalog.register_local(&link).is_err());
    let blocked = catalog.scan(&id, ScanMode::VerifyAll, |_| Ok(()))?;
    assert!(!blocked.completed);
    assert_eq!(
        (
            blocked.candidates,
            blocked.payload_bytes,
            blocked.blocked_paths
        ),
        (0, 0, 1)
    );
    let page = catalog.page(&id, 0, 1)?;
    assert_eq!(page[0].relative, PathBuf::from("before.jpg"));
    assert!(!page[0].missing);

    for state in [
        "mirror",
        "stream",
        "offline",
        "online-only",
        "unknown",
        "stopped",
        "signed-out",
    ] {
        let provider = catalog.register_unverified_provider(&rig.join(state))?;
        let called = catalog.scan(&provider, ScanMode::VerifyAll, |_| {
            panic!("provider I/O was attempted")
        })?;
        assert!(!called.completed);
        assert_eq!(
            (
                called.candidates,
                called.payload_bytes,
                called.blocked_paths
            ),
            (0, 0, 1)
        );
    }
    fs::remove_dir(&link)?;
    assert_eq!(fs::read(external.join("escape.jpg"))?, b"excluded");
    Ok(())
}

#[test]
fn catalog_storage_rejects_hardlinks_and_junctions() -> Result {
    let (name, rig) = fixture();
    let mut catalog = Catalog::open_named(&name)?;
    let directory =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("MomentiaCatalogPoc");
    assert!(catalog.register_local(&directory).is_err());
    drop(catalog);
    let sentinel = rig.join("preserve.jpg");
    fs::write(&sentinel, b"synthetic original")?;
    let modified = fs::metadata(&sentinel)?.modified()?;
    for suffix in [
        "writer",
        "sqlite",
        "sqlite-wal",
        "sqlite-shm",
        "sqlite-journal",
    ] {
        let other = new_id()?;
        let alias = directory.join(format!("catalog-{other}.{suffix}"));
        fs::hard_link(&sentinel, &alias)?;
        assert!(
            Catalog::open_named(&other).is_err(),
            "accepted alias {suffix}"
        );
        fs::remove_file(alias)?;
    }
    let other = new_id()?;
    let alias = directory.join(format!("catalog-{other}.sqlite-journal"));
    junction(&alias, &rig)?;
    assert!(Catalog::open_named(&other).is_err());
    fs::remove_dir(&alias)?;
    assert_eq!(fs::read(&sentinel)?, b"synthetic original");
    assert_eq!(fs::metadata(&sentinel)?.modified()?, modified);
    Ok(())
}
