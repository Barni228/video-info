//! Loading the MediaInfo library and calling its C API.
//!
//! Everything `unsafe` about MediaInfo lives here. The library is loaded
//! at runtime rather than linked, so building needs nothing installed, and
//! a missing copy is an error message instead of an app that won't start.

use std::env;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use libloading::Library;

#[cfg(target_os = "macos")]
const LIBRARY_NAME: &str = "libmediainfo.0.dylib";
#[cfg(windows)]
const LIBRARY_NAME: &str = "MediaInfo.dll";
#[cfg(not(any(target_os = "macos", windows)))]
const LIBRARY_NAME: &str = "libmediainfo.so.0";

/// C's `wchar_t`, which every string crossing this API is made of: UTF-16
/// on Windows, UTF-32 everywhere else.
#[cfg(windows)]
type WideChar = u16;
#[cfg(not(windows))]
type WideChar = u32;

type Handle = *mut c_void;

// "system" is `__stdcall` on Windows and the plain C convention elsewhere,
// which is how MediaInfoDLL.h declares these.
type NewFn = unsafe extern "system" fn() -> Handle;
type DeleteFn = unsafe extern "system" fn(Handle);
type OpenFn = unsafe extern "system" fn(Handle, *const WideChar) -> usize;
type InformFn = unsafe extern "system" fn(Handle, usize) -> *const WideChar;
type OptionFn =
    unsafe extern "system" fn(Handle, *const WideChar, *const WideChar) -> *const WideChar;

struct MediaInfo {
    new: NewFn,
    delete: DeleteFn,
    open: OpenFn,
    inform: InformFn,
    /// Keeps the functions above valid: they point into the library.
    _library: Library,
}

/// Why [`read`] has nothing to return.
#[derive(Debug)]
pub enum Error {
    /// The library itself is missing or unusable.
    Load(String),
    /// The library is fine, but couldn't open this file.
    Open,
}

/// Analyzes the file at `path` and returns MediaInfo's report as JSON.
///
/// Files are read one at a time, whatever thread they come from: reading
/// several at once makes the library fail on some of them now and then,
/// even though each has an object of its own.
pub fn read(path: &Path) -> Result<String, Error> {
    static LIBRARY: OnceLock<Result<Mutex<MediaInfo>, String>> = OnceLock::new();
    let library = LIBRARY
        .get_or_init(|| MediaInfo::load().map(Mutex::new))
        .as_ref()
        .map_err(|reason| Error::Load(reason.clone()))?;
    // Nothing in MediaInfo changes while it is locked, so a panic on
    // another thread can't have left it half-updated.
    let library = library.lock().unwrap_or_else(PoisonError::into_inner);
    library.read(path)
}

impl MediaInfo {
    fn load() -> Result<Self, String> {
        let path = candidates()
            .into_iter()
            .find(|path| path.is_file())
            .ok_or_else(|| format!("{LIBRARY_NAME} not found"))?;

        // SAFETY: this is the MediaInfo library, by name and by location,
        // and the signatures match its MediaInfoDLL.h. The pointers are
        // kept together with the library they came from.
        unsafe {
            let library = Library::new(&path).map_err(|err| err.to_string())?;
            let symbol_error = |err: libloading::Error| err.to_string();
            let option = *library
                .get::<OptionFn>(b"MediaInfo_Option\0")
                .map_err(symbol_error)?;
            let media_info = Self {
                new: *library.get(b"MediaInfo_New\0").map_err(symbol_error)?,
                delete: *library.get(b"MediaInfo_Delete\0").map_err(symbol_error)?,
                open: *library.get(b"MediaInfo_Open\0").map_err(symbol_error)?,
                inform: *library.get(b"MediaInfo_Inform\0").map_err(symbol_error)?,
                _library: library,
            };

            // Without a handle these apply to every object made later.
            // "Complete" adds the readable forms of each value, such as
            // `Language_String`.
            for (name, value) in [("Output", "JSON"), ("Complete", "1")] {
                option(
                    std::ptr::null_mut(),
                    wide(name).as_ptr(),
                    wide(value).as_ptr(),
                );
            }
            Ok(media_info)
        }
    }

    fn read(&self, path: &Path) -> Result<String, Error> {
        /// Deletes the object however `read` is left.
        struct Object<'a>(&'a MediaInfo, Handle);
        impl Drop for Object<'_> {
            fn drop(&mut self) {
                // SAFETY: made by `new` below, and deleted only here.
                unsafe { (self.0.delete)(self.1) }
            }
        }

        // SAFETY: the handle stays alive until `object` is dropped, and the
        // string `inform` returns belongs to it, so it is copied first.
        unsafe {
            let object = Object(self, (self.new)());
            if (self.open)(object.1, wide_path(path).as_ptr()) == 0 {
                return Err(Error::Open);
            }
            Ok(from_wide((self.inform)(object.1, 0)))
        }
    }
}

/// Where the library might be, best first.
///
/// Always full paths, never the bare name: Windows would look for that in
/// the current folder too, which is wherever the opened video happens to
/// be.
fn candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();

    if let Some(dir) = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        // Put there by `cargo packager` (see Cargo.toml).
        paths.push(dir.join(LIBRARY_NAME));
        #[cfg(target_os = "macos")]
        paths.push(dir.join("../Frameworks").join(LIBRARY_NAME));

        // `cargo run`: the program is in target/<profile>, and the copy to
        // be packaged is in binaries/.
        if let Some(target) = dir.parent()
            && target.ends_with("target")
        {
            paths.push(target.with_file_name("binaries").join(LIBRARY_NAME));
        }
    }

    // A copy installed with Homebrew, for building from source.
    #[cfg(target_os = "macos")]
    for dir in ["/opt/homebrew/lib", "/usr/local/lib"] {
        paths.push(Path::new(dir).join(LIBRARY_NAME));
    }

    paths
}

/// `text` as a null-terminated wide string.
#[cfg(windows)]
fn wide(text: &str) -> Vec<WideChar> {
    text.encode_utf16().chain([0]).collect()
}
#[cfg(not(windows))]
fn wide(text: &str) -> Vec<WideChar> {
    text.chars().map(u32::from).chain([0]).collect()
}

#[cfg(windows)]
fn wide_path(path: &Path) -> Vec<WideChar> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}
#[cfg(not(windows))]
fn wide_path(path: &Path) -> Vec<WideChar> {
    wide(&path.to_string_lossy())
}

/// Copies a null-terminated wide string.
///
/// # Safety
///
/// `text` must be null, or point to a null-terminated wide string.
unsafe fn from_wide(text: *const WideChar) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: promised by the caller.
    let chars = unsafe {
        let length = (0..).take_while(|&i| *text.add(i) != 0).count();
        std::slice::from_raw_parts(text, length)
    };

    #[cfg(windows)]
    return String::from_utf16_lossy(chars);
    #[cfg(not(windows))]
    return chars
        .iter()
        .map(|&c| char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_strings_survive_a_round_trip() {
        for text in ["", "clip.mp4", "Привіт – 日本 😀.mkv"] {
            let wide = wide(text);
            assert_eq!(wide.last(), Some(&0));
            // SAFETY: `wide` always null-terminates.
            assert_eq!(unsafe { from_wide(wide.as_ptr()) }, text);
        }
    }

    #[test]
    fn a_null_string_is_empty() {
        // SAFETY: null is allowed.
        assert_eq!(unsafe { from_wide(std::ptr::null()) }, "");
    }

    #[test]
    fn only_looks_for_the_library_in_known_places() {
        assert!(candidates().iter().all(|path| path.is_absolute()));
    }
}
