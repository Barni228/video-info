# Video Info

A small, modern alternative to the MediaInfo app. Video Info is a lightweight
desktop app that shows you the technical metadata of a video or audio
file: container format, video/audio/subtitle codecs, resolution, bitrate,
frame rate, duration, file size, and chapters.

It's cross-platform (macOS and Windows), built in Rust with
[Slint](https://slint.rs/) for the UI, and uses the
[MediaInfo](https://mediaarea.net/en/MediaInfo) library under the hood
to read the file.

<img width="640" alt="Video Info showing the details of a 4K video" src="docs/screenshot.png">

There is also a [web version](#web-version): drop a file on the page and
see the same details, with nothing to install and nothing uploaded.

## Features

- Drop a file anywhere on the window, or open one with `Cmd`/`Ctrl` + `O`
- The essentials in one line — resolution, codec, HDR, sound, length and
  size — with the details grouped below
- Registers as an "Open With" handler for common video files (mp4, mkv,
  mov, avi, webm, m4v, mpg, mpeg, flv, wmv, gif) and audio files (mp3,
  wav, flac, aac, m4a, ogg, opus, wma, aiff)
- Container, video/audio/subtitle stream, and chapter details
- Every audio track, with its language and title
- HDR: Dolby Vision, HDR10+, HDR10 or HLG, along with the color standard
  and how bright the picture gets
- How the file was made, as far as it says: the program, the encoder, and
  the phone or camera. For x264 and x265 also the quality (CRF, which
  HandBrake calls RF) or bitrate asked for, the preset, and every other
  setting
- Shows only what's relevant to the file at hand — an audio file isn't
  asked about subtitles, a GIF isn't asked about its sound track, and
  album art is reported as cover art rather than as a video track
- Clear errors when a file can't be read: an unsupported file type, a
  damaged video, a folder, or an empty file each say so plainly
- Notices a file that was cut short, and roughly how much of it is there,
  even when it still plays
- Click any value to copy it, or copy the whole report at once. There is
  a raw text view too (`R`)
- Light, Dark, and System themes (System = automatically decide)
- Zoom controls (`Cmd`/`Ctrl` `+`/`-`/`0`) to scale the UI
- Tells you when a new release is out (it never installs anything
  itself — see [Updates](#updates))
- Analysis runs in the background so the UI never blocks

## Requirements

None for released builds: they bundle the MediaInfo library. If you build
from source, you need to get it yourself — see
[Building from source](#building-from-source).

## Installation

Download the latest build for your platform from the
[GitHub Releases](../../releases) page: the `.dmg` for macOS, or the
`-setup.exe` for Windows. There is also a `-portable.zip` for Windows that
needs no installing. Extract all of it, and keep `MediaInfo.dll` next to
the app.

> **macOS builds are Apple Silicon only.** The released `.dmg` won't run
> on an Intel Mac. Build from source on an Intel machine instead (see
> [Building from source](#building-from-source)).

### "App is damaged and can't be opened" (downloaded builds)

The `.dmg`/`.app` files on GitHub Releases aren't signed with a paid Apple
Developer ID or notarized by Apple. macOS adds `com.apple.quarantine` to
browser downloads, so Gatekeeper may show "is damaged and can't be opened".
The app isn't actually broken.

To run it anyway:

```sh
xattr -cr "/Applications/Video Info.app"
```

(or wherever you moved it), then open it normally.

## Settings

Open the Settings window from the View menu, or with `Cmd`/`Ctrl` + `,`.
Every change applies and saves immediately — there's no OK button — and
each setting shows a reset arrow once it differs from its default.

| Setting           | Options                            | Default |
| ----------------- | ---------------------------------- | ------- |
| Default font size | 12–24 px                           | 16 px   |
| Theme             | System, Light, Dark                | System  |
| Check for updates | Every launch, Daily, Weekly, Never | Daily   |
| Always on top     | on/off                             | off     |

Settings are stored in `settings.json`, under
`%APPDATA%\Video Info` on Windows and
`~/Library/Application Support/Video Info` on macOS.

## Updates

Video Info can check whether a newer release exists and show a notice
with a link to it. That's all it does: nothing is ever downloaded or
installed automatically, because the app ships unsigned.

The check asks the GitHub releases API for this repository and sends
nothing about you or your files. Set **Check for updates** to **Never**
to switch it off entirely.

## Web version

A page that does the same in any modern browser, phones included. The file
is read right there by MediaInfo's WebAssembly build, so it never leaves
your computer, and only the parts that matter are read, so size is no
problem.

It shows the same details as the desktop app, with one exception: chapters
that an MP4 or MOV file stores only as a QuickTime chapter track are
missing. The theme follows the system's, and there are no other settings.

To run it from source:

1. Install [Trunk](https://trunkrs.dev/) and the WebAssembly target:
   ```sh
   cargo install trunk --locked
   rustup target add wasm32-unknown-unknown
   ```
2. Put `MediaInfoWasm.js` and `MediaInfoWasm.wasm` in `binaries`. They are
   in the "JavaScript" download at
   [mediaarea.net](https://mediaarea.net/en/MediaInfo/Download);
   [web.yml](.github/workflows/web.yml) has the exact link.
3. Start it, and open the address it prints:
   ```sh
   cd web
   trunk serve
   ```

`trunk build --release` puts the finished page in `web/dist`. It is only
static files, and works on any web host. Every push to `main` that changes
it publishes it to GitHub Pages, as long as its tests pass. That has to be
turned on once in the repository's settings (Pages > Source > GitHub
Actions).

## Building from source

1. Install Rust via the [getting-started guide](https://www.rust-lang.org/learn/get-started).
2. Clone this repository and change into it.
3. Get the MediaInfo library, which is loaded when the app runs. Either
   put it in a `binaries` folder in the repository, which packaging needs
   too:

   - macOS: `binaries/libmediainfo.0.dylib`
   - Windows: `binaries/MediaInfo.dll`

   Both are in the "DLL" downloads at
   [mediaarea.net](https://mediaarea.net/en/MediaInfo/Download);
   [release.yml](.github/workflows/release.yml) has the exact links. Or,
   on macOS, `brew install libmediainfo` is enough to run the app.
4. Build and run:
   ```sh
   cargo run --release
   ```
5. To package a `.dmg` or an installer, with the library in `binaries`:
   ```sh
   cargo install cargo-packager --locked
   cargo packager --release
   ```

## License

Video Info is [MIT](LICENSE) licensed. Released builds bundle the
MediaInfo library, which has [a license of its own](licenses/MediaInfo.txt)
(BSD 2-Clause).
