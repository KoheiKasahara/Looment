use std::{path::PathBuf, sync::Barrier, thread};

use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

use super::*;

#[path = "release_acceptance.rs"]
mod release_acceptance;
#[path = "streaming_acceptance.rs"]
mod streaming_acceptance;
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
                    caption: None,
                    capture_label: None,
                    kind: SlotKind::Photo,
                    chapter: None,
                    duration_ms: None,
                    focus: None,
                    video_start_ms: None,
                    video_audio: false,
                    is_portrait: false,
                }
            })
            .collect(),
        soundtrack: None,
        photo_duration_ms: DEFAULT_PHOTO_DURATION_MS,
        transition: Transition::None,
        transition_duration_ms: DEFAULT_TRANSITION_DURATION_MS,
        opening_slide: None,
        ending_slide: None,
        photo_fit: PhotoFit::Letterbox,
        motion: Motion::None,
        soundtrack_options: SoundtrackOptions::default(),
        extra_soundtracks: Vec::new(),
        quality: Quality::Standard,
        beat_sync: false,
        pair_portrait_photos: false,
    }
}

#[test]
fn duration_bounds_large_photo_plans() {
    let mut spec = plan(1, Preset::Landscape1080p, &vec![vec![1]; 1201]);
    spec.photo_duration_ms = 500;
    assert!(spec.validate().is_err());
    spec.slots.pop();
    assert!(spec.validate().is_ok());
    let size = serde_json::to_vec(&spec).unwrap().len() as u64;
    assert!(size > 256 * 1024 && size < MANIFEST_BYTES);
}

#[test]
fn chapter_slides_add_time_and_are_validated() {
    let mut spec = plan(2, Preset::Landscape1080p, &[vec![1], vec![2]]);
    assert!(spec.is_simple_one_second_cuts());
    spec.slots[1].chapter = Some(TitleSlide {
        title: "2日目".into(),
        subtitle: "8月13日（木）".into(),
        duration_ms: 1500,
        theme: SlideTheme::Dark,
    });
    assert!(spec.validate().is_ok());
    assert!(!spec.is_simple_one_second_cuts());
    assert_eq!(spec.total_duration_ms(), 3500);
    assert_eq!(spec.total_frames(), 105);
    spec.slots[1].chapter.as_mut().unwrap().title = " ".into();
    assert!(spec.validate().is_err());
    spec.slots[1].chapter.as_mut().unwrap().title = "2日目".into();
    spec.slots[1].chapter.as_mut().unwrap().duration_ms = 1250;
    assert!(spec.validate().is_err());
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
            .prefix("looment-render-test-")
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
        soundtrack: None,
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
        std::env::var_os("LOOMENT_ENCODER_DIRECTORY").expect("set the verified external suite");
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
        Image::Ffmpeg => Ok(looment_windows_privacy::DumpEnvironment {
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
fn renders_more_than_120_photos() {
    let scratch = Scratch::new(121);
    let renderer = verified_renderer(&scratch);
    let spec = plan(121, Preset::Landscape1080p, &scratch.assets);
    let result = renderer
        .render(
            spec,
            &scratch.output.join("121-photos.mp4"),
            &scratch.protected(),
            Duration::from_secs(300),
            &Control::default(),
            |key| scratch.resolve(key),
        )
        .unwrap();
    assert_eq!(result.frame_count, 121 * FPS);
    assert_eq!(result.duration_seconds, 121);
    scratch.assert_unchanged();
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

fn synthetic_wav(sample_rate: u32, channels: u16, tenths: u32) -> Vec<u8> {
    synthetic_tones(sample_rate, channels, tenths, |_| 440.0)
}

fn synthetic_tones(
    sample_rate: u32,
    channels: u16,
    tenths: u32,
    tone_hz: impl Fn(u32) -> f64,
) -> Vec<u8> {
    let frames = sample_rate * tenths / 10;
    let data = frames * u32::from(channels) * 2;
    let mut wav = Vec::with_capacity(44 + data as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * u32::from(channels) * 2).to_le_bytes());
    wav.extend_from_slice(&(channels * 2).to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for frame in 0..frames {
        let phase =
            f64::from(frame) * tone_hz(frame) * std::f64::consts::TAU / f64::from(sample_rate);
        let sample = (phase.sin() * 8_000.0) as i16;
        for _ in 0..channels {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
    }
    wav
}

#[test]
fn inspects_music_by_exact_local_bytes() {
    let scratch = Scratch::new(1);
    let wav = synthetic_wav(44_100, 1, 5);
    let path = scratch.source.join("合成の曲.wav");
    fs::write(&path, &wav).unwrap();
    assert_eq!(
        Soundtrack::inspect(&path),
        Ok(Soundtrack {
            byte_length: wav.len() as u64,
            sha256: Sha256::digest(&wav).into(),
            format: SoundtrackFormat::Wav,
        })
    );

    fs::write(scratch.source.join("notes.wav"), b"plain synthetic text").unwrap();
    fs::write(scratch.source.join("tiny.mp3"), b"ID3").unwrap();
    fs::hard_link(&path, scratch.source.join("linked.wav")).unwrap();
    for (name, error) in [
        ("notes.wav", Error::SoundtrackUnsupported),
        ("tiny.mp3", Error::SoundtrackUnsupported),
        ("missing.wav", Error::SoundtrackUnavailable),
        ("linked.wav", Error::SoundtrackUnsafePath),
    ] {
        assert_eq!(
            Soundtrack::inspect(&scratch.source.join(name)),
            Err(error),
            "{name}"
        );
    }
    assert_eq!(
        Soundtrack::inspect(Path::new("relative.wav")),
        Err(Error::SoundtrackUnsafePath)
    );
    let long_wav = synthetic_wav(48_000, 2, 15);
    let long_path = scratch.source.join("長さ計測.wav");
    fs::write(&long_path, &long_wav).unwrap();
    assert_eq!(
        Soundtrack::inspect_duration(&long_path),
        Ok(SoundtrackInfo {
            format: SoundtrackFormat::Wav,
            duration_ms: 1500,
        })
    );
    assert_eq!(
        Soundtrack::inspect_duration(&scratch.source.join("linked.wav")),
        Err(Error::SoundtrackUnsafePath)
    );
}

#[test]
fn silent_plans_keep_their_stored_form() {
    let scratch = Scratch::new(1);
    let silent = plan(91, Preset::Portrait1080p, &scratch.assets);
    let stored = serde_json::to_value(&silent).unwrap();
    assert!(stored.get("soundtrack").is_none());
    assert_eq!(
        serde_json::from_value::<RenderPlan>(stored).unwrap(),
        silent
    );

    let mut music = silent.clone();
    music.soundtrack = Some(Soundtrack {
        byte_length: MAX_SOUNDTRACK_BYTES + 1,
        sha256: [5; 32],
        format: SoundtrackFormat::Mp3,
    });
    assert_eq!(music.validate(), Err(Error::InvalidManifest));
}

#[test]
fn both_distribution_suites_have_complete_registered_hashes() {
    let silent = encoder::registered(EncoderSuite::VideoOnly).unwrap();
    let bgm = encoder::registered(EncoderSuite::Soundtrack).unwrap();
    assert_ne!(silent, bgm);
}

#[test]
#[ignore = "requires the Windows BGM suite explicitly supplied by the operator"]
fn renders_music_and_reuses_the_decoded_soundtrack() {
    let scratch = Scratch::new(2);
    let renderer = verified_renderer(&scratch);
    assert!(
        renderer.encoder.supports_soundtrack(),
        "supply the BGM suite"
    );
    // A one-second mono track is padded with silence to the two-second video.
    let wav = synthetic_wav(44_100, 1, 10);
    let music = scratch.source.join("合成の曲.wav");
    fs::write(&music, &wav).unwrap();
    let mut plan = plan(97, Preset::Landscape1080p, &scratch.assets);
    plan.soundtrack = Some(Soundtrack::inspect(&music).unwrap());
    let output = scratch.output.join("music.mp4");
    let render = |music: Vec<&Path>| {
        renderer.render_with_soundtrack(
            plan.clone(),
            &output,
            music.as_slice(),
            &scratch.protected(),
            Duration::from_secs(60),
            &Control::default(),
            |key| scratch.resolve(key),
        )
    };

    let first = render(vec![music.as_path()]).unwrap();
    assert_eq!((first.frame_count, first.duration_seconds), (60, 2));
    assert!(!first.reused_soundtrack);
    let published = fs::read(&output).unwrap();
    assert_eq!(<[u8; 32]>::from(Sha256::digest(&published)), first.sha256);

    // Without the original file the verified PCM in the job is enough.
    fs::remove_file(&output).unwrap();
    fs::remove_file(&music).unwrap();
    let again = render(Vec::new()).unwrap();
    assert!(again.reused_soundtrack);
    assert_eq!(again.reused_frames, 2);
    assert_eq!(
        <[u8; 32]>::from(Sha256::digest(fs::read(&output).unwrap())),
        again.sha256
    );

    // A changed file never replaces the frozen evidence of another job.
    fs::write(&music, synthetic_wav(48_000, 2, 10)).unwrap();
    plan.job_id = 98;
    let changed = scratch.output.join("changed.mp4");
    assert_eq!(
        renderer.render_with_soundtrack(
            plan.clone(),
            &changed,
            &[music.as_path()],
            &scratch.protected(),
            Duration::from_secs(60),
            &Control::default(),
            |key| scratch.resolve(key),
        ),
        Err(Error::SoundtrackChanged)
    );
    assert!(!changed.exists());
    scratch.assert_unchanged();
}

#[test]
#[ignore = "requires the Windows BGM suite explicitly supplied by the operator"]
fn stops_on_music_the_suite_cannot_decode() {
    let scratch = Scratch::new(1);
    let renderer = verified_renderer(&scratch);
    let mut bytes = synthetic_wav(44_100, 2, 5);
    // Keep the RIFF/WAVE signature but corrupt the format chunk.
    bytes[20..22].copy_from_slice(&0x7777_u16.to_le_bytes());
    let music = scratch.source.join("broken.wav");
    fs::write(&music, &bytes).unwrap();
    let mut plan = plan(99, Preset::Portrait1080p, &scratch.assets);
    plan.soundtrack = Some(Soundtrack::inspect(&music).unwrap());
    let output = scratch.output.join("broken.mp4");
    assert_eq!(
        renderer.render_with_soundtrack(
            plan,
            &output,
            &[music.as_path()],
            &scratch.protected(),
            Duration::from_secs(30),
            &Control::default(),
            |key| scratch.resolve(key),
        ),
        Err(Error::SoundtrackUnsupported)
    );
    assert!(!output.exists());
}

#[test]
#[ignore = "requires the Windows P0-B suite explicitly supplied by the operator"]
fn renders_variable_duration_slides_captions_and_transitions() {
    let scratch = Scratch::new(2);
    let renderer = verified_renderer(&scratch);
    for (idx, transition) in [
        Transition::None,
        Transition::Crossfade,
        Transition::FadeBlack,
        Transition::SlideLeft,
    ]
    .into_iter()
    .enumerate()
    {
        let mut spec = plan(120 + idx as u64, Preset::Landscape1080p, &scratch.assets);
        spec.photo_duration_ms = 1500;
        spec.transition = transition;
        spec.transition_duration_ms = 400;
        spec.opening_slide = Some(TitleSlide {
            title: "2026年 思い出ムービー".into(),
            subtitle: "テストスライド".into(),
            duration_ms: 2000,
            theme: SlideTheme::Warm,
        });
        spec.ending_slide = Some(TitleSlide {
            title: "Thank you!".into(),
            subtitle: "".into(),
            duration_ms: 2000,
            theme: SlideTheme::Forest,
        });
        spec.slots[0].caption = Some("はじめての海！".into());
        spec.slots[0].capture_label = Some("2026/07/19".into());
        spec.slots[1].capture_label = Some("2026/07/20".into());
        spec.slots[1].chapter = Some(TitleSlide {
            title: "2日目".into(),
            subtitle: "7月20日（月）".into(),
            duration_ms: 1000,
            theme: SlideTheme::Dark,
        });

        // 2.0s + 1.5s + chapter 1.0s + 1.5s + 2.0s = 8.0s = 240 frames.
        let output = scratch.output.join(format!("edited-{idx}.mp4"));
        let result = renderer
            .render(
                spec,
                &output,
                &scratch.protected(),
                Duration::from_secs(90),
                &Control::default(),
                |key| scratch.resolve(key),
            )
            .unwrap_or_else(|e| panic!("transition {transition:?} failed: {e}"));
        assert_eq!(result.frame_count, 240);
        assert_eq!(result.duration_seconds, 8);
        assert!(output.exists());
    }
    scratch.assert_unchanged();
}

#[test]
fn quality_presets_keep_standard_output_and_scale_light_to_720p() {
    assert_eq!(
        encoder::video_filter(Preset::Landscape1080p, Quality::Standard),
        "scale=out_color_matrix=bt709,format=nv12,fps=30"
    );
    assert_eq!(
        encoder::video_filter(Preset::Portrait1080p, Quality::High),
        "scale=out_color_matrix=bt709,format=nv12,fps=30"
    );
    assert_eq!(
        encoder::video_filter(Preset::Portrait1080p, Quality::Light),
        "scale=w=720:h=1280:flags=lanczos:out_color_matrix=bt709,format=nv12,fps=30"
    );
    assert_eq!(
        Quality::Light.output_dimensions(Preset::Landscape1080p),
        (1280, 720)
    );
    assert_eq!(
        Quality::Light.output_dimensions(Preset::Square1080p),
        (720, 720)
    );
    assert_eq!(Quality::High.video_bitrate(), "12M");
    // Earlier manifests (Standard, no beat sync) serialize exactly as before.
    let standard = serde_json::to_value(plan(7, Preset::Square1080p, &[vec![1]])).unwrap();
    assert!(standard.get("quality").is_none() && standard.get("beat_sync").is_none());
}

#[test]
fn beat_sync_needs_music_and_streams_frame_exact_cuts() {
    let mut spec = plan(8, Preset::Landscape1080p, &[vec![1], vec![2]]);
    spec.beat_sync = true;
    assert!(matches!(spec.validate(), Err(Error::InvalidManifest)));
    spec.soundtrack = Some(Soundtrack {
        byte_length: 10,
        sha256: [3; 32],
        format: SoundtrackFormat::Wav,
    });
    assert!(spec.validate().is_ok());
    assert!(spec.needs_streaming());
    let encoded = serde_json::to_value(&spec).unwrap();
    assert_eq!(encoded["beat_sync"], true);
}

#[test]
fn beat_sync_keeps_chapter_slides_in_place() {
    let mut spec = plan(
        9,
        Preset::Landscape1080p,
        &[vec![1], vec![2], vec![3], vec![4]],
    );
    spec.photo_duration_ms = 2000;
    spec.slots[2].chapter = Some(TitleSlide {
        title: "2日目".into(),
        subtitle: String::new(),
        duration_ms: 1000,
        theme: SlideTheme::Dark,
    });
    // Photos run 0-60-120, the chapter 120-150, then 150-210-270.
    // Beats near every cut, including the chapter's edges.
    let beats = [55.0, 118.0, 152.0, 205.0];
    let aligned = align_to_beats(&spec, &beats);
    assert_eq!(aligned.lengths, vec![55, 65, 55, 65]);
    // Each run keeps its length, so the chapter stays at 120-150.
    assert_eq!(aligned.lengths[0] + aligned.lengths[1], 120);
    assert_eq!(aligned.lengths[2] + aligned.lengths[3], 120);
    assert_eq!(aligned.on_beat, 2);
}

#[test]
fn portrait_pairing_and_per_slot_durations_compute_exact_frames() {
    let mut spec = plan(
        10,
        Preset::Landscape1080p,
        &[vec![1], vec![2], vec![3], vec![4]],
    );
    spec.pair_portrait_photos = true;
    spec.photo_duration_ms = 2000;
    // Slots 0 and 1 are consecutive portrait photos on the same day -> paired!
    spec.slots[0].is_portrait = true;
    spec.slots[0].capture_label = Some("2026/08/01".into());
    spec.slots[0].duration_ms = Some(1500);
    spec.slots[1].is_portrait = true;
    spec.slots[1].capture_label = Some("2026/08/01".into());
    spec.slots[1].duration_ms = Some(2500);
    // Slot 2 is portrait on the same day, slot 3 has a chapter break -> NOT paired!
    spec.slots[2].is_portrait = true;
    spec.slots[2].capture_label = Some("2026/08/01".into());
    spec.slots[3].is_portrait = true;
    spec.slots[3].capture_label = Some("2026/08/01".into());
    spec.slots[3].chapter = Some(TitleSlide {
        title: "次へ".into(),
        subtitle: String::new(),
        duration_ms: 1000,
        theme: SlideTheme::PhotoBlur,
    });

    assert!(spec.validate().is_ok());
    let units = spec.visual_units();
    assert_eq!(units.len(), 3);
    assert_eq!(units[0].paired, Some(1));
    assert_eq!(units[0].duration_ms, 4000); // 1500 + 2500
    assert_eq!(units[1].paired, None);
    assert_eq!(units[1].duration_ms, 2000);
    assert_eq!(units[2].paired, None);
    // Total frames: 4000ms (120) + 2000ms (60) + chapter 1000ms (30) + 2000ms (60) = 270
    assert_eq!(spec.total_frames(), 270);

    // Invalid per-slot duration and focus are rejected.
    let mut bad = spec.clone();
    bad.slots[0].duration_ms = Some(300);
    assert_eq!(bad.validate(), Err(Error::InvalidManifest));
    let mut bad_focus = spec.clone();
    bad_focus.slots[0].focus = Some((1001, 500));
    assert_eq!(bad_focus.validate(), Err(Error::InvalidManifest));
    let mut bad_xfade = spec.clone();
    bad_xfade.soundtrack_options.crossfade_ms = 6_000;
    assert_eq!(bad_xfade.validate(), Err(Error::InvalidManifest));
}

#[test]
fn photo_blur_title_slide_renders_with_backdrop() {
    let slide = TitleSlide {
        title: "思い出の旅".into(),
        subtitle: "2026年夏".into(),
        duration_ms: 2000,
        theme: SlideTheme::PhotoBlur,
    };
    let mut backdrop = vec![0u8; 320 * 180 * 3];
    for (idx, chunk) in backdrop.chunks_exact_mut(3).enumerate() {
        chunk[0] = ((idx * 3) % 200 + 40) as u8;
        chunk[1] = ((idx * 5) % 180 + 50) as u8;
        chunk[2] = ((idx * 7) % 160 + 60) as u8;
    }
    let with_photo =
        text::render_title_slide_with_backdrop(&slide, (320, 180), Some(&backdrop)).unwrap();
    let fallback_dark = text::render_title_slide_with_backdrop(&slide, (320, 180), None).unwrap();
    assert_eq!(with_photo.len(), 320 * 180 * 3);
    assert_ne!(with_photo, fallback_dark);
}

#[test]
fn export_selected_files_copies_verified_bytes_read_only_and_avoids_overwrites() {
    let scratch = Scratch::new(2);
    let key_for = |i: usize| AssetKey {
        media_id: i as i64,
        revision_id: 31,
    };
    let items: Vec<SelectedFileExport> = scratch
        .assets
        .iter()
        .enumerate()
        .map(|(i, bytes)| SelectedFileExport {
            position: i as u32,
            byte_length: bytes.len() as u64,
            sha256: Sha256::digest(bytes).into(),
            capture_date: if i == 0 { Some((2026, 7, 19)) } else { None },
            location: scratch.resolve(key_for(i)).unwrap(),
        })
        .collect();

    // Protected source folder is rejected before touching anything.
    assert_eq!(
        export_selected_files(&scratch.work, &scratch.source, &scratch.protected(), &items),
        Err(Error::UnsafePath)
    );

    let copied =
        export_selected_files(&scratch.work, &scratch.output, &scratch.protected(), &items)
            .expect("first batch copy");
    assert_eq!(copied, 2);

    let mut names: Vec<String> = fs::read_dir(&scratch.output)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names.len(), 2);
    assert!(names[0].starts_with("001_20260719_"));
    assert!(names[1].starts_with("002_"));
    assert_eq!(
        fs::read(scratch.output.join(&names[0])).unwrap(),
        scratch.assets[0]
    );
    assert_eq!(
        fs::read(scratch.output.join(&names[1])).unwrap(),
        scratch.assets[1]
    );

    // Repeating into the same folder numbers collisions rather than overwriting.
    let copied_again =
        export_selected_files(&scratch.work, &scratch.output, &scratch.protected(), &items)
            .expect("second batch copy without overwrite");
    assert_eq!(copied_again, 2);
    let total_files = fs::read_dir(&scratch.output).unwrap().count();
    assert_eq!(total_files, 4);

    // Tampered SHA-256 expectation is rejected without publishing.
    let mut bad = vec![SelectedFileExport {
        position: 0,
        byte_length: scratch.assets[0].len() as u64,
        sha256: [0xAB; 32],
        capture_date: None,
        location: scratch.resolve(key_for(0)).unwrap(),
    }];
    assert_eq!(
        export_selected_files(&scratch.work, &scratch.output, &scratch.protected(), &bad),
        Err(Error::SourceChanged { position: 0 })
    );
    bad.clear();
    assert_eq!(
        export_selected_files(&scratch.work, &scratch.output, &scratch.protected(), &bad),
        Err(Error::InvalidManifest)
    );
    scratch.assert_unchanged();
}

#[test]
fn export_cover_image_renders_jpeg_and_png_for_all_modes_without_overwriting() {
    let scratch = Scratch::new(1);
    let bytes = &scratch.assets[0];
    let key = AssetKey {
        media_id: 0,
        revision_id: 31,
    };
    let sha256: [u8; 32] = Sha256::digest(bytes).into();
    let make_photo = || CoverPhoto {
        location: scratch.resolve(key).unwrap(),
        byte_length: bytes.len() as u64,
        sha256,
        focus: Some((500, 400)),
    };

    // 1. Opening slide with PhotoBlur backdrop exported as JPEG.
    let op_jpg = scratch.output.join("opening.jpg");
    let res = export_cover_image(
        &scratch.work,
        &op_jpg,
        &scratch.protected(),
        Preset::Landscape1080p,
        PhotoFit::BlurredBackground,
        CoverSpec::OpeningSlide {
            slide: TitleSlide {
                title: "2026年 夏の思い出".into(),
                subtitle: "家族で行った海".into(),
                duration_ms: 3000,
                theme: SlideTheme::PhotoBlur,
            },
            backdrop: Some(make_photo()),
        },
    )
    .expect("opening slide jpg");
    assert_eq!(res.width, 1920);
    assert_eq!(res.height, 1080);
    assert_eq!(res.format, CoverFormat::Jpeg);
    let jpg_bytes = fs::read(&op_jpg).unwrap();
    assert!(jpg_bytes.starts_with(&[0xFF, 0xD8]) && jpg_bytes.len() as u64 == res.bytes);

    // Existing file is never overwritten.
    assert_eq!(
        export_cover_image(
            &scratch.work,
            &op_jpg,
            &scratch.protected(),
            Preset::Landscape1080p,
            PhotoFit::Letterbox,
            CoverSpec::PhotoOnly {
                photo: make_photo(),
            },
        ),
        Err(Error::OutputExists)
    );

    // 2. Photo with cover title exported as PNG in 9:16 portrait.
    let photo_png = scratch.output.join("cover_portrait.png");
    let png_res = export_cover_image(
        &scratch.work,
        &photo_png,
        &scratch.protected(),
        Preset::Portrait1080p,
        PhotoFit::Fill,
        CoverSpec::PhotoWithTitle {
            photo: make_photo(),
            title: "夏の記録".into(),
            subtitle: "2026/07/19".into(),
        },
    )
    .expect("photo cover png");
    assert_eq!((png_res.width, png_res.height), (1080, 1920));
    assert_eq!(png_res.format, CoverFormat::Png);
    let png_bytes = fs::read(&photo_png).unwrap();
    assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

    // Protected root and unsupported extension are rejected.
    assert_eq!(
        export_cover_image(
            &scratch.work,
            &scratch.source.join("bad.jpg"),
            &scratch.protected(),
            Preset::Square1080p,
            PhotoFit::Letterbox,
            CoverSpec::PhotoOnly {
                photo: make_photo(),
            },
        ),
        Err(Error::UnsafePath)
    );
    assert_eq!(
        export_cover_image(
            &scratch.work,
            &scratch.output.join("bad.bmp"),
            &scratch.protected(),
            Preset::Square1080p,
            PhotoFit::Letterbox,
            CoverSpec::PhotoOnly {
                photo: make_photo(),
            },
        ),
        Err(Error::UnsafePath)
    );
    scratch.assert_unchanged();
}

#[test]
#[ignore = "requires the Windows BGM suite explicitly supplied by the operator"]
fn enhanced_streaming_render_with_pairing_photoblur_focus_and_crossfade() {
    let scratch = Scratch::new(3);
    let renderer = verified_renderer(&scratch);
    assert!(
        renderer.encoder.supports_soundtrack(),
        "supply the BGM suite"
    );
    let wav_a = scratch.source.join("track_a.wav");
    let wav_b = scratch.source.join("track_b.wav");
    let wav_bytes = synthetic_wav(44_100, 1, 30);
    fs::write(&wav_a, &wav_bytes).unwrap();
    fs::write(&wav_b, &wav_bytes).unwrap();
    let track_a = Soundtrack::inspect(&wav_a).unwrap();
    let track_b = Soundtrack::inspect(&wav_b).unwrap();

    // Waveform preview works offline via the verified BGM suite.
    let waveform = renderer
        .soundtrack_waveform(
            &[wav_a.as_path(), wav_b.as_path()],
            &[track_a.clone(), track_b.clone()],
            16,
            Duration::from_secs(30),
            &Control::default(),
        )
        .expect("waveform extraction");
    assert_eq!(waveform.peaks.len(), 16);
    assert!(waveform.duration_ms >= 5_500);
    assert!(waveform.peaks.iter().any(|&p| p > 0));

    let mut spec = plan(701, Preset::Landscape1080p, &scratch.assets);
    spec.photo_fit = PhotoFit::Fill;
    spec.pair_portrait_photos = true;
    spec.opening_slide = Some(TitleSlide {
        title: "旅のアルバム".into(),
        subtitle: "2026年".into(),
        duration_ms: 1000,
        theme: SlideTheme::PhotoBlur,
    });
    spec.slots[0].is_portrait = true;
    spec.slots[0].duration_ms = Some(1500);
    spec.slots[0].focus = Some((500, 250));
    spec.slots[1].is_portrait = true;
    spec.slots[1].duration_ms = Some(1500);
    spec.slots[2].duration_ms = Some(2000);
    spec.soundtrack = Some(track_a);
    spec.extra_soundtracks = vec![track_b];
    spec.soundtrack_options = SoundtrackOptions {
        start_ms: 0,
        volume_percent: 100,
        loop_music: true,
        crossfade_ms: 1000,
    };

    let output = scratch.output.join("enhanced.mp4");
    let result = renderer
        .render_with_soundtrack(
            spec,
            &output,
            &[wav_a.as_path(), wav_b.as_path()],
            &scratch.protected(),
            Duration::from_secs(90),
            &Control::default(),
            |key| scratch.resolve(key),
        )
        .expect("enhanced render");
    // Opening 1s (30) + paired slots 0+1 3s (90) + slot 2 2s (60) = 180 frames = 6s
    assert_eq!(result.frame_count, 180);
    assert_eq!(result.duration_seconds, 6);
    assert!(output.exists());
    scratch.assert_unchanged();
}
