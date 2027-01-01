//! What the desktop app and the web version have in common: making sense
//! of MediaInfo's report on a file, and wording it for people.
//!
//! Nothing here reads files or draws anything, as the two do both of those
//! differently.
//!
//! - [`mediainfo`]: what MediaInfo's JSON says, including what it means
//!   when a file can't be read.
//! - [`encoder`]: what encoders write about themselves into a file.
//! - [`file_kind`]: what a file's name suggests it holds.
//! - [`report`]: turning the report into the rows that are displayed.

pub mod encoder;
pub mod file_kind;
pub mod mediainfo;
pub mod report;
