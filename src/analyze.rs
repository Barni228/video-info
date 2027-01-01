//! Analyzing a file on disk: the checks worth making first, then
//! MediaInfo's report on it.

use std::fs::{self, File};
use std::io;
use std::path::Path;

use video_info_core::mediainfo::{Analysis, Error};

use crate::libmediainfo;

/// Analyzes `path` with MediaInfo and returns its report.
pub fn run(path: &Path) -> Result<Analysis, Error> {
    check_readable(path)?;
    let json = libmediainfo::read(path).map_err(|err| match err {
        libmediainfo::Error::Load(reason) => Error::LibraryMissing(reason),
        libmediainfo::Error::Open => Error::Rejected,
    })?;
    Analysis::from_json(path, &json)
}

/// The checks worth making before reading the file, so the everyday
/// mistakes (a folder, a deleted file, an unreadable one) get a precise
/// answer. MediaInfo only ever says that it couldn't open it.
fn check_readable(path: &Path) -> Result<(), Error> {
    let explain = |err: io::Error| match err.kind() {
        io::ErrorKind::NotFound => Error::NotFound,
        io::ErrorKind::PermissionDenied => Error::PermissionDenied,
        _ => Error::Unreadable(err),
    };

    let metadata = fs::metadata(path).map_err(explain)?;
    if metadata.is_dir() {
        return Err(Error::IsDirectory);
    }
    if metadata.len() == 0 {
        return Err(Error::Empty);
    }
    // Being able to see a file doesn't mean being allowed to read it.
    File::open(path).map_err(explain)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_everyday_mistakes_before_reading_anything() {
        assert!(matches!(
            check_readable(Path::new("/no/such/file.mp4")),
            Err(Error::NotFound)
        ));
        assert!(matches!(
            check_readable(Path::new(env!("CARGO_MANIFEST_DIR"))),
            Err(Error::IsDirectory)
        ));
    }
}
