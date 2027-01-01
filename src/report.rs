//! Turning a MediaInfo report into the flat label/value rows the UI shows.
//!
//! The row order here is the display order, top to bottom: file and
//! container facts, then the video and audio tracks, then subtitles and
//! chapters.
//!
//! Which of those sections appear depends on what the file turned out to
//! be -- see [`Media`]. Reporting an absence is only worth a row where
//! the thing could plausibly have been there: "No audio stream" says
//! something about a movie, and nothing at all about a GIF.

use std::path::Path;

use slint::SharedString;

use crate::InfoRow;
use crate::mediainfo::{Chapter, Report, Track, TrackKind};

/// What the file turned out to be, which is what decides the sections
/// worth showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Media {
    /// Moving video, with or without a sound track: the full report.
    Movie,
    /// Sound only. Any picture in it is cover art, not a video track.
    Audio,
    /// A picture format -- a still image, or a silent animation like a
    /// GIF. It has frames and nothing else. `animated` separates the two:
    /// a run of frames has a duration and a rate, a single still doesn't.
    Image { animated: bool },
}

impl Media {
    fn of(report: &Report) -> Self {
        if report.still_image().is_some() {
            return Self::Image { animated: false };
        }
        // Animated pictures count as video tracks, even a GIF of one frame.
        let picture_format = matches!(
            report.general().and_then(Track::format),
            Some("GIF" | "WebP" | "PNG" | "APNG")
        );
        match report.first_of(TrackKind::Video) {
            Some(video) if picture_format => Self::Image {
                animated: animated_frame_count(video).is_some(),
            },
            Some(_) => Self::Movie,
            // No moving picture and not a picture file: whatever sound
            // track got this far is the whole story.
            None => Self::Audio,
        }
    }

    fn is_image(self) -> bool {
        matches!(self, Self::Image { .. })
    }

    /// A single frame, so anything measured over time -- duration, frame
    /// rate, bitrate -- is either absent or invented.
    fn is_still_image(self) -> bool {
        self == Self::Image { animated: false }
    }
}

/// Builds the rows shown for `path`, whose analysis produced `report`.
pub fn rows(path: &Path, report: &Report) -> Vec<InfoRow> {
    let mut rows = Rows::default();
    let media = Media::of(report);

    if let Ok(metadata) = std::fs::metadata(path) {
        rows.push("File size", human_size(metadata.len()));
    }

    if let Some(general) = report.general() {
        rows.push_some("Container", general.format());
        // A single still has no duration to speak of, though a GIF of one
        // frame claims to have one, along with a bitrate derived from it.
        if !media.is_still_image() {
            rows.push_some("Duration", general.duration_secs().map(human_duration));
            rows.push_some("Overall bitrate", general.bitrate_bps().map(human_bitrate));
        }
    }

    picture_rows(&mut rows, report, media);
    audio_rows(&mut rows, report, media);
    subtitle_rows(&mut rows, report, media);
    chapter_rows(&mut rows, report);

    rows.into_vec()
}

/// The same rows flattened to `label: value` lines, for the raw-text view
/// and the Copy All button.
pub fn as_text(rows: &[InfoRow]) -> String {
    rows.iter()
        .map(|row| format!("{}: {}", row.label, row.value))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A growing list of rows. `push_some` keeps the callers below to one line
/// per row, since most values are optional and are simply left out when
/// MediaInfo didn't report them.
#[derive(Default)]
struct Rows(Vec<InfoRow>);

impl Rows {
    fn push(&mut self, label: impl Into<SharedString>, value: impl Into<SharedString>) {
        self.0.push(InfoRow {
            label: label.into(),
            value: value.into(),
        });
    }

    fn push_some(&mut self, label: &str, value: Option<impl Into<SharedString>>) {
        if let Some(value) = value {
            self.push(label, value);
        }
    }

    fn into_vec(self) -> Vec<InfoRow> {
        self.0
    }
}

/// The moving-picture section. For an audio file this is skipped
/// entirely -- bar a line for its cover art, which is the one picture
/// worth mentioning there.
fn picture_rows(rows: &mut Rows, report: &Report, media: Media) {
    if media == Media::Audio {
        if let Some(cover) = report.cover_art() {
            rows.push_some("Cover art", describe_cover_art(cover));
        }
        return;
    }

    let Some(picture) = report
        .first_of(TrackKind::Video)
        .or_else(|| report.still_image())
    else {
        // Only a movie can be missing its video: a picture file that got
        // this far has frames by definition.
        rows.push("Video", "No video stream found");
        return;
    };

    // A still image has no video track to speak of, so its frames are
    // labelled for what they are.
    let codec_label = if media.is_image() {
        "Image format"
    } else {
        "Video codec"
    };
    rows.push_some(codec_label, picture.codec());
    rows.push_some("Profile", picture.profile());
    rows.push_some("Resolution", picture.resolution());
    rows.push_some("Aspect ratio", picture.aspect_ratio());
    if media.is_image() {
        rows.push_some(
            "Frames",
            animated_frame_count(picture).map(|n| n.to_string()),
        );
    }
    // A GIF of one frame still claims a frame rate, so it is only worth
    // showing once there is something to animate.
    if !media.is_still_image() {
        rows.push_some(
            "Frame rate",
            picture.frame_rate().map(|fps| format!("{fps:.2} fps")),
        );
    }
    rows.push_some("Pixel format", picture.pixel_format());
    rows.push_some("Bit depth", picture.bit_depth().map(human_bit_depth));
    rows.push_some("Color", picture.color());
    rows.push_some("HDR", picture.hdr());
    rows.push_some("Mastering display", picture.mastering_display());
    rows.push_some("Peak brightness", picture.peak_brightness());
    rows.push_some("Video bitrate", picture.bitrate_bps().map(human_bitrate));
}

/// The frame count of a picture that actually moves, or `None` for a
/// single still.
fn animated_frame_count(picture: &Track) -> Option<u64> {
    picture.frame_count().filter(|&frames| frames > 1)
}

/// e.g. `600 x 600 (JPEG)`, for the picture embedded in an audio file.
fn describe_cover_art(cover: &Track) -> Option<String> {
    match (cover.resolution(), cover.codec()) {
        (Some(resolution), Some(codec)) => Some(format!("{resolution} ({codec})")),
        (resolution, codec) => resolution.or(codec),
    }
}

/// The sound. One track gets a row for each detail; several get a row
/// each, or they would fill the window.
fn audio_rows(rows: &mut Rows, report: &Report, media: Media) {
    let tracks: Vec<&Track> = report.tracks_of(TrackKind::Audio).collect();
    match tracks[..] {
        [] => {
            // A picture format has no sound track to be missing.
            if media == Media::Movie {
                rows.push("Audio", "No audio stream found");
            }
        }
        [audio] => {
            rows.push_some("Audio codec", audio.codec());
            rows.push_some("Audio language", audio.language());
            rows.push_some("Sample rate", audio.sample_rate_hz().map(human_sample_rate));
            rows.push_some("Channels", audio.channels());
            rows.push_some("Audio bit depth", audio_bit_depth(audio));
            rows.push_some("Audio bitrate", audio.bitrate_bps().map(human_bitrate));
        }
        _ => {
            for (index, audio) in tracks.into_iter().enumerate() {
                rows.push(format!("Audio track {}", index + 1), describe_audio(audio));
            }
        }
    }
}

/// e.g. `AAC LC, Stereo, 48000 Hz, 192 kb/s (English) - Commentary`,
/// dropping whichever parts the file doesn't carry.
fn describe_audio(audio: &Track) -> String {
    let codec = audio.codec().unwrap_or("Unknown format".into());
    let details = [
        Some(codec),
        audio.channels(),
        audio.sample_rate_hz().map(human_sample_rate),
        audio_bit_depth(audio),
        audio.bitrate_bps().map(human_bitrate),
    ];
    let details: Vec<String> = details.into_iter().flatten().collect();
    with_language_and_title(details.join(", "), audio)
}

fn audio_bit_depth(audio: &Track) -> Option<String> {
    audio
        .bit_depth()
        .filter(|_| audio.is_lossless_audio())
        .map(human_bit_depth)
}

/// Adds what tells `track` apart from others of its kind.
fn with_language_and_title(mut description: String, track: &Track) -> String {
    if let Some(language) = track.language() {
        description.push_str(&format!(" ({language})"));
    }
    if let Some(title) = track.title() {
        description.push_str(&format!(" - {title}"));
    }
    description
}

fn subtitle_rows(rows: &mut Rows, report: &Report, media: Media) {
    let subtitles: Vec<&Track> = report.tracks_of(TrackKind::Text).collect();
    if subtitles.is_empty() {
        // Worth saying for a movie, where subtitles might have been
        // expected. An audio file or a GIF can't carry them at all.
        if media == Media::Movie {
            rows.push("Subtitles", "None");
        }
        return;
    }

    for (index, subtitle) in subtitles.iter().enumerate() {
        rows.push(
            format!("Subtitle track {}", index + 1),
            describe_subtitle(subtitle),
        );
    }
}

/// e.g. `SubRip (English) - Forced`, dropping whichever parts the file
/// doesn't carry.
fn describe_subtitle(subtitle: &Track) -> String {
    let codec = subtitle.codec().unwrap_or("Unknown format".into());
    with_language_and_title(codec, subtitle)
}

fn chapter_rows(rows: &mut Rows, report: &Report) {
    let chapters = report.chapters();
    if chapters.is_empty() {
        return;
    }

    rows.push("Chapters", chapters.len().to_string());
    for (index, chapter) in chapters.iter().enumerate() {
        let number = index + 1;
        let title = chapter
            .title
            .clone()
            .unwrap_or_else(|| format!("Chapter {number}"));
        // The leading spaces indent each chapter under the count above --
        // in the raw-text view as well as in the row list.
        rows.push(
            format!("  {number}"),
            format!("{title} ({})", chapter_range(chapter)),
        );
    }
}

fn chapter_range(chapter: &Chapter) -> String {
    let start = human_duration(chapter.start_secs);
    match chapter.end_secs {
        Some(end) => format!("{start} - {}", human_duration(end)),
        None => start,
    }
}

/// `HH:MM:SS`, dropping the hours for anything under an hour.
fn human_duration(secs: f64) -> String {
    let total = secs.round() as u64;
    let (hours, minutes, secs) = (total / 3600, (total % 3600) / 60, total % 60);
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

/// The largest binary unit that keeps the number readable, e.g. `1.44 GB`.
fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.2} {}", UNITS[unit])
}

/// MediaInfo reports bitrates in bits per second; kb/s is what people
/// reading them expect.
fn human_bitrate(bits_per_sec: f64) -> String {
    format!("{:.0} kb/s", bits_per_sec / 1000.0)
}

fn human_sample_rate(hz: f64) -> String {
    format!("{hz} Hz")
}

fn human_bit_depth(bits: f64) -> String {
    format!("{bits}-bit")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Builds a report from MediaInfo-shaped JSON, so these tests exercise
    /// the same deserialization the real thing goes through.
    fn report(tracks: serde_json::Value) -> Report {
        Report::parse(&json!({ "media": { "track": tracks } }).to_string())
            .expect("test report should deserialize")
    }

    fn labels(report: &Report) -> Vec<String> {
        let media = Media::of(report);
        let mut rows = Rows::default();
        picture_rows(&mut rows, report, media);
        audio_rows(&mut rows, report, media);
        subtitle_rows(&mut rows, report, media);
        rows.into_vec()
            .into_iter()
            .map(|row| row.label.to_string())
            .collect()
    }

    fn value_of(report: &Report, label: &str) -> Option<String> {
        let media = Media::of(report);
        let mut rows = Rows::default();
        picture_rows(&mut rows, report, media);
        audio_rows(&mut rows, report, media);
        subtitle_rows(&mut rows, report, media);
        rows.into_vec()
            .into_iter()
            .find(|row| row.label == label)
            .map(|row| row.value.to_string())
    }

    #[test]
    fn a_movie_reports_what_it_is_missing() {
        let movie = report(json!([
            { "@type": "General", "Format": "MPEG-4" },
            { "@type": "Video", "Format": "AVC" },
        ]));
        assert_eq!(Media::of(&movie), Media::Movie);
        let labels = labels(&movie);
        assert!(labels.contains(&"Audio".to_string()));
        assert!(labels.contains(&"Subtitles".to_string()));
    }

    #[test]
    fn a_gif_is_not_asked_about_sound_or_subtitles() {
        let gif = report(json!([
            { "@type": "General", "Format": "GIF" },
            { "@type": "Video", "Format": "GIF", "FrameCount": "30" },
        ]));
        assert_eq!(Media::of(&gif), Media::Image { animated: true });
        let labels = labels(&gif);
        assert!(!labels.contains(&"Audio".to_string()));
        assert!(!labels.contains(&"Subtitles".to_string()));
        // It does move, so its rate is worth reporting.
        assert!(labels.contains(&"Frames".to_string()));
    }

    #[test]
    fn a_gif_of_one_frame_is_a_still_image() {
        let still = report(json!([
            { "@type": "General", "Format": "GIF" },
            { "@type": "Video", "Format": "GIF", "FrameRate": "33.333", "FrameCount": "1" },
        ]));
        assert_eq!(Media::of(&still), Media::Image { animated: false });
        let labels = labels(&still);
        assert!(!labels.contains(&"Frame rate".to_string()));
        assert!(!labels.contains(&"Frames".to_string()));
        assert!(labels.contains(&"Image format".to_string()));
    }

    #[test]
    fn a_picture_file_is_a_still_image() {
        let still = report(json!([
            { "@type": "General", "Format": "PNG" },
            { "@type": "Image", "Format": "PNG", "Width": "320", "Height": "180" },
        ]));
        assert_eq!(Media::of(&still), Media::Image { animated: false });
        assert_eq!(value_of(&still, "Image format").as_deref(), Some("PNG"));
        assert_eq!(value_of(&still, "Resolution").as_deref(), Some("320 x 180"));
        assert_eq!(value_of(&still, "Cover art"), None);
    }

    #[test]
    fn an_audio_file_is_not_asked_about_video_or_subtitles() {
        let audio = report(json!([
            { "@type": "General", "Format": "MPEG Audio" },
            { "@type": "Audio", "Format": "MPEG Audio" },
        ]));
        assert_eq!(Media::of(&audio), Media::Audio);
        let labels = labels(&audio);
        assert!(!labels.contains(&"Video".to_string()));
        assert!(!labels.contains(&"Subtitles".to_string()));
        assert!(labels.contains(&"Audio codec".to_string()));
    }

    #[test]
    fn cover_art_is_a_picture_not_a_video_track() {
        let with_cover = report(json!([
            { "@type": "General", "Format": "MPEG Audio" },
            { "@type": "Audio", "Format": "MPEG Audio" },
            { "@type": "Image", "Format": "JPEG", "Width": "600", "Height": "600" },
        ]));
        assert_eq!(Media::of(&with_cover), Media::Audio);
        let labels = labels(&with_cover);
        assert!(!labels.contains(&"Image format".to_string()));
        assert!(!labels.contains(&"Resolution".to_string()));
        assert_eq!(
            value_of(&with_cover, "Cover art").as_deref(),
            Some("600 x 600 (JPEG)")
        );
    }

    #[test]
    fn every_audio_track_is_listed() {
        let dubbed = report(json!([
            { "@type": "General", "Format": "Matroska" },
            { "@type": "Video", "Format": "HEVC" },
            {
                "@type": "Audio", "Format": "AC-3", "Channels": "6",
                "ChannelLayout": "L R C LFE Ls Rs", "SamplingRate": "48000",
                "BitRate": "448000", "BitDepth": "32", "Compression_Mode": "Lossy",
                "Language": "en", "Language_String": "English",
            },
            {
                "@type": "Audio", "Format": "FLAC", "Channels": "2",
                "SamplingRate": "48000", "BitDepth": "24", "Compression_Mode": "Lossless",
                "Language": "uk", "Language_String": "Ukrainian", "Title": "Dub",
            },
        ]));
        assert_eq!(
            value_of(&dubbed, "Audio track 1").as_deref(),
            Some("AC-3, 5.1, 48000 Hz, 448 kb/s (English)")
        );
        assert_eq!(
            value_of(&dubbed, "Audio track 2").as_deref(),
            Some("FLAC, Stereo, 48000 Hz, 24-bit (Ukrainian) - Dub")
        );
        assert_eq!(value_of(&dubbed, "Audio codec"), None);
    }

    #[test]
    fn a_lone_audio_track_gets_a_row_for_each_detail() {
        let movie = report(json!([
            { "@type": "General", "Format": "MP4" },
            { "@type": "Video", "Format": "AVC" },
            {
                "@type": "Audio", "Format": "AAC", "SamplingRate": "44100",
                "Language": "en", "Language_String": "English",
            },
        ]));
        assert_eq!(value_of(&movie, "Audio codec").as_deref(), Some("AAC"));
        assert_eq!(
            value_of(&movie, "Audio language").as_deref(),
            Some("English")
        );
        assert_eq!(value_of(&movie, "Audio track 1"), None);
    }

    #[test]
    fn hdr_is_only_mentioned_when_there_is_any() {
        let video = |transfer: &str| {
            report(json!([
                { "@type": "General", "Format": "Matroska" },
                {
                    "@type": "Video", "Format": "HEVC", "BitDepth": "10",
                    "colour_primaries": "BT.2020", "transfer_characteristics": transfer,
                },
            ]))
        };
        let hdr = video("HLG");
        assert_eq!(value_of(&hdr, "HDR").as_deref(), Some("HLG"));
        assert_eq!(value_of(&hdr, "Color").as_deref(), Some("BT.2020, HLG"));
        assert_eq!(value_of(&hdr, "Bit depth").as_deref(), Some("10-bit"));
        assert!(!labels(&video("BT.709")).contains(&"HDR".to_string()));
    }

    #[test]
    fn subtitles_are_listed_wherever_they_actually_exist() {
        let subtitled = report(json!([
            { "@type": "General", "Format": "Matroska" },
            { "@type": "Video", "Format": "AVC" },
            {
                "@type": "Text", "Format": "UTF-8", "Title": "Forced",
                "Language": "en", "Language_String": "English",
            },
        ]));
        assert!(!labels(&subtitled).contains(&"Subtitles".to_string()));
        assert_eq!(
            value_of(&subtitled, "Subtitle track 1").as_deref(),
            Some("SubRip (English) - Forced")
        );
    }

    #[test]
    fn formats_durations() {
        assert_eq!(human_duration(0.0), "00:00");
        assert_eq!(human_duration(61.4), "01:01");
        assert_eq!(human_duration(3599.6), "01:00:00");
        assert_eq!(human_duration(7284.0), "02:01:24");
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(human_size(0), "0.00 B");
        assert_eq!(human_size(1023), "1023.00 B");
        assert_eq!(human_size(1024), "1.00 KB");
        assert_eq!(human_size(1_610_612_736), "1.50 GB");
    }

    #[test]
    fn formats_bitrates() {
        assert_eq!(human_bitrate(0.0), "0 kb/s");
        assert_eq!(human_bitrate(5_432_100.0), "5432 kb/s");
    }
}
