//! Making sense of MediaInfo's JSON report on a file.
//!
//! Calling the library is up to the app. Every value it reports is
//! optional in practice, so the accessors below hand back `None` for
//! anything missing or unparsable.

use std::fmt;
use std::io;
use std::path::Path;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::encoder::{self, Settings};
use crate::file_kind::{self, FileKind};

/// Why an analysis didn't produce a report.
///
/// Each variant is a distinct thing that can go wrong, so the UI can say
/// something specific: [`headline`](Error::headline) is the plain sentence
/// shown to the user, and [`detail`](Error::detail) is the supporting text
/// under it.
#[derive(Debug)]
pub enum Error {
    /// Nothing is at that path (any more -- a dropped file can be moved
    /// or deleted between the drop and the analysis).
    NotFound,
    /// The path is a directory, not a file.
    IsDirectory,
    /// The file is zero bytes.
    Empty,
    /// The file exists but this user can't read it.
    PermissionDenied,
    /// The file couldn't be examined for some other OS-level reason.
    Unreadable(io::Error),
    /// The MediaInfo library is missing or can't be loaded.
    LibraryMissing(String),
    /// Not a media file, and its name doesn't claim otherwise. `contents`
    /// is what MediaInfo made of it, if anything.
    NotMedia {
        extension: Option<String>,
        contents: Option<String>,
    },
    /// Named like a media file, but it is really something else -- a PDF
    /// called `movie.mp4`, say.
    Mislabelled { extension: String, contents: String },
    /// Named like a media file, but nothing in it can be read: truncated,
    /// corrupt, or unfinished.
    Damaged { kind: FileKind, detail: String },
    /// MediaInfo couldn't open the file, for no reason recognized above.
    Rejected,
    /// A sound media file with nothing in it to describe.
    NoTracks,
    /// MediaInfo's JSON wasn't the shape we expect.
    Parse(serde_json::Error),
}

impl Error {
    /// The plain-language line naming what went wrong. Always ends in a
    /// full stop -- it is a sentence on its own.
    pub fn headline(&self) -> String {
        match self {
            Self::NotFound => "That file isn't there any more.".into(),
            Self::IsDirectory => "That's a folder, not a file.".into(),
            Self::Empty => "This file is empty.".into(),
            Self::PermissionDenied => "No permission to read this file.".into(),
            Self::Unreadable(_) => "This file can't be opened.".into(),
            Self::LibraryMissing(_) => "MediaInfo couldn't be loaded.".into(),
            Self::NotMedia { extension, .. } => match extension {
                Some(ext) => format!("Unsupported file type: .{ext} isn't video or audio."),
                None => "Unsupported file type: this isn't video or audio.".into(),
            },
            Self::Mislabelled { extension, .. } => {
                format!("This file is named .{extension}, but it isn't one.")
            }
            Self::Damaged { kind, .. } => format!("This {} is damaged.", kind.describe()),
            Self::Rejected => "MediaInfo couldn't read this file.".into(),
            Self::NoTracks => "This file has no video or audio tracks.".into(),
            Self::Parse(_) => "MediaInfo's report couldn't be understood.".into(),
        }
    }

    /// The supporting line shown under the headline. `None` when the
    /// headline already says everything.
    pub fn detail(&self) -> Option<String> {
        match self {
            Self::NotFound => Some("It may have been moved, renamed, or deleted.".into()),
            Self::IsDirectory => Some("Open a single video or audio file instead.".into()),
            Self::Empty => Some("It's 0 bytes, so there's nothing to read.".into()),
            Self::PermissionDenied => {
                Some("Check the file's permissions, or copy it somewhere you can read.".into())
            }
            Self::Unreadable(err) => Some(err.to_string()),
            Self::LibraryMissing(reason) => Some(format!(
                "Part of this app is missing or damaged. Installing it again should help. ({reason})"
            )),
            Self::NotMedia { contents, .. } => contents
                .as_ref()
                .map(|contents| format!("MediaInfo recognizes it as {contents}.")),
            Self::Mislabelled { contents, .. } => Some(format!(
                "MediaInfo recognizes it as {contents}, which isn't video or audio."
            )),
            Self::Damaged { detail, .. } => Some(detail.clone()),
            Self::Rejected => None,
            Self::NoTracks => Some("MediaInfo opened it, but there is nothing to describe.".into()),
            Self::Parse(err) => Some(err.to_string()),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.detail() {
            Some(detail) => write!(f, "{} {detail}", self.headline()),
            None => write!(f, "{}", self.headline()),
        }
    }
}

impl std::error::Error for Error {}

/// The kinds of track MediaInfo reports, by its own names for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum TrackKind {
    /// Not really a track: what the file as a whole says.
    General,
    Video,
    Audio,
    /// Subtitles.
    Text,
    /// A still picture, whether that is the whole file or its cover art.
    Image,
    /// Chapters, or a broadcast recording's list of programmes.
    Menu,
    #[serde(other)]
    Other,
}

/// MediaInfo's report on one file.
#[derive(Debug)]
pub struct Report {
    tracks: Vec<Track>,
}

impl Report {
    pub fn parse(json: &str) -> Result<Self, serde_json::Error> {
        #[derive(Deserialize)]
        struct Output {
            media: Option<Media>,
        }
        #[derive(Deserialize)]
        struct Media {
            #[serde(default)]
            track: Vec<Track>,
        }

        let output: Output = serde_json::from_str(json)?;
        Ok(Self {
            tracks: output.media.map(|media| media.track).unwrap_or_default(),
        })
    }

    /// What the file as a whole says.
    pub fn general(&self) -> Option<&Track> {
        self.first_of(TrackKind::General)
    }

    /// Every track of the given kind, in file order.
    pub fn tracks_of(&self, kind: TrackKind) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(move |track| track.kind == kind)
    }

    /// The first track of the given kind -- the one the UI treats as *the*
    /// video/audio track.
    pub fn first_of(&self, kind: TrackKind) -> Option<&Track> {
        self.tracks_of(kind).next()
    }

    /// The picture, where the file is nothing but one.
    pub fn still_image(&self) -> Option<&Track> {
        self.first_of(TrackKind::Image)
            .filter(|_| !self.has(TrackKind::Video) && !self.has(TrackKind::Audio))
    }

    /// The picture embedded in a file that holds something else as well.
    pub fn cover_art(&self) -> Option<&Track> {
        self.first_of(TrackKind::Image)
            .filter(|_| self.has(TrackKind::Video) || self.has(TrackKind::Audio))
    }

    /// The chapters, in order. An MP4 can carry the same list twice, in
    /// two formats, so only the first is used.
    pub fn chapters(&self) -> Vec<Chapter> {
        let mut chapters = self
            .tracks_of(TrackKind::Menu)
            .map(Track::chapters)
            .find(|chapters| !chapters.is_empty())
            .unwrap_or_default();

        // Only the starts are reported. Each chapter runs until the next.
        let mut end = self.general().and_then(Track::duration_secs);
        for chapter in chapters.iter_mut().rev() {
            chapter.end_secs = end;
            end = Some(chapter.start_secs);
        }
        chapters
    }

    fn has(&self, kind: TrackKind) -> bool {
        self.first_of(kind).is_some()
    }

    /// Whether there is anything here this app can describe.
    fn is_media(&self) -> bool {
        // MediaInfo counts a PDF's contents as a text track.
        let is_document = self.general().and_then(Track::format) == Some("PDF");
        !is_document
            && [
                TrackKind::Video,
                TrackKind::Audio,
                TrackKind::Image,
                TrackKind::Text,
            ]
            .into_iter()
            .any(|kind| self.has(kind))
    }
}

/// One entry of MediaInfo's `track` list.
///
/// The fields keep MediaInfo's own names (`mediainfo --Info-Parameters`
/// lists them all), and are read through the accessors below.
#[derive(Debug, Deserialize)]
pub struct Track {
    #[serde(rename = "@type")]
    kind: TrackKind,
    #[serde(flatten)]
    fields: Map<String, Value>,
}

impl Track {
    fn text(&self, field: &str) -> Option<&str> {
        let value = self.fields.get(field)?.as_str()?.trim();
        (!value.is_empty()).then_some(value)
    }

    /// A numeric field. A track that is really two in one, such as DTS-HD
    /// with its plain DTS core, lists a value for each ("8 / 6"); the first
    /// known one describes the track at its best.
    fn number(&self, field: &str) -> Option<f64> {
        self.text(field)?
            .split('/')
            .find_map(|value| value.trim().parse().ok())
    }

    /// A field from the `extra` object, where MediaInfo puts whatever it
    /// has no standard name for.
    fn extra(&self, field: &str) -> Option<&Value> {
        self.fields.get("extra")?.get(field)
    }

    /// MediaInfo's short name for the format, as is: "Matroska", "AVC". For
    /// codecs, [`codec`](Track::codec) has one better suited to showing.
    pub fn format(&self) -> Option<&str> {
        self.text("Format")
    }

    /// The codec's name, as people are likely to know it.
    pub fn codec(&self) -> Option<String> {
        let format = self.format()?;
        let name = match (format, self.text("Format_Profile")) {
            ("AVC", _) => "H.264 (AVC)",
            ("HEVC", _) => "H.265 (HEVC)",
            ("VVC", _) => "H.266 (VVC)",
            ("MPEG Audio", Some("Layer 3")) => "MP3",
            ("MPEG Audio", Some("Layer 2")) => "MP2",
            // How Matroska labels SRT subtitles.
            ("UTF-8", _) => "SubRip",
            // The long form includes what sets variants apart: "AAC LC".
            _ => self.text("Format_String").unwrap_or(format),
        };
        Some(match self.text("Format_Commercial_IfAny") {
            Some(brand) if brand != name => format!("{name} ({brand})"),
            _ => name.to_string(),
        })
    }

    pub fn profile(&self) -> Option<&str> {
        self.text("Format_Profile")
    }

    /// `"1920 x 1080"`, when the track has both dimensions.
    pub fn resolution(&self) -> Option<String> {
        let (width, height) = (self.number("Width")?, self.number("Height")?);
        Some(format!("{width} x {height}"))
    }

    /// The name people use for the resolution: `"4K"`, `"1080p"`. Those go
    /// by the long side, because movies are cropped to their own shape on
    /// the short one. Anything nonstandard is given in full.
    pub fn short_resolution(&self) -> Option<String> {
        let long_side = self.number("Width")?.max(self.number("Height")?);
        // Interlaced, as in "1080i".
        let scan = match self.text("ScanType") {
            Some("Interlaced" | "MBAFF") => 'i',
            _ => 'p',
        };
        match long_side as u32 {
            7680 | 8192 => Some("8K".to_string()),
            3840 | 4096 => Some("4K".to_string()),
            2560 => Some(format!("1440{scan}")),
            1920 => Some(format!("1080{scan}")),
            1280 => Some(format!("720{scan}")),
            _ => self.resolution(),
        }
    }

    /// e.g. `"16:9"`.
    pub fn aspect_ratio(&self) -> Option<&str> {
        self.text("DisplayAspectRatio_String")
    }

    pub fn frame_rate(&self) -> Option<f64> {
        self.number("FrameRate")
    }

    pub fn frame_count(&self) -> Option<u64> {
        self.number("FrameCount").map(|count| count as u64)
    }

    /// How colors are stored: `"YUV 4:2:0"`, or `"RGB"`, which has no
    /// subsampling.
    pub fn pixel_format(&self) -> Option<String> {
        let space = self.text("ColorSpace")?;
        Some(match self.text("ChromaSubsampling") {
            Some(subsampling) => format!("{space} {subsampling}"),
            None => space.to_string(),
        })
    }

    pub fn bit_depth(&self) -> Option<f64> {
        self.number("BitDepth")
    }

    /// Which kinds of HDR the picture carries, e.g. `"Dolby Vision profile
    /// 8.1, HDR10"`, or `None` for an ordinary one.
    pub fn hdr(&self) -> Option<String> {
        let formats = self.text("HDR_Format").unwrap_or_default();
        let compatibility = self.text("HDR_Format_Compatibility").unwrap_or_default();
        let transfer = self.text("transfer_characteristics").unwrap_or_default();

        let mut kinds: Vec<String> = Vec::new();
        if formats.contains("Dolby Vision") {
            let profile = self.text("HDR_Format_String").and_then(|text| {
                text.split(", ")
                    .find_map(|part| part.strip_prefix("Profile "))
            });
            kinds.push(match profile {
                Some(profile) => format!("Dolby Vision profile {profile}"),
                None => "Dolby Vision".to_string(),
            });
        }
        // HDR10+ builds on HDR10, so there is no need to name both.
        if formats.contains("SMPTE ST 2094 App 4") || compatibility.contains("HDR10+") {
            kinds.push("HDR10+".to_string());
        } else if compatibility.contains("HDR10") {
            kinds.push("HDR10".to_string());
        }
        if transfer.contains("HLG") {
            kinds.push("HLG".to_string());
        }

        if !kinds.is_empty() {
            return Some(kinds.join(", "));
        }
        // HDR all the same, but not of a kind recognized above.
        match (formats, transfer) {
            ("", "PQ") => Some("PQ".to_string()),
            ("", _) => None,
            (formats, _) => Some(formats.to_string()),
        }
    }

    /// The best kind of HDR the picture carries, without the fine print:
    /// `"Dolby Vision"`.
    pub fn short_hdr(&self) -> Option<String> {
        let hdr = self.hdr()?;
        let best = hdr.split(", ").next().unwrap_or(&hdr);
        Some(best.split(" profile").next().unwrap_or(best).to_string())
    }

    /// The color standard the picture follows, e.g. `"BT.2020, PQ, limited
    /// range"`.
    pub fn color(&self) -> Option<String> {
        let primaries = self.text("colour_primaries");
        let transfer = self
            .text("transfer_characteristics")
            .filter(|&transfer| primaries != Some(transfer));
        // The range alone says nothing worth a row.
        primaries.or(transfer)?;

        let range = self
            .text("colour_range")
            .map(|range| format!("{} range", range.to_lowercase()));
        let parts: Vec<&str> = [primaries, transfer, range.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        Some(parts.join(", "))
    }

    /// The screen an HDR picture was made on, which is what it looks right
    /// on: `"Display P3, 0.005 to 1000 nits"`.
    pub fn mastering_display(&self) -> Option<String> {
        let (min, max) = (
            self.number("MasteringDisplay_Luminance_Min")?,
            self.number("MasteringDisplay_Luminance_Max")?,
        );
        let range = format!("{min} to {max} nits");
        Some(match self.text("MasteringDisplay_ColorPrimaries") {
            Some(primaries) => format!("{primaries}, {range}"),
            None => range,
        })
    }

    /// How bright an HDR picture gets, in nits: its brightest pixel, and
    /// its brightest frame on average. Zero means nobody measured it.
    pub fn peak_brightness(&self) -> Option<String> {
        let measured = |field| self.number(field).filter(|&nits| nits > 0.0);
        let pixel = measured("MaxCLL")?;
        Some(match measured("MaxFALL") {
            Some(frame) => format!("{pixel} nits (frame average up to {frame})"),
            None => format!("{pixel} nits"),
        })
    }

    /// Whether this is sound stored exactly. Lossy formats have no bit
    /// depth, whatever MediaInfo says: it gives 32 for AC-3.
    pub fn is_lossless_audio(&self) -> bool {
        self.kind == TrackKind::Audio
            && (matches!(self.format(), Some("PCM" | "ALAC"))
                || self
                    .text("Compression_Mode")
                    .is_some_and(|mode| mode.starts_with("Lossless")))
    }

    /// Bits per second. The file's overall rate has a name of its own.
    pub fn bitrate_bps(&self) -> Option<f64> {
        self.number(match self.kind {
            TrackKind::General => "OverallBitRate",
            _ => "BitRate",
        })
    }

    pub fn duration_secs(&self) -> Option<f64> {
        self.number("Duration")
    }

    pub fn sample_rate_hz(&self) -> Option<f64> {
        self.number("SamplingRate")
    }

    /// The speaker layout: "Mono", "Stereo", or the likes of "5.1".
    pub fn channels(&self) -> Option<String> {
        let count = self.number("Channels")? as usize;
        // e.g. "L R C LFE Ls Rs", with a second layout after a slash where
        // the track has one.
        let subwoofers = self.text("ChannelLayout").map(|layout| {
            layout
                .split('/')
                .next()
                .unwrap_or_default()
                .split_whitespace()
                .filter(|channel| channel.starts_with("LFE"))
                .count()
        });
        Some(match (count, subwoofers) {
            (1, _) => "Mono".to_string(),
            (2, None | Some(0)) => "Stereo".to_string(),
            (_, Some(subwoofers)) if subwoofers < count => {
                format!("{}.{subwoofers}", count - subwoofers)
            }
            _ => format!("{count} channels"),
        })
    }

    /// The language's English name, or its code when it has no name.
    pub fn language(&self) -> Option<&str> {
        self.text("Language_String").or(self.text("Language"))
    }

    pub fn title(&self) -> Option<&str> {
        self.text("Title")
    }

    /// The program that put the file together, e.g. `"HandBrake 1.9.0"`.
    pub fn application(&self) -> Option<String> {
        self.text("Encoded_Application_String")
            .or(self.text("Encoded_Library_String"))
            .map(encoder::friendly_name)
    }

    /// The phone or camera that recorded the file, with its system if that
    /// is known: `"Apple iPhone 15 Pro (Apple iOS 18.1)"`.
    pub fn device(&self) -> Option<String> {
        let device = self.text("Encoded_Hardware_String")?;
        Some(match self.text("Encoded_OperatingSystem_String") {
            Some(system) => format!("{device} ({system})"),
            None => device.to_string(),
        })
    }

    /// When the file was made, e.g. `"2024-12-25 10:11:12 UTC"`.
    pub fn encoded_date(&self) -> Option<&str> {
        // Where the formats start counting from, so nobody filled it in.
        self.text("Encoded_Date")
            .filter(|date| !date.starts_with("1904-01-01") && !date.starts_with("1970-01-01"))
    }

    /// The encoder that made this track, e.g. `"x264 core 164 r3108"`.
    pub fn encoder(&self) -> Option<String> {
        self.text("Encoded_Library_String")
            .map(encoder::friendly_name)
    }

    /// Everything the encoder wrote down about how it was set up.
    pub fn encoder_settings(&self) -> Option<Settings<'_>> {
        self.text("Encoded_Library_Settings").map(Settings)
    }

    /// The name of the encoder's preset, as far as its settings show it.
    pub fn encoder_preset(&self) -> Option<&'static str> {
        self.encoder_settings()?.preset(
            self.text("Encoded_Library_Name")?,
            self.text("Encoded_Library_Version")?,
        )
    }

    /// The chapters of a [`TrackKind::Menu`] track: `extra` entries named
    /// after the time they start at, like `"_00_01_30_000": "Intro"`.
    fn chapters(&self) -> Vec<Chapter> {
        let Some(extra) = self.fields.get("extra").and_then(Value::as_object) else {
            return Vec::new();
        };
        let mut chapters: Vec<Chapter> = extra
            .iter()
            .filter_map(|(key, title)| {
                Some(Chapter {
                    start_secs: parse_chapter_start(key)?,
                    end_secs: None,
                    title: title
                        .as_str()
                        .map(|title| strip_language(title).to_string())
                        .filter(|title| !title.is_empty()),
                })
            })
            .collect();
        chapters.sort_by(|a, b| a.start_secs.total_cmp(&b.start_secs));
        chapters
    }

    /// How much of the file is there, when MediaInfo can tell that its end
    /// is missing.
    fn truncation(&self) -> Option<Truncation> {
        if self.extra("IsTruncated")?.as_str() != Some("Yes") {
            return None;
        }
        let present = self
            .extra("ConformanceErrors")
            .and_then(|errors| find_text(errors, "File size is less than expected"))
            .and_then(parse_present_fraction);
        Some(Truncation { present })
    }
}

/// One chapter of the file.
#[derive(Debug, PartialEq)]
pub struct Chapter {
    pub start_secs: f64,
    /// `None` for the last chapter of a file of unknown length.
    pub end_secs: Option<f64>,
    pub title: Option<String>,
}

/// Parses a chapter's key, `_HH_MM_SS_mmm`, into seconds.
fn parse_chapter_start(key: &str) -> Option<f64> {
    let mut parts = key.strip_prefix('_')?.split('_');
    let mut next = || parts.next()?.parse::<u32>().ok().map(f64::from);
    let (hours, minutes, secs, millis) = (next()?, next()?, next()?, next()?);
    parts
        .next()
        .is_none()
        .then(|| hours * 3600.0 + minutes * 60.0 + secs + millis / 1000.0)
}

/// Drops the language code MediaInfo puts before a chapter title that has
/// one: `"en:Intro"`.
fn strip_language(title: &str) -> &str {
    match title.split_once(':') {
        Some((code, rest))
            if matches!(code.len(), 2 | 3) && code.bytes().all(|b| b.is_ascii_lowercase()) =>
        {
            rest
        }
        _ => title,
    }
}

/// The first string anywhere inside `value` that starts with `prefix`.
/// MediaInfo nests its findings by the part of the file they are about.
fn find_text<'a>(value: &'a Value, prefix: &str) -> Option<&'a str> {
    match value {
        Value::String(text) => text.starts_with(prefix).then_some(text),
        Value::Array(items) => items.iter().find_map(|item| find_text(item, prefix)),
        Value::Object(fields) => fields.values().find_map(|field| find_text(field, prefix)),
        _ => None,
    }
}

/// How much of a cut-short file is there.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Truncation {
    /// From 0 to 1, or `None` when MediaInfo didn't say.
    present: Option<f64>,
}

impl Truncation {
    /// Whether enough is missing to be worth a warning. Plenty of MP3s
    /// are short a few bytes of their last frame, and play perfectly.
    fn is_significant(self) -> bool {
        self.present.is_none_or(|present| present < 0.99)
    }
}

impl fmt::Display for Truncation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.present {
            Some(present) => write!(f, "Only about {:.0}% of it is here.", present * 100.0)?,
            None => write!(f, "The end of it is missing.")?,
        }
        write!(
            f,
            " It was probably cut short while downloading or copying."
        )
    }
}

/// Works out how much of the file is there from MediaInfo's wording:
/// `"... (actual 90000, expected >=167290, offset 0x34)"`.
fn parse_present_fraction(message: &str) -> Option<f64> {
    let number_after = |word: &str| -> Option<f64> {
        let (_, rest) = message.split_once(word)?;
        let rest = rest.trim_start_matches([' ', '>', '=']);
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        rest[..end].parse().ok()
    };
    // "expected" is also earlier in the sentence: "less than expected size".
    let (actual, expected) = (number_after("(actual")?, number_after(", expected")?);
    (expected > 0.0 && actual < expected).then(|| actual / expected)
}

/// A successful analysis: the report, plus what is wrong with the file, if
/// anything. A file can be damaged and still yield a usable report, so the
/// problem is carried alongside it rather than thrown away.
#[derive(Debug)]
pub struct Analysis {
    pub report: Report,
    pub warning: Option<String>,
}

impl Analysis {
    /// The line shown above `warning`, when there is one.
    pub const WARNING_HEADLINE: &str = "This file has problems, but here's what could be read.";

    /// What `json`, MediaInfo's report on the file at `path`, amounts to.
    /// Only the file's name is used, so it doesn't have to be a real path.
    pub fn from_json(path: &Path, json: &str) -> Result<Self, Error> {
        interpret(path, Report::parse(json).map_err(Error::Parse)?)
    }
}

/// Decides whether `report` describes a media file, and if it doesn't,
/// which [`Error`] that makes it. MediaInfo reports on anything at all, so
/// this is where the PDFs and the broken videos are told apart.
fn interpret(path: &Path, report: Report) -> Result<Analysis, Error> {
    let general = report.general();
    let truncation = general.and_then(Track::truncation);

    if report.is_media() {
        let warning = truncation
            .filter(|truncation| truncation.is_significant())
            .map(|truncation| truncation.to_string());
        return Ok(Analysis { report, warning });
    }

    let format = general.and_then(Track::format).map(str::to_string);
    let misnamed = general.is_some_and(|general| general.extra("FileExtension_Invalid").is_some());
    let kind = file_kind::of(path);

    Err(match (file_kind::extension(path), format) {
        (extension, contents) if kind == FileKind::Unknown => Error::NotMedia {
            // "MediaInfo recognizes it as PDF" adds nothing to ".pdf".
            contents: contents.filter(|contents| {
                extension
                    .as_ref()
                    .is_none_or(|extension| !contents.eq_ignore_ascii_case(extension))
            }),
            extension,
        },
        (Some(extension), Some(contents)) if misnamed => Error::Mislabelled {
            extension,
            contents,
        },
        // The right kind of file, so the trouble is with what's in it.
        (_, Some(_)) if truncation.is_none() => Error::NoTracks,
        _ => Error::Damaged {
            kind,
            detail: match truncation {
                Some(truncation) => truncation.to_string(),
                None => "Nothing in it could be recognized.".to_string(),
            },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(tracks: Value) -> Report {
        Report::parse(&json!({ "media": { "track": tracks } }).to_string())
            .expect("test report should deserialize")
    }

    fn track(fields: Value) -> Track {
        serde_json::from_value(fields).expect("test track should deserialize")
    }

    fn error(name: &str, tracks: Value) -> Error {
        interpret(Path::new(name), report(tracks)).expect_err("should be rejected")
    }

    #[test]
    fn a_file_that_could_not_be_opened_has_no_tracks() {
        let report = Report::parse(r#"{ "media": null }"#).unwrap();
        assert!(report.general().is_none());
        assert!(!report.is_media());
    }

    #[test]
    fn unfamiliar_track_kinds_are_tolerated() {
        let report = report(json!([{ "@type": "Hologram", "Format": "?" }]));
        assert_eq!(report.tracks_of(TrackKind::Other).count(), 1);
    }

    #[test]
    fn names_codecs_the_way_people_know_them() {
        let codec = |fields| track(fields).codec().unwrap();
        assert_eq!(
            codec(json!({ "@type": "Video", "Format": "AVC", "Format_Profile": "High" })),
            "H.264 (AVC)"
        );
        assert_eq!(
            codec(json!({
                "@type": "Audio", "Format": "MPEG Audio", "Format_Profile": "Layer 3",
            })),
            "MP3"
        );
        assert_eq!(
            codec(json!({ "@type": "Audio", "Format": "AAC", "Format_String": "AAC LC" })),
            "AAC LC"
        );
        assert_eq!(
            codec(json!({
                "@type": "Audio", "Format": "AC-3", "Format_String": "AC-3",
                "Format_Commercial_IfAny": "Dolby Digital",
            })),
            "AC-3 (Dolby Digital)"
        );
    }

    #[test]
    fn reads_the_first_known_number_of_a_two_in_one_track() {
        let track = track(json!({
            "@type": "Audio", "BitRate": "Unknown / 1509000", "Channels": "8 / 6", "Width": "N/A",
        }));
        assert_eq!(track.bitrate_bps(), Some(1_509_000.0));
        assert_eq!(track.number("Channels"), Some(8.0));
        assert_eq!(track.number("Width"), None);
        assert_eq!(track.number("Height"), None);
    }

    #[test]
    fn describes_speaker_layouts() {
        let channels = |count: &str, layout: Option<&str>| {
            track(json!({ "@type": "Audio", "Channels": count, "ChannelLayout": layout }))
                .channels()
                .unwrap()
        };
        assert_eq!(channels("1", Some("M")), "Mono");
        assert_eq!(channels("2", Some("L R")), "Stereo");
        assert_eq!(channels("2", None), "Stereo");
        assert_eq!(channels("6", Some("L R C LFE Ls Rs")), "5.1");
        assert_eq!(channels("8", Some("L R C LFE Ls Rs Lb Rb")), "7.1");
        assert_eq!(channels("4", Some("L R Ls Rs")), "4.0");
        assert_eq!(channels("6", None), "6 channels");
    }

    #[test]
    fn names_the_kinds_of_hdr() {
        let hdr = |fields: Value| {
            let mut fields = fields;
            fields["@type"] = "Video".into();
            track(fields).hdr()
        };
        assert_eq!(
            hdr(json!({
                "HDR_Format": "SMPTE ST 2086", "HDR_Format_Compatibility": "HDR10",
                "transfer_characteristics": "PQ",
            })),
            Some("HDR10".into())
        );
        assert_eq!(
            hdr(json!({
                "HDR_Format": "SMPTE ST 2094 App 4", "transfer_characteristics": "PQ",
            })),
            Some("HDR10+".into())
        );
        // What an iPhone records.
        assert_eq!(
            hdr(json!({
                "HDR_Format": "Dolby Vision",
                "HDR_Format_String": "Dolby Vision, Version 1.0, Profile 8.4, dvhe.08.04, \
                                      BL+RPU, no metadata compression, HLG compatible",
                "HDR_Format_Compatibility": "HLG",
                "transfer_characteristics": "HLG",
            })),
            Some("Dolby Vision profile 8.4, HLG".into())
        );
        assert_eq!(
            hdr(json!({
                "HDR_Format": "Dolby Vision / SMPTE ST 2086",
                "HDR_Format_Compatibility": "Blu-ray / HDR10",
            })),
            Some("Dolby Vision, HDR10".into())
        );
        assert_eq!(
            hdr(json!({ "transfer_characteristics": "HLG" })),
            Some("HLG".into())
        );
        assert_eq!(
            hdr(json!({ "transfer_characteristics": "PQ" })),
            Some("PQ".into())
        );
        assert_eq!(hdr(json!({ "transfer_characteristics": "BT.709" })), None);
        assert_eq!(hdr(json!({})), None);
    }

    #[test]
    fn shortens_hdr_to_its_best_kind() {
        let video = track(json!({
            "@type": "Video", "HDR_Format": "Dolby Vision / SMPTE ST 2086",
            "HDR_Format_String": "Dolby Vision, Version 1.0, Profile 8.1, dvhe.08.06",
            "HDR_Format_Compatibility": "HDR10 / HDR10",
        }));
        assert_eq!(video.hdr().unwrap(), "Dolby Vision profile 8.1, HDR10");
        assert_eq!(video.short_hdr().unwrap(), "Dolby Vision");
    }

    #[test]
    fn names_common_resolutions() {
        let name = |width: &str, height: &str, scan: &str| {
            track(json!({
                "@type": "Video", "Width": width, "Height": height, "ScanType": scan,
            }))
            .short_resolution()
            .unwrap()
        };
        assert_eq!(name("3840", "1600", "Progressive"), "4K");
        assert_eq!(name("1920", "1080", "Progressive"), "1080p");
        assert_eq!(name("1920", "1080", "Interlaced"), "1080i");
        // A phone held upright.
        assert_eq!(name("1080", "1920", "Progressive"), "1080p");
        assert_eq!(name("720", "576", "Interlaced"), "720 x 576");
    }

    #[test]
    fn describes_color_without_repeating_itself() {
        let color = |primaries: Option<&str>, transfer: Option<&str>| {
            track(json!({
                "@type": "Video", "colour_primaries": primaries,
                "transfer_characteristics": transfer, "colour_range": "Limited",
            }))
            .color()
        };
        assert_eq!(
            color(Some("BT.2020"), Some("PQ")).unwrap(),
            "BT.2020, PQ, limited range"
        );
        assert_eq!(
            color(Some("BT.709"), Some("BT.709")).unwrap(),
            "BT.709, limited range"
        );
        assert_eq!(color(None, None), None);
    }

    #[test]
    fn describes_hdr_brightness() {
        let video = track(json!({
            "@type": "Video",
            "MasteringDisplay_ColorPrimaries": "Display P3",
            "MasteringDisplay_Luminance_Min": "0.0050",
            "MasteringDisplay_Luminance_Max": "1000",
            "MaxCLL": "812", "MaxFALL": "0",
        }));
        assert_eq!(
            video.mastering_display().unwrap(),
            "Display P3, 0.005 to 1000 nits"
        );
        assert_eq!(video.peak_brightness().unwrap(), "812 nits");
    }

    #[test]
    fn chapters_run_until_the_next_one_starts() {
        let report = report(json!([
            { "@type": "General", "Duration": "120.5" },
            { "@type": "Menu", "extra": {
                "_00_01_00_000": "en:Part two: the end",
                "_00_00_00_000": "Intro",
                "Menu_For": "1,2",
            }},
            { "@type": "Menu", "extra": { "_00_00_00_000": "Intro again" } },
        ]));
        let chapter = |start_secs, end_secs, title: &str| Chapter {
            start_secs,
            end_secs: Some(end_secs),
            title: Some(title.to_string()),
        };
        assert_eq!(
            report.chapters(),
            [
                chapter(0.0, 60.0, "Intro"),
                chapter(60.0, 120.5, "Part two: the end"),
            ]
        );
    }

    #[test]
    fn a_broadcast_programme_list_is_not_a_list_of_chapters() {
        let report = report(json!([
            { "@type": "Menu", "extra": { "pointer_field": "0", "section_length": "23" } },
        ]));
        assert!(report.chapters().is_empty());
    }

    #[test]
    fn parses_chapter_times() {
        assert_eq!(parse_chapter_start("_01_02_03_500"), Some(3723.5));
        assert_eq!(parse_chapter_start("_01_02_03"), None);
        assert_eq!(parse_chapter_start("Menu_For"), None);
    }

    /// What MediaInfo says of an MP4 whose download stopped partway.
    fn truncated(actual: u64, expected: &str) -> Value {
        json!({
            "@type": "General", "Format": "MPEG-4",
            "extra": {
                "IsTruncated": "Yes",
                "ConformanceErrors": [{ "MPEG4_": [{ "GeneralCompliance": format!(
                    "File size is less than expected size \
                     (actual {actual}, expected {expected}, offset 0x30)"
                )}]}],
            },
        })
    }

    #[test]
    fn says_how_much_of_a_damaged_file_is_left() {
        let error = error("holiday.mp4", json!([truncated(300_000, "682020")]));
        assert_eq!(error.headline(), "This video file is damaged.");
        assert_eq!(
            error.detail().unwrap(),
            "Only about 44% of it is here. \
             It was probably cut short while downloading or copying."
        );
    }

    #[test]
    fn warns_about_a_file_that_is_cut_short_but_still_readable() {
        let warning = |actual| {
            let tracks = json!([truncated(actual, ">=167290"), { "@type": "Video" }]);
            interpret(Path::new("clip.mkv"), report(tracks))
                .unwrap()
                .warning
        };
        assert!(warning(90_000).unwrap().starts_with("Only about 54%"));
        // A few bytes short isn't worth alarming anyone over.
        assert_eq!(warning(167_200), None);
    }

    #[test]
    fn a_truncation_of_unknown_size_still_counts() {
        let general = track(json!({ "@type": "General", "extra": { "IsTruncated": "Yes" } }));
        let truncation = general.truncation().unwrap();
        assert!(truncation.is_significant());
        assert!(
            truncation
                .to_string()
                .starts_with("The end of it is missing.")
        );
    }

    #[test]
    fn blames_the_contents_of_a_file_that_should_have_been_readable() {
        // Random bytes: MediaInfo can't put a name to them.
        let error = error("song.mp3", json!([{ "@type": "General" }]));
        assert_eq!(error.headline(), "This audio file is damaged.");
    }

    #[test]
    fn blames_the_file_type_when_the_name_never_promised_media() {
        let pdf = json!([
            { "@type": "General", "Format": "PDF" },
            { "@type": "Text", "Format": "PDF" },
        ]);
        let error = error("paper.pdf", pdf);
        assert_eq!(
            error.headline(),
            "Unsupported file type: .pdf isn't video or audio."
        );
        assert_eq!(error.detail(), None);
    }

    #[test]
    fn sees_through_a_misleading_name() {
        let pdf = json!([
            { "@type": "General", "Format": "PDF", "extra": { "FileExtension_Invalid": "pdf" } },
            { "@type": "Text", "Format": "PDF" },
        ]);
        let error = error("movie.mp4", pdf);
        assert_eq!(
            error.headline(),
            "This file is named .mp4, but it isn't one."
        );
        assert_eq!(
            error.detail().unwrap(),
            "MediaInfo recognizes it as PDF, which isn't video or audio."
        );
    }

    #[test]
    fn an_intact_container_can_simply_be_empty() {
        let error = error(
            "nothing.mkv",
            json!([{ "@type": "General", "Format": "Matroska" }]),
        );
        assert!(matches!(error, Error::NoTracks));
    }
}
