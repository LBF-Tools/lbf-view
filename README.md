# LBF View

**Instant image viewer for Windows** — part of [LBF Tools](https://github.com/LBF-Tools).

[فارسی](README.fa.md)

- Opens in ~20 ms: no splash screen, no preloading at boot, no AI, no account.
- Every format Windows has a codec for: JPEG, PNG, GIF, BMP, TIFF, ICO, JPEG XR — plus HEIC, AVIF and camera RAW when their Windows extensions are installed. WebP opens even without the Windows extension. EXIF orientation applied.
- **← →** (or mouse back/forward) through the folder in natural order; the next and previous images are decoded in the background, so stepping is instant.
- **Mouse wheel** zooms at the cursor, **drag** pans (smoothly, even across a 6000 × 4000 photo), **double-click** toggles 100% / fit, **0** fit, **1** 100%, **+ / −** zoom.
- **Animated GIF, PNG (APNG) and WebP** play (frames composed like a browser does: offsets, transparency, disposal); **P** pauses,
  **, / .** step frame by frame.
- **Comic mode (C):** two pages side by side, fitted to the window, two pages per step; **R** switches to
  right-to-left reading (manga, Persian comics), where **←** goes forward.
- **Webtoon mode (W):** the whole folder as one continuous vertical strip, fitted to the width — scroll with the wheel,
  arrows, Page Up/Down, Space or by dragging; only the pictures near the screen are kept in memory.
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
| Program size | ~1.2 MB | ≤ 5 MB |
| One frame while panning a 6000 × 4000 photo | ~2 ms (was ~30 ms) | — |

Rendering uses Direct2D's software renderer on purpose: the GPU driver would add ~37 MB to every viewer window. Once
the zoom holds still, a copy at screen size is drawn once, so panning only copies pixels.

Planned: comic archives (CBZ/CB7), colour management, basic edits.

MIT License.
