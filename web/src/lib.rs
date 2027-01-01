//! The Rust side of the web version: turns what worker.js finds out about a
//! file into what the page shows, with the same code as the desktop app.
//!
//! Everything is handed to JavaScript as JSON.

use std::io;
use std::path::Path;

use serde::Serialize;
use video_info_core::file_kind::{AUDIO_EXTENSIONS, VIDEO_EXTENSIONS};
use video_info_core::mediainfo::{Analysis, Error};
use video_info_core::report::{self, Section};
use wasm_bindgen::prelude::wasm_bindgen;

/// Everything the page shows about a file, apart from its name.
#[derive(Debug, Default, Serialize)]
struct View {
    /// The most important facts, in one line.
    summary: String,
    sections: Vec<Section>,
    /// The sections as plain text.
    text: String,
    problem: Option<Problem>,
}

/// What is wrong with the file.
#[derive(Debug, Serialize)]
struct Problem {
    headline: String,
    detail: Option<String>,
    /// Whether it could be read all the same, so that there are sections
    /// to show as well.
    is_warning: bool,
}

/// The [`View`] of a file, given MediaInfo's report on it.
///
/// `size` is a float because that is what JavaScript's numbers are.
#[wasm_bindgen]
pub fn describe(name: &str, size: f64, report: &str) -> String {
    to_json(&view(name, size as u64, report).unwrap_or_else(failure))
}

/// The [`View`] of a file the browser couldn't read. `reason` is the name of
/// the `DOMException` it gave, or "folder".
#[wasm_bindgen]
pub fn describe_failure(reason: &str, message: &str) -> String {
    to_json(&failure(match reason {
        "folder" => Error::IsDirectory,
        "NotFoundError" => Error::NotFound,
        _ => Error::Unreadable(io::Error::other(message)),
    }))
}

/// The [`View`] of a file MediaInfo crashed on.
#[wasm_bindgen]
pub fn describe_crash() -> String {
    to_json(&failure(Error::Rejected))
}

/// What the file picker offers, in the form an `<input>`'s `accept` takes.
#[wasm_bindgen]
pub fn file_types() -> String {
    let extensions = VIDEO_EXTENSIONS.iter().chain(AUDIO_EXTENSIONS);
    let extensions: Vec<String> = extensions.map(|ext| format!(".{ext}")).collect();
    // Phones go by the general types, and know few of the extensions.
    format!("video/*,audio/*,{}", extensions.join(","))
}

fn view(name: &str, size: u64, report: &str) -> Result<View, Error> {
    if size == 0 {
        return Err(Error::Empty);
    }
    let Analysis { report, warning } = Analysis::from_json(Path::new(name), report)?;
    let sections = report::sections(&report, Some(size));
    Ok(View {
        summary: report::summary(&report, Some(size)),
        text: report::as_text(&sections),
        sections,
        problem: warning.map(|warning| Problem {
            headline: Analysis::WARNING_HEADLINE.into(),
            detail: Some(warning),
            is_warning: true,
        }),
    })
}

fn failure(error: Error) -> View {
    View {
        problem: Some(Problem {
            headline: error.headline(),
            detail: error.detail(),
            is_warning: false,
        }),
        ..View::default()
    }
}

fn to_json(view: &View) -> String {
    serde_json::to_string(view).expect("a view is always valid JSON")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn parse(view: &str) -> Value {
        serde_json::from_str(view).unwrap()
    }

    #[test]
    fn describes_a_file() {
        let report = json!({ "media": { "track": [
            { "@type": "General", "Format": "WebM" },
            { "@type": "Video", "Format": "VP9" },
        ]}});
        let view = parse(&describe("clip.webm", 2048.0, &report.to_string()));
        assert_eq!(view["summary"], "VP9 \u{b7} 2 KB");
        assert_eq!(
            view["sections"][0]["rows"][0],
            json!({ "label": "File size", "value": "2 KB" })
        );
        assert_eq!(view["problem"], Value::Null);
    }

    #[test]
    fn says_what_is_wrong_with_a_file() {
        let headline = |view: String| parse(&view)["problem"]["headline"].clone();
        assert_eq!(headline(describe("a.mp4", 0.0, "")), "This file is empty.");
        assert_eq!(
            headline(describe_failure("folder", "")),
            "That's a folder, not a file."
        );
        assert_eq!(
            headline(describe_failure("NotReadableError", "Busy.")),
            "This file can't be opened."
        );
    }

    #[test]
    fn a_cut_short_file_is_shown_along_with_a_warning() {
        let report = json!({ "media": { "track": [
            { "@type": "General", "Format": "WebM", "extra": { "IsTruncated": "Yes" } },
            { "@type": "Video", "Format": "VP9" },
        ]}});
        let view = parse(&describe("clip.webm", 2048.0, &report.to_string()));
        assert_eq!(view["problem"]["is_warning"], true);
        assert_ne!(view["sections"], json!([]));
    }
}
