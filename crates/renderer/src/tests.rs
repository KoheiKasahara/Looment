use std::{path::PathBuf, sync::Barrier, thread};

use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

use super::*;

#[path = "release_acceptance.rs"]
mod release_acceptance;
pub(super) use release_acceptance::DestinationWriter;

fn synthetic(red: u8) -> Vec<u8> {
    let mut encoded = Vec::new();
    PngEncoder::new(&mut encoded)
        .write_image(&[red, 20, 40, red, 30, 60], 1, 2, ExtendedColorType::Rgb8)
        .unwrap();
    encoded
}

fn plan(job_id: u64, preset: Preset, assets: &[Vec<u8>]) -> RenderPlan {
    RenderPlan {
        job_id,
        project_id: 143,
        project_revision: 75,
        selection_revision: 35,
        settings_sha256: [7; 32],
        versions: Versions {
            normalization: "analysis-fixture-v1".into(),
            hash: "hash-fixture-v1".into(),
            metrics: "metrics-fixture-v1".into(),
            selection: "selection-fixture-v1".into(),
        },
        preset,
        slots: assets
            .iter()
            .enumerate()
            .map(|(index, bytes)| {
                let key = AssetKey {
                    media_id: index as i64,
                    revision_id: 31,
                };
                Slot {
                    position: index as u32,
                    source: key,
                    selected: key,
                    byte_length: bytes.len() as u64,
                    sha256: Sha256::digest(bytes).into(),
                    byte_variant: 0,
                    reason: "fixture".into(),
                }
            })
            .collect(),
    }
}

struct Scratch {
    _root: tempfile::TempDir,
    source: PathBuf,
    work: PathBuf,
    output: PathBuf,
    assets: Vec<Vec<u8>>,
}

impl Scratch {
    fn new(count: usize) -> Self {
        let root = tempfile::Builder::new()
            .prefix("momentia-render-test-")
            .tempdir()
            .unwrap();
        let source = root.path().join("source");
        let work = root.path().join("work");
        let output = root.path().join("output");
        for path in [&source, &work, &output] {
            fs::create_dir(path).unwrap();
        }
        let assets: Vec<_> = (0..count)
            .map(|index| synthetic((120 + index) as u8))
            .collect();
        for (index, bytes) in assets.iter().enumerate() {
            fs::write(source.join(format!("合成-{index}.png")), bytes).unwrap();
        }
        Self {
            _root: root,
            source,
            work,
            output,
            assets,
        }
    }

    fn resolve(&self, key: AssetKey) -> Option<SourceLocation> {
        Some(SourceLocation {
            approved_root: self.source.clone(),
            relative_file: format!("合成-{}.png", key.media_id).into(),
            identity: None,
        })
    }

    fn protected(&self) -> [ProtectedRoot; 1] {
        [ProtectedRoot {
            path: self.source.clone(),
            kind: RootKind::Local,
        }]
    }

    fn assert_unchanged(&self) {
        for (index, bytes) in self.assets.iter().enumerate() {
            assert_eq!(
                fs::read(self.source.join(format!("合成-{index}.png"))).unwrap(),
                *bytes
            );
        }
    }
}

#[test]
fn rejects_changed_slot_order_and_freezes_manifest() {
    let scratch = Scratch::new(1);
    let root = Directory::open(&scratch.work, false).unwrap();
    let mut plan = plan(61, Preset::Landscape1080p, &scratch.assets);
    plan.slots[0].position = 1;
    assert_eq!(plan.validate(), Err(Error::InvalidManifest));
    plan.slots[0].position = 0;
    let mut manifest = Manifest {
        version: 1,
        dimensions: (1920, 1080),
        frame_count: 30,
        fps: 30,
        plan,
        renderer_normalization: RENDER_NORMALIZATION_VERSION.into(),
        destination_id: [1; 32],
        encoder_build: encoder::VERIFIED_BUILD.into(),
        encoder_suite_sha256: [2; 32],
    };
    freeze(&root, &manifest).unwrap();
    freeze(&root, &manifest).unwrap();
    manifest.plan.project_revision += 1;
    assert_eq!(freeze(&root, &manifest), Err(Error::ManifestConflict));
}

#[test]
fn denies_concurrent_scope_lock_and_does_not_clobber_when_promoting() {
    let scratch = Scratch::new(1);
    let directory = Directory::open(&scratch.work, false).unwrap();
    let held = directory.lock().unwrap();
    assert_eq!(directory.lock().err(), Some(Error::Busy));
    drop(held);
    directory.lock().unwrap();

    let files = [
        scratch.output.join("racing-one.mp4"),
        scratch.output.join("racing-two.mp4"),
    ];
    let output = scratch.output.join("published.mp4");
    fs::write(&files[0], b"first synthetic transfer").unwrap();
    fs::write(&files[1], b"second synthetic transfer").unwrap();
    let output_dir = Directory::open(&scratch.output, true).unwrap();
    let barrier = Barrier::new(2);
    let [a, b] = thread::scope(|scope| {
        let a = scope.spawn(|| {
            barrier.wait();
            publish_handle(
                &output_dir.read_for_publication(files[0].file_name().unwrap())?,
                &output,
            )
        });
        let b = scope.spawn(|| {
            barrier.wait();
            publish_handle(
                &output_dir.read_for_publication(files[1].file_name().unwrap())?,
                &output,
            )
        });
        [a.join().unwrap(), b.join().unwrap()]
    });
    assert!(matches!(
        (a, b),
        (Ok(()), Err(Error::OutputExists)) | (Err(Error::OutputExists), Ok(()))
    ));
    assert!(fs::read(output).unwrap().ends_with(b"synthetic transfer"));
}

#[test]
fn rejects_hard_links_and_unsafe_windows_names() {
    let scratch = Scratch::new(1);
    let path = scratch.source.join("hardlink.png");
    fs::hard_link(scratch.source.join("合成-0.png"), path).unwrap();
    let root = Directory::open(&scratch.source, true).unwrap();
    assert_eq!(
        root.read(OsStr::new("hardlink.png")).err(),
        Some(Error::UnsafePath)
    );
    for name in [r"C:\out", "asset:ads", "PRN.mp4", "..", "trailing."] {
        assert_eq!(check_name(OsStr::new(name)), Err(Error::UnsafePath));
    }
}

#[test]
fn refuses_unverified_suite() {
    let scratch = Scratch::new(1);
    fs::write(scratch.work.join("unexpected.dll"), b"synthetic bytes").unwrap();
    assert_eq!(
        VerifiedEncoder::open(&scratch.work).err(),
        Some(Error::UnverifiedEncoder)
    );
}

fn verified_renderer(scratch: &Scratch) -> Renderer {
    let suite =
        std::env::var_os("MOMENTIA_ENCODER_DIRECTORY").expect("set the verified external suite");
    Renderer::new(
        &scratch.work,
        VerifiedEncoder::open(Path::new(&suite)).unwrap(),
    )
    .unwrap()
}

#[test]
#[ignore = "requires the Windows P0-B suite explicitly supplied by the operator"]
fn unsafe_encoder_dump_destination_stops_before_image_resolution() {
    let scratch = Scratch::new(1);
    let mut renderer = verified_renderer(&scratch);
    renderer.dump_policy = Some(|image| match image {
        Image::Ffprobe => Err(io::ErrorKind::PermissionDenied.into()),
        Image::Ffmpeg => Ok(momentia_windows_privacy::DumpEnvironment {
            local_app_data: r"C:\Synthetic\Local".into(),
            user_profile: r"C:\Synthetic".into(),
        }),
        _ => unreachable!(),
    });
    let output = scratch.output.join("synthetic.mp4");
    assert_eq!(
        renderer.render(
            plan(31, Preset::Landscape1080p, &scratch.assets),
            &output,
            &scratch.protected(),
            Duration::from_secs(10),
            &Control::default(),
            |_| panic!("unsafe encoder policy must not resolve any image"),
        ),
        Err(Error::DumpPolicy),
    );
    assert!(!scratch.work.join("job-000000000000001f").exists());
    assert!(!output.exists());
}

#[test]
#[ignore = "requires the Windows P0-B suite explicitly supplied by the operator"]
fn rejects_a_byte_identical_replacement_with_another_native_file_id() {
    let scratch = Scratch::new(1);
    let root = Directory::open(&scratch.source, false)
        .unwrap()
        .identity()
        .unwrap();
    let name = "合成-0.png";
    let path = scratch.source.join(name);
    let originally = crate::winfs::file_identity(&File::open(&path).unwrap()).unwrap();
    fs::rename(&path, scratch.source.join("held.png")).unwrap();
    fs::write(&path, &scratch.assets[0]).unwrap();
    assert_ne!(
        originally,
        crate::winfs::file_identity(&File::open(&path).unwrap()).unwrap()
    );

    let output = scratch.output.join("not-published.mp4");
    let result = verified_renderer(&scratch).render(
        plan(65, Preset::Landscape1080p, &scratch.assets),
        &output,
        &scratch.protected(),
        Duration::from_secs(20),
        &Control::default(),
        |_| {
            Some(SourceLocation {
                approved_root: scratch.source.clone(),
                relative_file: name.into(),
                identity: Some(SourceIdentity {
                    root,
                    file: originally,
                }),
            })
        },
    );
    assert_eq!(result, Err(Error::SourceChanged { position: 0 }));
    assert!(!output.exists());
}

#[test]
#[ignore = "requires the Windows P0-B suite explicitly supplied by the operator"]
fn renders_both_orientations_and_checks_source_evidence() {
    let mut scratch = Scratch::new(2);
    for folder in [&mut scratch.source, &mut scratch.output] {
        for _ in 0..3 {
            folder.push("長い合成パス".repeat(14));
        }
        fs::create_dir_all(&*folder).unwrap();
        assert!(folder.as_os_str().encode_wide().count() > 260);
    }
    for (index, bytes) in scratch.assets.iter().enumerate() {
        fs::write(scratch.source.join(format!("合成-{index}.png")), bytes).unwrap();
    }
    let renderer = verified_renderer(&scratch);
    for (job, preset, count, name) in [
        (9, Preset::Landscape1080p, 2, "横.mp4"),
        (10, Preset::Portrait1080p, 1, "縦.mp4"),
    ] {
        let spec = plan(job, preset, &scratch.assets[..count]);
        let output = scratch.output.join(name);
        let control = Control::default();
        let result = renderer
            .render(
                spec.clone(),
                &output,
                &scratch.protected(),
                Duration::from_secs(90),
                &control,
                |key| scratch.resolve(key),
            )
            .unwrap_or_else(|error| panic!("{error} at {:?}", control.progress()));
        assert_eq!(result.duration_seconds, count as u32);
        assert_eq!(result.frame_count, count as u32 * FPS);
        assert_eq!(
            result.sha256,
            <[u8; 32]>::from(Sha256::digest(fs::read(&output).unwrap()))
        );
        assert_eq!(control.progress().phase, Phase::Completed);
        assert!(!result.recovered_publication);
        let recovered = renderer
            .render(
                spec.clone(),
                &output,
                &scratch.protected(),
                Duration::from_secs(5),
                &Control::default(),
                |_| panic!("publication recovery must not access a source"),
            )
            .unwrap();
        assert!(recovered.recovered_publication);
        assert_eq!(recovered.sha256, result.sha256);
        let unrelated = RenderPlan {
            job_id: job + 100,
            ..spec.clone()
        };
        assert_eq!(
            renderer.render(
                unrelated,
                &output,
                &scratch.protected(),
                Duration::from_secs(5),
                &Control::default(),
                |_| None
            ),
            Err(Error::OutputExists)
        );
        fs::write(&output, b"unrelated synthetic output").unwrap();
        assert_eq!(
            renderer.render(
                spec,
                &output,
                &scratch.protected(),
                Duration::from_secs(5),
                &Control::default(),
                |_| None
            ),
            Err(Error::OutputExists)
        );
        assert_eq!(fs::read(&output).unwrap(), b"unrelated synthetic output");
    }

    let mut bad = plan(12, Preset::Landscape1080p, &scratch.assets);
    bad.slots[0].sha256[0] ^= 0xff;
    let invalid_output = scratch.output.join("changed.mp4");
    assert_eq!(
        renderer.render(
            bad,
            &invalid_output,
            &scratch.protected(),
            Duration::from_secs(30),
            &Control::default(),
            |key| scratch.resolve(key)
        ),
        Err(Error::SourceChanged { position: 0 })
    );
    assert!(!invalid_output.exists());
    scratch.assert_unchanged();
}

#[test]
#[ignore = "requires the Windows P0-B suite explicitly supplied by the operator"]
fn reuses_staging_after_cancellation_without_overwriting() {
    let scratch = Scratch::new(4);
    let renderer = verified_renderer(&scratch);
    let spec = plan(88, Preset::Landscape1080p, &scratch.assets);
    let output = scratch.output.join("recovered.mp4");
    let control = Control::default();
    let first = thread::scope(|scope| {
        let render = scope.spawn(|| {
            renderer.render(
                spec.clone(),
                &output,
                &scratch.protected(),
                Duration::from_secs(90),
                &control,
                |key| scratch.resolve(key),
            )
        });
        let start = Instant::now();
        while !render.is_finished() && start.elapsed() < Duration::from_secs(30) {
            if control.progress().phase == Phase::Encode {
                thread::sleep(Duration::from_millis(100));
                control.cancel();
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        render.join().unwrap()
    });
    assert_eq!(first, Err(Error::Cancelled), "{:?}", control.progress());
    assert!(!output.exists());

    // Registered after the first attempt and unselected: prohibit publication
    // into this root even if every selected source can be recovered from cache.
    let alias = Directory::open(&scratch.output, true)
        .unwrap()
        .path()
        .to_string_lossy()
        .to_lowercase();
    let changed_protection = [
        scratch.protected()[0].clone(),
        ProtectedRoot {
            path: alias.into(),
            kind: RootKind::DeclaredProvider,
        },
    ];
    assert_eq!(
        renderer.render(
            spec.clone(),
            &output,
            &changed_protection,
            Duration::from_secs(10),
            &Control::default(),
            |_| panic!("protected root check must precede source resolution")
        ),
        Err(Error::UnsafePath)
    );
    assert!(!output.exists());

    let cached = scratch.work.join("job-0000000000000058").join("000001.png");
    let png = fs::read(&cached).unwrap();
    fs::write(&cached, b"synthetic corrupted staging").unwrap();
    assert_eq!(
        renderer.render(
            spec.clone(),
            &output,
            &scratch.protected(),
            Duration::from_secs(10),
            &Control::default(),
            |_| None
        ),
        Err(Error::SourceUnavailable { position: 0 })
    );
    assert!(!output.exists());
    fs::write(&cached, png).unwrap();

    assert_eq!(
        renderer.render(
            spec.clone(),
            &output,
            &scratch.protected(),
            Duration::ZERO,
            &Control::default(),
            |_| None
        ),
        Err(Error::TimedOut)
    );

    let reused = renderer
        .render(
            spec,
            &output,
            &scratch.protected(),
            Duration::from_secs(90),
            &Control::default(),
            |_| None,
        )
        .unwrap();
    assert_eq!(reused.reused_frames, 4);
    assert_eq!(reused.frame_count, 120);
    scratch.assert_unchanged();
}

#[test]
fn refuses_junctions_in_a_source_path() {
    let scratch = Scratch::new(1);
    let junction = scratch.work.join("junction");
    let made = std::process::Command::new("cmd.exe")
        .args(["/D", "/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&scratch.source)
        .output()
        .unwrap();
    assert!(made.status.success());
    assert_eq!(
        Directory::open(&junction, true).err(),
        Some(Error::UnsafePath)
    );
    fs::remove_dir(junction).unwrap();
}

#[test]
fn reports_storage_full_from_a_streaming_write() {
    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from_raw_os_error(112))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut synthetic = &b"synthetic"[..];
    assert_eq!(
        transfer(&mut synthetic, &mut Full, 9, || Ok(())),
        Err(Error::Io(io::ErrorKind::StorageFull))
    );
}

#[test]
fn checks_registered_storage_and_output_roots_without_touching_declared_providers() {
    let scratch = Scratch::new(1);
    let work = Directory::open(&scratch.work, false).unwrap();
    let output = Directory::open(&scratch.output, true).unwrap();
    let provider = ProtectedRoot {
        path: r"\\invalid.invalid\synthetic".into(),
        kind: RootKind::DeclaredProvider,
    };
    assert_eq!(guard::validate(&work, &output, &[provider]), Ok(()));

    let provider_output = scratch.output.join("does-not-exist");
    let root = ProtectedRoot {
        path: provider_output.clone(),
        kind: RootKind::DeclaredProvider,
    };
    assert_eq!(
        guard::validate_lexical(&scratch.work, &provider_output, &[root]),
        Err(Error::UnsafePath)
    );

    for path in [&scratch.work, &scratch.output] {
        let relative_alias = Directory::open(path, true)
            .unwrap()
            .path()
            .to_string_lossy()
            .to_lowercase();
        let root = ProtectedRoot {
            path: relative_alias.into(),
            kind: RootKind::Local,
        };
        assert_eq!(
            guard::validate(&work, &output, &[root]),
            Err(Error::UnsafePath)
        );
    }
}
