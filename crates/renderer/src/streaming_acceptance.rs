//! Inspect the published video frames and soundtrack with the extended suite.
use super::*;
use serde_json::Value;

const SIDE: usize = 160;
const RGB_FRAME: usize = SIDE * SIDE * 3;

fn media_tool(
    encoder: &VerifiedEncoder,
    exe: &str,
    directory: &Path,
    args: &[&str],
    stdout_limit: usize,
) -> Vec<u8> {
    let cancel = AtomicBool::new(false);
    let runner = winjob::Runner {
        cancel: &cancel,
        deadline: Instant::now() + Duration::from_secs(60),
    };
    runner
        .run(
            &encoder.directory().join(exe),
            directory,
            args,
            Phase::Decode,
            stdout_limit,
            || {},
        )
        .unwrap_or_else(|error| panic!("{exe} {args:?}: {error}"))
}

fn probe(encoder: &VerifiedEncoder, directory: &Path, file: &str) -> Vec<Value> {
    let json = media_tool(
        encoder,
        "ffprobe.exe",
        directory,
        &[
            "-v",
            "error",
            "-count_frames",
            "-show_entries",
            "stream=codec_name,codec_type,width,height,avg_frame_rate,nb_read_frames,duration",
            "-of",
            "json",
            file,
        ],
        4096,
    );
    serde_json::from_slice::<Value>(&json).unwrap()["streams"]
        .as_array()
        .unwrap()
        .clone()
}

/// Export exactly one second and decode every published frame at a small size for pixel assertions.
fn render_and_decode(
    renderer: &Renderer,
    scratch: &Scratch,
    source_name: &str,
    kind: SlotKind,
    motion: Motion,
) -> Vec<u8> {
    let source = scratch.source.join(source_name);
    let bytes = fs::read(&source).unwrap();
    let mut spec = plan(200, Preset::Square1080p, std::slice::from_ref(&bytes));
    spec.slots[0].kind = kind;
    spec.motion = motion;
    let result = renderer
        .render(
            spec,
            &scratch.output.join("movie.mp4"),
            &scratch.protected(),
            Duration::from_secs(120),
            &Control::default(),
            |_| {
                Some(SourceLocation {
                    approved_root: scratch.source.clone(),
                    relative_file: source_name.into(),
                    identity: None,
                })
            },
        )
        .unwrap();
    assert_eq!((result.frame_count, result.duration_seconds), (30, 1));
    assert_eq!(fs::read(source).unwrap(), bytes);
    let streams = probe(&renderer.encoder, &scratch.output, "movie.mp4");
    assert_eq!(
        streams.len(),
        1,
        "the exported movie should contain only video"
    );
    let video = &streams[0];
    assert_eq!(video["codec_name"], "h264");
    assert_eq!(video["width"], 1080);
    assert_eq!(video["height"], 1080);
    assert_eq!(video["avg_frame_rate"], "30/1");
    assert_eq!(video["nb_read_frames"], "30");
    assert_eq!(
        video["duration"].as_str().unwrap().parse::<f64>().unwrap(),
        1.0
    );
    let rgb = media_tool(
        &renderer.encoder,
        "ffmpeg.exe",
        &scratch.output,
        &[
            "-v",
            "error",
            "-nostdin",
            "-i",
            "movie.mp4",
            "-map",
            "0:v:0",
            "-vf",
            "scale=160:160,format=rgb24",
            "-c:v",
            "rawvideo",
            "-f",
            "rawvideo",
            "pipe:1",
        ],
        RGB_FRAME * 30,
    );
    assert_eq!(rgb.len(), RGB_FRAME * 30);
    rgb
}

#[test]
#[ignore = "requires the verified Windows extended FFmpeg suite"]
fn cuts_the_middle_of_an_imported_video_and_discards_its_audio() {
    let scratch = Scratch::new(0);
    let renderer = verified_renderer(&scratch);
    // The first and last half-seconds are red. The central one-second cut is green then blue.
    let mut frames = File::create(scratch.source.join("colors.rgb")).unwrap();
    for color in [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 0, 0]] {
        let solid = color.repeat(SIDE * SIDE);
        for _ in 0..15 {
            frames.write_all(&solid).unwrap();
        }
    }
    drop(frames);
    fs::write(
        scratch.source.join("tone.wav"),
        synthetic_wav(48_000, 2, 20),
    )
    .unwrap();
    media_tool(
        &renderer.encoder,
        "ffmpeg.exe",
        &scratch.source,
        &[
            "-v",
            "error",
            "-nostdin",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb24",
            "-video_size",
            "160x160",
            "-framerate",
            "30",
            "-i",
            "colors.rgb",
            "-i",
            "tone.wav",
            "-vf",
            "format=nv12",
            "-c:v",
            "h264_mf",
            "-hw_encoding",
            "0",
            "-c:a",
            "aac_mf",
            "clip.mp4",
        ],
        0,
    );
    let input = probe(&renderer.encoder, &scratch.source, "clip.mp4");
    assert!(input.iter().any(|stream| stream["codec_type"] == "audio"));
    let clip = scratch.source.join("clip.mp4");
    let hash = Sha256::digest(fs::read(&clip).unwrap()).into();
    let budget = WorkerBudget::default();
    let analysis = looment_images::analyze_video(&clip, hash, &budget).unwrap();
    assert_eq!(analysis.format, looment_images::Format::Video);
    assert_eq!(analysis.oriented_dimensions, (160, 160));

    let rgb = render_and_decode(
        &renderer,
        &scratch,
        "clip.mp4",
        SlotKind::Video,
        Motion::None,
    );
    for (index, frame) in rgb.chunks_exact(RGB_FRAME).enumerate() {
        let center = ((SIDE / 2) * SIDE + SIDE / 2) * 3;
        let [r, g, b] = frame[center..center + 3] else {
            unreachable!()
        };
        // Sample away from the seek and colour boundaries.
        if (1..14).contains(&index) {
            assert!(g > 180 && r < 60 && b < 60, "frame {index}: {r},{g},{b}");
        } else if (16..29).contains(&index) {
            assert!(b > 180 && r < 60 && g < 60, "frame {index}: {r},{g},{b}");
        }
    }
}

#[test]
#[ignore = "requires the verified Windows extended FFmpeg suite"]
fn zooms_and_pans_a_patterned_photo_in_the_published_movie() {
    let scratch = Scratch::new(0);
    let renderer = verified_renderer(&scratch);
    // A white vertical bar covers the middle half of a black square.
    image::RgbImage::from_fn(SIDE as u32, SIDE as u32, |x, _| {
        image::Rgb([if (40..120).contains(&x) { 255 } else { 0 }; 3])
    })
    .save(scratch.source.join("bar.png"))
    .unwrap();
    let rgb = render_and_decode(
        &renderer,
        &scratch,
        "bar.png",
        SlotKind::Photo,
        Motion::KenBurns,
    );
    let edges = |index: usize| {
        let row = index * RGB_FRAME + SIDE / 2 * SIDE * 3;
        let mut pixels = rgb[row..row + SIDE * 3].chunks_exact(3);
        let left = pixels.clone().position(|pixel| pixel[0] > 180).unwrap();
        let right = pixels.rposition(|pixel| pixel[0] > 180).unwrap();
        (left, right - left + 1)
    };
    let (first_left, first_width) = edges(0);
    let (middle_left, middle_width) = edges(15);
    let (last_left, last_width) = edges(29);
    assert!((38..=42).contains(&first_left) && (78..=82).contains(&first_width));
    assert!(first_left > middle_left && middle_left > last_left);
    assert!(first_width < middle_width && middle_width < last_width);
    assert!(
        2 * last_left + last_width + 4 < 2 * first_left + first_width,
        "bar centre should move left"
    );
    assert!(
        last_width >= first_width + 6,
        "bar width {first_width} -> {last_width}"
    );
}

#[test]
#[ignore = "requires the verified Windows extended FFmpeg suite"]
fn repeats_joined_music_from_the_trimmed_start_in_the_published_audio() {
    let scratch = Scratch::new(2);
    let renderer = verified_renderer(&scratch);
    // Match the preview acceptance timeline: three tracks of 3, 4.5 and 2.5 seconds.
    let paths = ["a.wav", "b.wav", "c.wav"].map(|name| scratch.source.join(name));
    fs::write(&paths[0], synthetic_tones(48_000, 2, 30, |_| 220.0)).unwrap();
    fs::write(
        &paths[1],
        synthetic_tones(
            48_000,
            2,
            45,
            |frame| {
                if frame < 48_000 { 330.0 } else { 550.0 }
            },
        ),
    )
    .unwrap();
    fs::write(&paths[2], synthetic_tones(48_000, 2, 25, |_| 770.0)).unwrap();
    let mut spec = plan(201, Preset::Square1080p, &scratch.assets);
    spec.photo_duration_ms = 7000;
    spec.soundtrack = Some(Soundtrack::inspect(&paths[0]).unwrap());
    spec.extra_soundtracks = paths[1..]
        .iter()
        .map(|p| Soundtrack::inspect(p).unwrap())
        .collect();
    spec.soundtrack_options = SoundtrackOptions {
        start_ms: 4000,
        loop_music: true,
        ..Default::default()
    };
    let result = renderer
        .render_with_soundtrack(
            spec,
            &scratch.output.join("repeat.mp4"),
            &paths.each_ref().map(|p| p.as_path()),
            &scratch.protected(),
            Duration::from_secs(120),
            &Control::default(),
            |key| scratch.resolve(key),
        )
        .unwrap();
    assert_eq!(result.duration_seconds, 14);
    let pcm = media_tool(
        &renderer.encoder,
        "ffmpeg.exe",
        &scratch.output,
        &[
            "-v",
            "error",
            "-nostdin",
            "-i",
            "repeat.mp4",
            "-map",
            "0:a:0",
            "-c:a",
            "pcm_s16le",
            "-f",
            "s16le",
            "pipe:1",
        ],
        15 * 48_000 * 4,
    );
    // Sample 100 ms of the left channel on both sides of each track change and loop.
    // Keep clear of the AAC encoder's <100 ms priming/padding allowance.
    for (start_ms, hz) in [
        (200, 550),
        (3300, 550),
        (3700, 770),
        (5800, 770),
        (6200, 550),
        (9700, 770),
        (11800, 770),
        (12200, 550),
    ] {
        let offset = start_ms * 48 * 4;
        let samples: Vec<_> = pcm[offset..offset + 4800 * 4]
            .chunks_exact(4)
            .map(|stereo| i16::from_le_bytes([stereo[0], stereo[1]]))
            .collect();
        let measured = 10
            * samples
                .windows(2)
                .filter(|pair| pair[0] <= 0 && pair[1] > 0)
                .count();
        assert!(
            measured.abs_diff(hz) <= 20,
            "at {start_ms} ms expected {hz} Hz, decoded {measured} Hz"
        );
    }
}

#[test]
#[ignore = "requires the verified Windows extended FFmpeg suite"]
fn shows_a_chapter_slide_before_a_moving_photo() {
    let scratch = Scratch::new(0);
    let renderer = verified_renderer(&scratch);
    // A white vertical bar covers the middle half of a black square.
    image::RgbImage::from_fn(SIDE as u32, SIDE as u32, |x, _| {
        image::Rgb([if (40..120).contains(&x) { 255 } else { 0 }; 3])
    })
    .save(scratch.source.join("bar.png"))
    .unwrap();
    let bytes = fs::read(scratch.source.join("bar.png")).unwrap();
    let mut spec = plan(201, Preset::Square1080p, std::slice::from_ref(&bytes));
    spec.motion = Motion::KenBurns;
    spec.slots[0].chapter = Some(TitleSlide {
        title: "2日目".into(),
        subtitle: String::new(),
        duration_ms: 1000,
        theme: SlideTheme::Dark,
    });
    let result = renderer
        .render(
            spec,
            &scratch.output.join("chapter.mp4"),
            &scratch.protected(),
            Duration::from_secs(120),
            &Control::default(),
            |_| {
                Some(SourceLocation {
                    approved_root: scratch.source.clone(),
                    relative_file: "bar.png".into(),
                    identity: None,
                })
            },
        )
        .unwrap();
    assert_eq!((result.frame_count, result.duration_seconds), (60, 2));
    let rgb = media_tool(
        &renderer.encoder,
        "ffmpeg.exe",
        &scratch.output,
        &[
            "-v",
            "error",
            "-nostdin",
            "-i",
            "chapter.mp4",
            "-map",
            "0:v:0",
            "-vf",
            "scale=160:160,format=rgb24",
            "-c:v",
            "rawvideo",
            "-f",
            "rawvideo",
            "pipe:1",
        ],
        RGB_FRAME * 60,
    );
    assert_eq!(rgb.len(), RGB_FRAME * 60);
    // Top row, inside the bar: dark on the chapter slide, white on the photo.
    let pixel = |frame: usize| rgb[frame * RGB_FRAME + 4 * SIDE * 3 + SIDE / 2 * 3];
    assert!(pixel(10) < 100, "chapter frame was {}", pixel(10));
    assert!(pixel(45) > 180, "photo frame was {}", pixel(45));
}
