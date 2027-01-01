# LBF View

**Instant image viewer for Windows** — part of [LBF Tools](https://github.com/LBF-Tools).

[فارسی](README.fa.md)

- Opens in ~20 ms: no splash screen, no preloading at boot, no AI, no account.
- Every format Windows has a codec for: JPEG, PNG, GIF, BMP, TIFF, ICO, JPEG XR — plus HEIC, AVIF and camera RAW when their Windows extensions are installed. WebP opens even without the Windows extension. EXIF orientation applied.
- **← →** (or mouse back/forward) through the folder in natural order; the next and previous images are decoded in the background, so stepping is instant.
- **Mouse wheel** zooms at the cursor, **drag** pans (smoothly, even across a 6000 × 4000 photo), **double-click** toggles 100% / fit, **0** fit, **1** 100%, **+ / −** zoom.
- **Animated GIF, PNG (APNG) and WebP** play (frames composed like a browser does: offsets, transparency, disposal); **P** pauses,
  **, / .** step frame by frame.
- **Comic books:** opens **CBZ, CB7 and CBT** (and plain ZIP, 7z and TAR) directly, without unpacking anything to disk.
  Each book reopens **at the page you left it**, in the mode and reading direction you used. RAR (CBR) is not
  supported: its decoder is not free software.
- **Comic mode (C):** two facing pages fitted to the window; a book's cover and double-width pages stand alone. **R**
  switches to right-to-left reading (manga, Persian comics), where **←** goes forward.
- **Webtoon mode (W):** the whole folder or book as one continuous vertical strip, fitted to the width — scroll with the
  wheel, arrows, Page Up/Down, Space or by dragging; only the pictures near the screen are kept in memory.
- **True colours:** pictures with their own colour profile (Display P3, Adobe RGB, CMYK…) are converted to your
  screen's profile, and follow the window from one monitor to another. Ordinary sRGB pictures cost nothing extra.
- **F11 / F** full screen, **Delete** sends to the Recycle Bin, **Ctrl+C** copies the file, **Ctrl+O** opens, drag-and-drop.
- **Right-click** for a menu with all of the above and their keys.
- **Make LBF View your photo viewer…** (on the start screen and in the menu) lists LBF View in Windows' *Default apps*
  and *Open with* for every image type, then opens Settings so you choose — Windows does not let apps change defaults
  silently. *Remove LBF View from Windows' app lists* undoes it (per user, nothing system-wide).
- English and Persian UI, light/dark background.

| Measured (release, x64) | LBF View | Budget |
|---|---|---|
| Start → window | ~20 ms | ≤ 100 ms |
| Idle private memory (no image) | ~12.5 MB | ≤ 30 MB |
| Program size | ~2.1 MB | ≤ 5 MB |
| Colour conversion of a 24-megapixel photo | ~65 ms | — |
| One frame while panning a 6000 × 4000 photo | ~2 ms (was ~30 ms) | — |

Rendering uses Direct2D's software renderer on purpose: the GPU driver would add ~37 MB to every viewer window. Once
the zoom holds still, a copy at screen size is drawn once, so panning only copies pixels.

## Install

Portable: download the zip from [Releases](https://github.com/LBF-Tools/lbf-view/releases), extract it anywhere and run
`lbfview.exe`. The program is not signed yet, so Windows SmartScreen may warn on first start; `SHA256SUMS` on the release
page lets you check the download.

## Uninstall

1. If you made it your photo viewer: in the menu, choose **Remove LBF View from Windows' app lists**.
2. Close the program and delete the folder you extracted it to.
3. To delete your settings and data too, delete `%APPDATA%\LBF\view` and `%LOCALAPPDATA%\LBF\view`, as far as they exist.

With a file named `portable` next to the program, its data is in the `data` folder there instead. Preferences shared by all LBF
tools are in `%APPDATA%\LBF\common.toml`.

[Code signing policy](https://github.com/LBF-Tools/.github/blob/main/CODE_SIGNING.md) · [Privacy](https://github.com/LBF-Tools/.github/blob/main/PRIVACY.md)

## Data

`%APPDATA%\LBF\view\settings.toml`: window position, modes, and the names and reading positions of the last 200 comic
books (delete the `[[books]]` entries to forget them). `color = false` turns colour conversion off.

Planned: bookmarks in books, books with a password, basic edits.

MIT License.
