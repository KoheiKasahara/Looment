//! FFmpeg audio filter graphs for the soundtrack.
//!
//! The default (one track from its start, at its own volume, not looped)
//! keeps the original single-input filter so earlier exports stay identical.

pub const SAMPLE_RATE: u32 = 48_000;
pub const MIN_VOLUME_PERCENT: u16 = 10;
pub const MAX_VOLUME_PERCENT: u16 = 200;
pub const MAX_TRACKS: usize = 5;

/// How the music is cut and mixed. `start_ms` skips into the (joined) music.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioOptions {
    pub start_ms: u32,
    pub volume_percent: u16,
    pub loop_music: bool,
}

impl Default for AudioOptions {
    fn default() -> Self {
        Self {
            start_ms: 0,
            volume_percent: 100,
            loop_music: false,
        }
    }
}

impl AudioOptions {
    pub fn valid(&self) -> bool {
        self.start_ms <= 3_600_000
            && (MIN_VOLUME_PERCENT..=MAX_VOLUME_PERCENT).contains(&self.volume_percent)
    }
}

/// The filter for `tracks` inputs producing exactly `samples` stereo samples
/// with `fade` samples of fade-out. Returns whether it is a `-filter_complex`
/// graph (labelled output `[out]`) or a plain `-af` chain.
pub fn soundtrack_filter(
    tracks: usize,
    options: AudioOptions,
    samples: u32,
    fade: u32,
) -> Option<(String, bool)> {
    if tracks == 0 || tracks > MAX_TRACKS || !options.valid() || fade > samples {
        return None;
    }
    let normalize =
        format!("aresample={SAMPLE_RATE},aformat=sample_fmts=s16:channel_layouts=stereo");
    let finish = format!(
        "atrim=end_sample={samples},apad=whole_len={samples},afade=t=out:start_sample={}:nb_samples={fade}",
        samples - fade
    );
    if tracks == 1 && options == AudioOptions::default() {
        return Some((format!("{normalize},{finish}"), false));
    }
    let mut graph = String::new();
    for index in 0..tracks {
        graph.push_str(&format!("[{index}:a:0]{normalize}[t{index}];"));
    }
    if tracks > 1 {
        for index in 0..tracks {
            graph.push_str(&format!("[t{index}]"));
        }
        graph.push_str(&format!("concat=n={tracks}:v=0:a=1[joined];[joined]"));
    } else {
        graph.push_str("[t0]");
    }
    let mut steps = Vec::new();
    if options.start_ms > 0 {
        let start = u64::from(options.start_ms) * u64::from(SAMPLE_RATE) / 1000;
        steps.push(format!("atrim=start_sample={start}"));
        steps.push("asetpts=N/SR/TB".to_owned());
    }
    if options.loop_music {
        // Keeping the whole video's length is enough; a shorter input is
        // looped from what was read when it ends.
        steps.push(format!("aloop=loop=-1:size={samples}"));
    }
    if options.volume_percent != 100 {
        steps.push(format!(
            "volume={}.{:02}",
            options.volume_percent / 100,
            options.volume_percent % 100
        ));
    }
    steps.push(finish);
    graph.push_str(&steps.join(","));
    graph.push_str("[out]");
    Some((graph, true))
}

/// The receipt label for a decode, so cached PCM is reused only for the
/// same tracks and options.
pub fn processing_label(base: &str, tracks: usize, options: AudioOptions) -> String {
    if tracks == 1 && options == AudioOptions::default() {
        return base.to_owned();
    }
    format!(
        "{base}+tracks{tracks}+start{}ms+vol{}+loop{}",
        options.start_ms,
        options.volume_percent,
        u8::from(options.loop_music)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_keeps_the_original_chain() {
        let (filter, complex) =
            soundtrack_filter(1, AudioOptions::default(), 96_000, 48_000).unwrap();
        assert!(!complex);
        assert_eq!(
            filter,
            "aresample=48000,aformat=sample_fmts=s16:channel_layouts=stereo,\
             atrim=end_sample=96000,apad=whole_len=96000,\
             afade=t=out:start_sample=48000:nb_samples=48000"
        );
        assert_eq!(processing_label("base", 1, AudioOptions::default()), "base");
    }

    #[test]
    fn options_build_a_graph() {
        let options = AudioOptions {
            start_ms: 12_500,
            volume_percent: 80,
            loop_music: true,
        };
        let (filter, complex) = soundtrack_filter(2, options, 480_000, 96_000).unwrap();
        assert!(complex);
        assert!(filter.starts_with("[0:a:0]aresample=48000"));
        assert!(
            filter
                .contains("[t0][t1]concat=n=2:v=0:a=1[joined];[joined]atrim=start_sample=600000,")
        );
        assert!(filter.contains("aloop=loop=-1:size=480000,volume=0.80,atrim=end_sample=480000"));
        assert!(filter.ends_with("nb_samples=96000[out]"));
        // Every token is a single command-line argument without spaces or quotes.
        assert!(filter.bytes().all(|b| b.is_ascii_graphic() && b != b'"'));
        assert_eq!(
            processing_label("base", 2, options),
            "base+tracks2+start12500ms+vol80+loop1"
        );
    }

    #[test]
    fn rejects_out_of_range_options() {
        let loud = AudioOptions {
            volume_percent: 250,
            ..AudioOptions::default()
        };
        assert!(soundtrack_filter(1, loud, 100, 10).is_none());
        assert!(soundtrack_filter(0, AudioOptions::default(), 100, 10).is_none());
        assert!(soundtrack_filter(MAX_TRACKS + 1, AudioOptions::default(), 100, 10).is_none());
    }
}
