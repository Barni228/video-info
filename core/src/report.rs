//! Turning a MediaInfo report into what the UI shows: a one-line summary,
//! and label/value rows grouped into sections.
//!
//! The order here is the display order, top to bottom: file and container
//! facts, then the video and audio tracks, then subtitles, how it was all
//! encoded, and chapters. The encoder's settings come last, as they are
//! long and few will want them.
//!
//! Which of those sections appear depends on what the file turned out to
//! be -- see [`Media`]. Reporting an absence is only worth a row where
//! the thing could plausibly have been there: "No audio stream" says
//! something about a movie, and nothing at all about a GIF.

use serde::Serialize;

use crate::encoder::{RateControl, Settings};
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

    fn picture_title(self) -> &'static str {
        if self.is_image() { "Image" } else { "Video" }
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

/// One fact about the file. The label is empty for a section with a single
/// thing to say, like "None".
#[derive(Debug, Serialize)]
pub struct Row {
    pub label: String,
    pub value: String,
}

/// A group of rows about one aspect of the file.
#[derive(Debug, Serialize)]
pub struct Section {
    pub title: String,
    pub rows: Vec<Row>,
}

/// Builds the sections shown for a file of `size` bytes, whose analysis
/// produced `report`.
pub fn sections(report: &Report, size: Option<u64>) -> Vec<Section> {
    let media = Media::of(report);
    let chapters = report.chapters();
    [
        ("General".to_string(), general_rows(report, media, size)),
        (
            media.picture_title().to_string(),
            picture_rows(report, media),
        ),
        ("Audio".to_string(), audio_rows(report, media)),
        ("Subtitles".to_string(), subtitle_rows(report, media)),
        ("Encoding".to_string(), encoding_rows(report)),
        (
            format!("Chapters ({})", chapters.len()),
            chapter_rows(&chapters),
        ),
        ("Encoder settings".to_string(), settings_rows(report)),
    ]
    .into_iter()
    .map(|(title, Rows(rows))| Section { title, rows })
    .filter(|section| !section.rows.is_empty())
    .collect()
}

/// What people most often want to know, in one line: `4K · H.265 · HDR10 ·
/// 5.1 · 2:01:24 · 14.2 GB`.
pub fn summary(report: &Report, size: Option<u64>) -> String {
    let media = Media::of(report);
    let picture = picture(report).filter(|_| media != Media::Audio);
    let audio = report.first_of(TrackKind::Audio);
    let subtitle = report.first_of(TrackKind::Text);
    // Whatever the file is mostly made of.
    let main = picture.or(audio).or(subtitle);

    let mut facts = vec![
        picture.and_then(|picture| match media {
            Media::Movie => picture.short_resolution(),
            _ => picture.resolution(),
        }),
        main.and_then(Track::codec).map(|codec| short_name(&codec)),
        picture.and_then(Track::short_hdr),
        picture
            .filter(|_| media.is_image())
            .and_then(animated_frame_count)
            .map(|frames| format!("{frames} frames")),
        audio.and_then(Track::channels),
    ];
    if media == Media::Audio {
        facts.push(audio.and_then(Track::sample_rate_hz).map(human_sample_rate));
        facts.push(audio.and_then(audio_bit_depth));
    }
    facts.push(duration(report, media));
    facts.push(size.map(human_size));

    let facts: Vec<String> = facts.into_iter().flatten().collect();
    facts.join(" \u{b7} ")
}

/// A codec's name without the brand or abbreviation after it: `H.265` for
/// `H.265 (HEVC)`.
fn short_name(codec: &str) -> String {
    codec.split(" (").next().unwrap_or(codec).to_string()
}

/// The sections as plain text, for the raw-text view and the Copy button.
pub fn as_text(sections: &[Section]) -> String {
    sections
        .iter()
        .map(|section| {
            let rows = section.rows.iter().map(|row| {
                if row.label.is_empty() {
                    row.value.clone()
                } else {
                    format!("{}: {}", row.label, row.value)
                }
            });
            let lines: Vec<String> = std::iter::once(section.title.clone()).chain(rows).collect();
            lines.join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// A growing list of rows. `push_some` keeps the callers below to one line
/// per row, since most values are optional and are simply left out when
/// MediaInfo didn't report them.
#[derive(Default)]
struct Rows(Vec<Row>);

impl Rows {
    fn push(&mut self, label: impl Into<String>, value: impl Into<String>) {
        self.0.push(Row {
            label: label.into(),
            value: value.into(),
        });
    }

    fn push_some(&mut self, label: &str, value: Option<impl Into<String>>) {
        if let Some(value) = value {
            self.push(label, value);
        }
    }

    /// A section with a single thing to say, and so no label to say it
    /// under.
    fn note(text: &str) -> Self {
        let mut rows = Self::default();
        rows.push("", text);
        rows
    }
}

fn general_rows(report: &Report, media: Media, size: Option<u64>) -> Rows {
    let mut rows = Rows::default();
    rows.push_some("File size", size.map(human_size));
    if let Some(general) = report.general() {
        rows.push_some("Container", general.format());
        rows.push_some("Duration", duration(report, media));
        if !media.is_still_image() {
            rows.push_some("Overall bitrate", general.bitrate_bps().map(human_bitrate));
        }
    }
    // The one picture worth mentioning in an audio file.
    if media == Media::Audio {
        rows.push_some("Cover art", report.cover_art().and_then(describe_cover_art));
    }
    rows
}

/// How long the file plays for. A single still has no duration to speak
/// of, though a GIF of one frame claims to have one.
fn duration(report: &Report, media: Media) -> Option<String> {
    report
        .general()
        .filter(|_| !media.is_still_image())
        .and_then(Track::duration_secs)
        .map(human_duration)
}

/// The file's video track, or the picture that is the whole file.
fn picture(report: &Report) -> Option<&Track> {
    report
        .first_of(TrackKind::Video)
        .or_else(|| report.still_image())
}

fn picture_rows(report: &Report, media: Media) -> Rows {
    let mut rows = Rows::default();
    // An audio file has no picture to speak of: see `general_rows` for its
    // cover art.
    let Some(picture) = picture(report).filter(|_| media != Media::Audio) else {
        return rows;
    };

    // A still image has no video track to speak of, so it is labelled for
    // what it is.
    let codec_label = if media.is_image() { "Format" } else { "Codec" };
    rows.push_some(codec_label, describe_codec(picture));
    rows.push_some(
        "Resolution",
        with_note(picture.resolution(), picture.aspect_ratio()),
    );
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
    rows.push_some("HDR", describe_hdr(picture));
    rows.push_some("Mastering display", picture.mastering_display());
    rows.push_some("Bitrate", picture.bitrate_bps().map(human_bitrate));
    rows
}

/// e.g. `H.265 (HEVC), Main 10`.
fn describe_codec(picture: &Track) -> Option<String> {
    let codec = picture.codec()?;
    Some(match picture.profile() {
        // VP9 and AV1 number theirs, which means nothing without the word.
        Some(profile) if profile.bytes().all(|b| b.is_ascii_digit()) => {
            format!("{codec}, profile {profile}")
        }
        Some(profile) => format!("{codec}, {profile}"),
        None => codec,
    })
}

/// e.g. `HDR10, peak 1000 nits (frame average up to 400)`.
fn describe_hdr(picture: &Track) -> Option<String> {
    let hdr = picture.hdr()?;
    Some(match picture.peak_brightness() {
        Some(peak) => format!("{hdr}, peak {peak}"),
        None => hdr,
    })
}

/// `text` with `note` after it in brackets, if there is one.
fn with_note(text: Option<String>, note: Option<&str>) -> Option<String> {
    Some(match (text?, note) {
        (text, Some(note)) => format!("{text} ({note})"),
        (text, None) => text,
    })
}

/// The frame count of a picture that actually moves, or `None` for a
/// single still.
fn animated_frame_count(picture: &Track) -> Option<u64> {
    picture.frame_count().filter(|&frames| frames > 1)
}

/// e.g. `600 x 600 (JPEG)`, for the picture embedded in an audio file.
fn describe_cover_art(cover: &Track) -> Option<String> {
    let codec = cover.codec();
    with_note(cover.resolution(), codec.as_deref()).or(codec)
}

/// The sound. One track gets a row for each detail; several get a row
/// each, or they would fill the window.
fn audio_rows(report: &Report, media: Media) -> Rows {
    let tracks: Vec<&Track> = report.tracks_of(TrackKind::Audio).collect();
    match tracks[..] {
        // Only a movie can be missing its sound.
        [] if media == Media::Movie => Rows::note("None"),
        [audio] => {
            let mut rows = Rows::default();
            rows.push_some("Codec", audio.codec());
            rows.push_some("Language", audio.language());
            rows.push_some("Channels", audio.channels());
            rows.push_some("Sample rate", audio.sample_rate_hz().map(human_sample_rate));
            rows.push_some("Bit depth", audio_bit_depth(audio));
            rows.push_some("Bitrate", audio.bitrate_bps().map(human_bitrate));
            rows
        }
        _ => track_rows(&tracks, describe_audio),
    }
}

/// e.g. `AAC LC, Stereo, 48 kHz, 192 kb/s`, dropping whichever parts the
/// file doesn't carry.
fn describe_audio(audio: &Track) -> String {
    let details = [
        Some(codec_or_unknown(audio)),
        audio.channels(),
        audio.sample_rate_hz().map(human_sample_rate),
        audio_bit_depth(audio),
        audio.bitrate_bps().map(human_bitrate),
    ];
    let details: Vec<String> = details.into_iter().flatten().collect();
    details.join(", ")
}

fn audio_bit_depth(audio: &Track) -> Option<String> {
    audio
        .bit_depth()
        .filter(|_| audio.is_lossless_audio())
        .map(human_bit_depth)
}

fn subtitle_rows(report: &Report, media: Media) -> Rows {
    let subtitles: Vec<&Track> = report.tracks_of(TrackKind::Text).collect();
    // Worth saying for a movie, where subtitles might have been expected.
    // An audio file or a GIF can't carry them at all.
    if subtitles.is_empty() && media == Media::Movie {
        return Rows::note("None");
    }
    track_rows(&subtitles, codec_or_unknown)
}

fn codec_or_unknown(track: &Track) -> String {
    track.codec().unwrap_or("Unknown format".into())
}

/// A row for each of several tracks of one kind, labelled with what tells
/// them apart: `1. English`, and then `describe`'s account of it, with the
/// track's title at the end.
fn track_rows(tracks: &[&Track], describe: fn(&Track) -> String) -> Rows {
    let mut rows = Rows::default();
    for (index, track) in tracks.iter().enumerate() {
        let number = index + 1;
        let label = match track.language() {
            Some(language) => format!("{number}. {language}"),
            None => format!("Track {number}"),
        };
        let mut description = describe(track);
        if let Some(title) = track.title() {
            description.push_str(&format!(" - {title}"));
        }
        rows.push(label, description);
    }
    rows
}

/// Where the file came from, going by what its encoders left in it.
fn encoding_rows(report: &Report) -> Rows {
    let mut rows = Rows::default();
    let video = report.first_of(TrackKind::Video);
    let video_encoder = video.and_then(Track::encoder);
    let mut audio_encoders: Vec<String> = report
        .tracks_of(TrackKind::Audio)
        .filter_map(Track::encoder)
        .collect();
    audio_encoders.dedup();

    if let Some(general) = report.general() {
        // Often the same program does it all, and need not be named twice.
        let application = general.application().filter(|application| {
            video_encoder.as_ref() != Some(application) && !audio_encoders.contains(application)
        });
        rows.push_some("Made with", application);
        rows.push_some("Device", general.device());
        rows.push_some("Date", general.encoded_date());
    }
    rows.push_some("Video encoder", video_encoder);
    if let Some(video) = video {
        let rate_control = video.encoder_settings().and_then(Settings::rate_control);
        rows.push_some("Rate control", rate_control.map(describe_rate_control));
        let preset = video.encoder_preset();
        rows.push_some(
            "Preset",
            preset.map(|preset| format!("{preset} (judging by the settings)")),
        );
    }
    if !audio_encoders.is_empty() {
        rows.push("Audio encoder", audio_encoders.join(", "));
    }
    rows
}

/// e.g. `CRF 20 (constant quality)`, or `2.5 Mb/s on average, two passes`.
fn describe_rate_control(rate_control: RateControl) -> String {
    match rate_control {
        RateControl::Lossless => "Lossless".to_string(),
        RateControl::Quality { crf, cap: None } => format!("CRF {crf} (constant quality)"),
        RateControl::Quality {
            crf,
            cap: Some(cap),
        } => {
            format!("CRF {crf} (constant quality, up to {})", human_bitrate(cap))
        }
        RateControl::Quantizer(qp) => format!("QP {qp} (constant quantizer)"),
        RateControl::Average { bps, two_pass } => {
            let passes = if two_pass { "two passes" } else { "one pass" };
            format!("{} on average, {passes}", human_bitrate(bps))
        }
        RateControl::Constant { bps } => format!("{} at all times", human_bitrate(bps)),
    }
}

/// The encoders' settings in full, for whoever can read them.
fn settings_rows(report: &Report) -> Rows {
    let mut rows = Rows::default();
    for (label, kind) in [("Video", TrackKind::Video), ("Audio", TrackKind::Audio)] {
        let settings = report.first_of(kind).and_then(Track::encoder_settings);
        // The way the encoders themselves write them.
        rows.push_some(
            label,
            settings.map(|Settings(text)| text.replace(" / ", " ")),
        );
    }
    rows
}

fn chapter_rows(chapters: &[Chapter]) -> Rows {
    let mut rows = Rows::default();
    for (index, chapter) in chapters.iter().enumerate() {
        let title = chapter
            .title
            .clone()
            .unwrap_or_else(|| format!("Chapter {}", index + 1));
        rows.push(chapter_range(chapter), title);
    }
    rows
}

fn chapter_range(chapter: &Chapter) -> String {
    let start = human_duration(chapter.start_secs);
    match chapter.end_secs {
        Some(end) => format!("{start} - {}", human_duration(end)),
        None => start,
    }
}

/// `H:MM:SS`, dropping the hours for anything under an hour.
fn human_duration(secs: f64) -> String {
    let total = secs.round() as u64;
    let (hours, minutes, secs) = (total / 3600, (total % 3600) / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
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
    format!("{} {}", three_digits(size), UNITS[unit])
}

/// Three digits are plenty to go by: `1.44`, `14.2`, `144`. Zeros at the
/// end of a fraction are dropped.
fn three_digits(number: f64) -> String {
    let decimals = match number {
        n if n < 10.0 => 2,
        n if n < 100.0 => 1,
        _ => 0,
    };
    let text = format!("{number:.decimals$}");
    if decimals == 0 {
        return text;
    }
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// `640 kb/s`, or `8.7 Mb/s` once the number gets long.
fn human_bitrate(bits_per_sec: f64) -> String {
    let kilobits = (bits_per_sec / 1000.0).round();
    if kilobits < 1000.0 {
        format!("{kilobits} kb/s")
    } else {
        format!("{:.1} Mb/s", bits_per_sec / 1_000_000.0)
    }
}

/// e.g. `44.1 kHz`, or `48 kHz`.
fn human_sample_rate(hz: f64) -> String {
    format!("{} kHz", hz / 1000.0)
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

    fn titles(report: &Report) -> Vec<String> {
        sections(report, None)
            .into_iter()
            .map(|section| section.title)
            .collect()
    }

    fn value_of(report: &Report, title: &str, label: &str) -> Option<String> {
        sections(report, None)
            .into_iter()
            .find(|section| section.title == title)?
            .rows
            .into_iter()
            .find(|row| row.label == label)
            .map(|row| row.value)
    }

    #[test]
    fn a_movie_reports_what_it_is_missing() {
        let movie = report(json!([
            { "@type": "General", "Format": "MPEG-4" },
            { "@type": "Video", "Format": "AVC" },
        ]));
        assert_eq!(Media::of(&movie), Media::Movie);
        assert_eq!(titles(&movie), ["General", "Video", "Audio", "Subtitles"]);
        assert_eq!(value_of(&movie, "Audio", "").as_deref(), Some("None"));
        assert_eq!(value_of(&movie, "Subtitles", "").as_deref(), Some("None"));
    }

    #[test]
    fn a_gif_is_not_asked_about_sound_or_subtitles() {
        let gif = report(json!([
            { "@type": "General", "Format": "GIF", "Duration": "2.000" },
            {
                "@type": "Video", "Format": "GIF", "FrameCount": "30",
                "Width": "320", "Height": "180",
            },
        ]));
        assert_eq!(Media::of(&gif), Media::Image { animated: true });
        assert_eq!(titles(&gif), ["General", "Image"]);
        // It does move, so its frames are worth reporting.
        assert_eq!(value_of(&gif, "Image", "Frames").as_deref(), Some("30"));
        assert_eq!(
            summary(&gif, Some(2048)),
            "320 x 180 \u{b7} GIF \u{b7} 30 frames \u{b7} 0:02 \u{b7} 2 KB"
        );
    }

    #[test]
    fn a_gif_of_one_frame_is_a_still_image() {
        let still = report(json!([
            { "@type": "General", "Format": "GIF", "Duration": "0.030" },
            { "@type": "Video", "Format": "GIF", "FrameRate": "33.333", "FrameCount": "1" },
        ]));
        assert_eq!(Media::of(&still), Media::Image { animated: false });
        assert_eq!(value_of(&still, "Image", "Format").as_deref(), Some("GIF"));
        assert_eq!(value_of(&still, "Image", "Frame rate"), None);
        assert_eq!(value_of(&still, "Image", "Frames"), None);
        assert_eq!(value_of(&still, "General", "Duration"), None);
    }

    #[test]
    fn a_picture_file_is_a_still_image() {
        let still = report(json!([
            { "@type": "General", "Format": "PNG" },
            {
                "@type": "Image", "Format": "PNG", "Width": "320", "Height": "180",
                "DisplayAspectRatio_String": "16:9",
            },
        ]));
        assert_eq!(Media::of(&still), Media::Image { animated: false });
        assert_eq!(value_of(&still, "Image", "Format").as_deref(), Some("PNG"));
        assert_eq!(
            value_of(&still, "Image", "Resolution").as_deref(),
            Some("320 x 180 (16:9)")
        );
        assert_eq!(value_of(&still, "General", "Cover art"), None);
    }

    #[test]
    fn an_audio_file_is_not_asked_about_video_or_subtitles() {
        let audio = report(json!([
            { "@type": "General", "Format": "FLAC", "Duration": "225" },
            {
                "@type": "Audio", "Format": "FLAC", "Channels": "2",
                "SamplingRate": "96000", "BitDepth": "24", "Compression_Mode": "Lossless",
            },
        ]));
        assert_eq!(Media::of(&audio), Media::Audio);
        assert_eq!(titles(&audio), ["General", "Audio"]);
        assert_eq!(
            summary(&audio, None),
            "FLAC \u{b7} Stereo \u{b7} 96 kHz \u{b7} 24-bit \u{b7} 3:45"
        );
    }

    #[test]
    fn cover_art_is_a_picture_not_a_video_track() {
        let with_cover = report(json!([
            { "@type": "General", "Format": "MPEG Audio" },
            { "@type": "Audio", "Format": "MPEG Audio" },
            { "@type": "Image", "Format": "JPEG", "Width": "600", "Height": "600" },
        ]));
        assert_eq!(Media::of(&with_cover), Media::Audio);
        assert_eq!(titles(&with_cover), ["General", "Audio"]);
        assert_eq!(
            value_of(&with_cover, "General", "Cover art").as_deref(),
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
                "Title": "Dub",
            },
        ]));
        assert_eq!(
            value_of(&dubbed, "Audio", "1. English").as_deref(),
            Some("AC-3, 5.1, 48 kHz, 448 kb/s")
        );
        assert_eq!(
            value_of(&dubbed, "Audio", "Track 2").as_deref(),
            Some("FLAC, Stereo, 48 kHz, 24-bit - Dub")
        );
        assert_eq!(value_of(&dubbed, "Audio", "Codec"), None);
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
        let audio = |label| value_of(&movie, "Audio", label);
        assert_eq!(audio("Codec").as_deref(), Some("AAC"));
        assert_eq!(audio("Language").as_deref(), Some("English"));
        assert_eq!(audio("Sample rate").as_deref(), Some("44.1 kHz"));
        assert_eq!(audio("1. English"), None);
    }

    #[test]
    fn hdr_is_only_mentioned_when_there_is_any() {
        let video = |transfer: &str| {
            report(json!([
                { "@type": "General", "Format": "Matroska" },
                {
                    "@type": "Video", "Format": "HEVC", "Format_Profile": "Main 10",
                    "colour_primaries": "BT.2020", "transfer_characteristics": transfer,
                    "MaxCLL": "1000",
                },
            ]))
        };
        let hdr = video("HLG");
        assert_eq!(
            value_of(&hdr, "Video", "HDR").as_deref(),
            Some("HLG, peak 1000 nits")
        );
        assert_eq!(
            value_of(&hdr, "Video", "Color").as_deref(),
            Some("BT.2020, HLG")
        );
        assert_eq!(
            value_of(&hdr, "Video", "Codec").as_deref(),
            Some("H.265 (HEVC), Main 10")
        );
        assert_eq!(value_of(&video("BT.709"), "Video", "HDR"), None);
    }

    #[test]
    fn sums_up_a_movie_in_one_line() {
        let movie = report(json!([
            { "@type": "General", "Format": "Matroska", "Duration": "7284" },
            {
                "@type": "Video", "Format": "HEVC", "Width": "3840", "Height": "1600",
                "HDR_Format": "SMPTE ST 2086", "HDR_Format_Compatibility": "HDR10",
            },
            {
                "@type": "Audio", "Format": "AC-3", "Channels": "6",
                "ChannelLayout": "L R C LFE Ls Rs",
            },
        ]));
        assert_eq!(
            summary(&movie, Some(15_247_000_000)),
            "4K \u{b7} H.265 \u{b7} HDR10 \u{b7} 5.1 \u{b7} 2:01:24 \u{b7} 14.2 GB"
        );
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
        assert_eq!(
            value_of(&subtitled, "Subtitles", "1. English").as_deref(),
            Some("SubRip - Forced")
        );
    }

    #[test]
    fn says_how_a_movie_was_encoded() {
        let movie = report(json!([
            {
                "@type": "General", "Format": "Matroska",
                "Encoded_Application_String": "HandBrake 1.9.0 2024120100",
                "Encoded_Date": "2024-12-25 10:11:12 UTC",
            },
            {
                "@type": "Video", "Format": "AVC",
                "Encoded_Library_String": "x264 core 164 r3108 31e19f9",
                "Encoded_Library_Name": "x264",
                "Encoded_Library_Version": "core 164 r3108 31e19f9",
                "Encoded_Library_Settings": "me=hex / subme=8 / trellis=2 / rc=crf / crf=20.0",
            },
            { "@type": "Audio", "Encoded_Library_String": "Lavc61.19.101 aac" },
            { "@type": "Audio", "Encoded_Library_String": "Lavc61.19.101 aac" },
        ]));
        let encoding = |label| value_of(&movie, "Encoding", label);
        assert_eq!(
            encoding("Made with").as_deref(),
            Some("HandBrake 1.9.0 2024120100")
        );
        assert_eq!(encoding("Date").as_deref(), Some("2024-12-25 10:11:12 UTC"));
        assert_eq!(
            encoding("Rate control").as_deref(),
            Some("CRF 20 (constant quality)")
        );
        assert_eq!(
            encoding("Preset").as_deref(),
            Some("slow (judging by the settings)")
        );
        assert_eq!(encoding("Audio encoder").as_deref(), Some("aac (FFmpeg)"));
        assert_eq!(
            value_of(&movie, "Encoder settings", "Video").as_deref(),
            Some("me=hex subme=8 trellis=2 rc=crf crf=20.0")
        );
    }

    #[test]
    fn a_file_that_says_nothing_about_its_encoder_has_no_such_section() {
        let song = report(json!([
            { "@type": "General", "Format": "Wave", "Encoded_Date": "1970-01-01 00:00:00 UTC" },
            { "@type": "Audio", "Format": "PCM" },
        ]));
        assert_eq!(titles(&song), ["General", "Audio"]);
    }

    #[test]
    fn one_program_is_not_named_twice() {
        let song = report(json!([
            { "@type": "General", "Encoded_Library_String": "LAME3.100" },
            {
                "@type": "Audio", "Encoded_Library_String": "LAME3.100",
                "Encoded_Library_Settings": "-m j -V 4 -q 3",
            },
        ]));
        assert_eq!(value_of(&song, "Encoding", "Made with"), None);
        assert_eq!(
            value_of(&song, "Encoding", "Audio encoder").as_deref(),
            Some("LAME3.100")
        );
        assert_eq!(
            value_of(&song, "Encoder settings", "Audio").as_deref(),
            Some("-m j -V 4 -q 3")
        );
    }

    #[test]
    fn plain_text_keeps_the_sections_apart() {
        let movie = report(json!([
            { "@type": "General", "Format": "MP4", "Duration": "90" },
            { "@type": "Video", "Format": "AVC" },
            { "@type": "Menu", "extra": {
                "_00_00_00_000": "Intro", "_00_01_00_000": "The end",
            }},
        ]));
        assert_eq!(
            as_text(&sections(&movie, Some(1024))),
            "General\nFile size: 1 KB\nContainer: MP4\nDuration: 1:30\n\n\
             Video\nCodec: H.264 (AVC)\n\n\
             Audio\nNone\n\n\
             Subtitles\nNone\n\n\
             Chapters (2)\n0:00 - 1:00: Intro\n1:00 - 1:30: The end"
        );
    }

    #[test]
    fn formats_durations() {
        assert_eq!(human_duration(0.0), "0:00");
        assert_eq!(human_duration(61.4), "1:01");
        assert_eq!(human_duration(3599.6), "1:00:00");
        assert_eq!(human_duration(7284.0), "2:01:24");
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1000), "1000 B");
        assert_eq!(human_size(1024), "1 KB");
        assert_eq!(human_size(175_102), "171 KB");
        assert_eq!(human_size(3_621_742), "3.45 MB");
        assert_eq!(human_size(1_610_612_736), "1.5 GB");
        assert_eq!(human_size(15_247_000_000), "14.2 GB");
    }

    #[test]
    fn formats_bitrates() {
        assert_eq!(human_bitrate(0.0), "0 kb/s");
        assert_eq!(human_bitrate(447_800.0), "448 kb/s");
        assert_eq!(human_bitrate(999_900.0), "1.0 Mb/s");
        assert_eq!(human_bitrate(8_693_000.0), "8.7 Mb/s");
    }

    #[test]
    fn formats_sample_rates() {
        assert_eq!(human_sample_rate(44_100.0), "44.1 kHz");
        assert_eq!(human_sample_rate(48_000.0), "48 kHz");
        assert_eq!(human_sample_rate(11_025.0), "11.025 kHz");
    }
}
