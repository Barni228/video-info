//! Making sense of what encoders leave in the files they make: who they
//! are, and how they were set up.
//!
//! Only x264 and x265 write down all of their settings. Most others leave
//! a name at best, so there is often little to go by.

/// How the encoder decided on how many bits to spend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RateControl {
    Lossless,
    /// The same quality throughout: CRF, which HandBrake calls RF. `cap` is
    /// the bitrate it was told to stay under, if any, in bits per second.
    Quality {
        crf: f64,
        cap: Option<f64>,
    },
    /// The same compression throughout.
    Quantizer(f64),
    /// As much as it takes to hit this many bits per second, either on
    /// average or at all times.
    Average {
        bps: f64,
        two_pass: bool,
    },
    Constant {
        bps: f64,
    },
}

/// The settings of x264 or x265, as MediaInfo lists them: `cabac=1 / ref=3
/// / ...`. x265 also has ones without a value: `sao / no-rect`.
#[derive(Debug, Clone, Copy)]
pub struct Settings<'a>(pub &'a str);

impl<'a> Settings<'a> {
    /// The value of a setting. x264 puts underscores in the names where
    /// x265 has hyphens; either way, `name` has hyphens.
    fn get(self, name: &str) -> Option<&'a str> {
        self.0.split(" / ").find_map(|setting| {
            let (key, value) = setting.split_once('=').unwrap_or((setting, ""));
            (key.replace('_', "-") == name).then_some(value)
        })
    }

    fn number(self, name: &str) -> Option<f64> {
        self.get(name)?.parse().ok()
    }

    pub fn rate_control(self) -> Option<RateControl> {
        if self.get("lossless").is_some() {
            return Some(RateControl::Lossless);
        }
        let bps = |name| self.number(name).map(|kilobits| kilobits * 1000.0);
        Some(match self.get("rc")? {
            "crf" => RateControl::Quality {
                crf: self.number("crf")?,
                cap: bps("vbv-maxrate").filter(|&cap| cap > 0.0),
            },
            "cqp" => RateControl::Quantizer(self.number("qp")?),
            "cbr" => RateControl::Constant {
                bps: bps("bitrate")?,
            },
            "abr" => RateControl::Average {
                bps: bps("bitrate")?,
                // x265 only says that it read the first pass's findings.
                two_pass: self.number("stats-read").is_some_and(|pass| pass > 0.0),
            },
            "2pass" => RateControl::Average {
                bps: bps("bitrate")?,
                two_pass: true,
            },
            _ => return None,
        })
    }

    /// The preset these settings belong to.
    ///
    /// Encoders don't write its name down, only the settings it stands for,
    /// so this looks for the ones that tell the presets apart. Anything
    /// that isn't an exact match is `None` rather than a guess.
    pub fn preset(self, encoder: &str, version: &str) -> Option<&'static str> {
        let find = |names: &[&str], presets: &[Preset]| {
            let values: Option<Vec<&str>> = names.iter().map(|name| self.get(name)).collect();
            let values = values?.join(" ");
            let preset = presets.iter().find(|(_, settings)| *settings == values);
            preset.map(|&(name, _)| name)
        };

        match encoder {
            "x264" => find(X264_SETTINGS, X264_PRESETS),
            "x265" => {
                let major: u32 = version.split('.').next()?.parse().ok()?;
                // What used to be "veryslow" is now "slower".
                let changed = if major < 3 {
                    X265_PRESETS_BEFORE_3
                } else {
                    X265_PRESETS_SINCE_3
                };
                find(X265_SETTINGS, X265_PRESETS).or_else(|| find(X265_SETTINGS, changed))
            }
            _ => None,
        }
    }
}

/// A preset's name, and the values it gives to the settings that set it
/// apart.
type Preset = (&'static str, &'static str);

// From x264_param_apply_preset in x264's common/base.c. None of these are
// affected by a tune, or by the limits of an H.264 level.
const X264_SETTINGS: &[&str] = &["me", "subme", "trellis"];
const X264_PRESETS: &[Preset] = &[
    ("ultrafast", "dia 0 0"),
    ("superfast", "dia 1 0"),
    ("veryfast", "hex 2 0"),
    ("faster", "hex 4 1"),
    ("fast", "hex 6 1"),
    ("medium", "hex 7 1"),
    ("slow", "hex 8 2"),
    // Until 2017.
    ("slow", "umh 8 1"),
    ("slower", "umh 9 2"),
    ("veryslow", "umh 10 2"),
    ("placebo", "tesa 11 2"),
];

// From x265_param_default_preset in x265's source/common/param.cpp.
const X265_SETTINGS: &[&str] = &["subme", "rd", "max-merge", "ref", "rc-lookahead"];
const X265_PRESETS: &[Preset] = &[
    ("ultrafast", "0 2 2 1 5"),
    ("superfast", "1 2 2 1 10"),
    ("veryfast", "1 2 2 2 15"),
    ("faster", "2 2 2 2 15"),
    ("fast", "2 2 2 3 15"),
    ("medium", "2 3 3 3 20"),
    // Until 3.1.
    ("medium", "2 3 2 3 20"),
    ("slow", "3 4 3 4 25"),
    ("placebo", "5 6 5 5 60"),
];
const X265_PRESETS_BEFORE_3: &[Preset] = &[("slower", "3 6 3 4 30"), ("veryslow", "4 6 4 5 40")];
const X265_PRESETS_SINCE_3: &[Preset] = &[("slower", "4 6 4 5 40"), ("veryslow", "4 6 5 5 40")];

/// What to call the program that signed itself `name`.
pub fn friendly_name(name: &str) -> String {
    // x265 goes on about how it was built: "x265 4.1:[Mac OS X][clang 16]".
    let name = name.split(":[").next().unwrap_or(name);

    // FFmpeg signs with the name of one of its libraries, followed by that
    // of the encoder if there is one: "Lavc61.19.101 libsvtav1".
    if !name.starts_with("Lavf") && !name.starts_with("Lavc") {
        return name.to_string();
    }
    match name.split_once(' ') {
        Some((_, encoder)) => format!("{encoder} (FFmpeg)"),
        None => format!("FFmpeg ({name})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rate_control() {
        let rate_control = |settings| Settings(settings).rate_control();
        assert_eq!(
            rate_control("rc_lookahead=40 / rc=crf / mbtree=1 / crf=20.0"),
            Some(RateControl::Quality {
                crf: 20.0,
                cap: None
            })
        );
        // x264 and x265 spell the cap differently.
        for settings in [
            "rc=crf / crf=22.5 / vbv_maxrate=3000",
            "no-lossless / rc=crf / crf=22.5 / vbv-maxrate=3000",
        ] {
            assert_eq!(
                rate_control(settings),
                Some(RateControl::Quality {
                    crf: 22.5,
                    cap: Some(3_000_000.0)
                })
            );
        }
        assert_eq!(
            rate_control("rc=cqp / qp=18"),
            Some(RateControl::Quantizer(18.0))
        );
        assert_eq!(
            rate_control("lossless / rc=cqp / qp=4"),
            Some(RateControl::Lossless)
        );
        assert_eq!(
            rate_control("rc=cbr / bitrate=1000"),
            Some(RateControl::Constant { bps: 1_000_000.0 })
        );
        assert_eq!(rate_control("-m j -V 4 -q 3"), None);
    }

    #[test]
    fn tells_one_pass_from_two() {
        let two_pass = |settings| match Settings(settings).rate_control() {
            Some(RateControl::Average { two_pass, .. }) => two_pass,
            other => panic!("not an average: {other:?}"),
        };
        assert!(!two_pass("rc=abr / bitrate=1000"));
        assert!(!two_pass(
            "rc=abr / bitrate=800 / stats-write=0 / stats-read=0"
        ));
        assert!(two_pass("rc=2pass / bitrate=1000"));
        assert!(two_pass(
            "rc=abr / bitrate=800 / stats-write=0 / stats-read=2"
        ));
    }

    #[test]
    fn recognizes_presets() {
        let x264 = |settings| Settings(settings).preset("x264", "core 164 r3108 31e19f9");
        assert_eq!(x264("me=hex / subme=7 / trellis=1"), Some("medium"));
        assert_eq!(x264("me=hex / subme=8 / trellis=2"), Some("slow"));
        // Somebody's own mixture.
        assert_eq!(x264("me=umh / subme=7 / trellis=2"), None);
        assert_eq!(x264("me=hex"), None);
    }

    #[test]
    fn x265_presets_depend_on_its_version() {
        let settings = Settings("ref=5 / rc-lookahead=40 / max-merge=4 / subme=4 / rd=6");
        assert_eq!(settings.preset("x265", "2.9+1-abc"), Some("veryslow"));
        assert_eq!(settings.preset("x265", "4.1+1-1d117be"), Some("slower"));
        assert_eq!(settings.preset("x265", ""), None);
        assert_eq!(settings.preset("SVT-AV1", "3.0"), None);
    }

    #[test]
    fn names_programs_the_way_people_know_them() {
        assert_eq!(
            friendly_name("HandBrake 1.9.0 2024120100"),
            "HandBrake 1.9.0 2024120100"
        );
        assert_eq!(friendly_name("Lavf61.7.100"), "FFmpeg (Lavf61.7.100)");
        assert_eq!(
            friendly_name("Lavc61.19.101 libsvtav1"),
            "libsvtav1 (FFmpeg)"
        );
        assert_eq!(
            friendly_name("x265 4.1+1-1d117be:[Mac OS X][clang 16.0.0][64 bit] 8bit+10bit"),
            "x265 4.1+1-1d117be"
        );
    }
}
