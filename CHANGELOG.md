# Changelog

## 0.3.0 — unreleased

- Animated PNG (APNG) and WebP play like GIFs: `lbf-imaging` feature `anim` (pure-Rust `png` and `image-webp`
  decoders; APNG blend source/over and dispose none/background/previous composed here, WebP composed by the decoder).
  WebP stills also open without the Windows WebP extension (decoded in Rust, scaled with WIC).
- Smooth panning (ADR-007): an image drawn twice in a row at the same reduced scale gets a pre-scaled copy, so later
  frames are 1:1 copies — 6000 × 4000 JPEG dragged in a 1268 × 922 window: 30.5 → 2.1 ms per frame (median).
  `LBF_VIEW_PRESCALE=0` turns it off, `LBF_VIEW_DRAWLOG=<file>` logs frame times.
- Right-click menu with every keyboard command (keys shown).
- Default-app onboarding (`lbf-shell::defaults`): "Make LBF View your photo viewer…" on the empty screen and in the
  menu registers capabilities per user and opens Settings → Default apps; "Remove from Windows' app lists" undoes it.
  Hidden in portable mode or once chosen; follows the exe if it moves. `LBF_VIEW_OFFER=1` shows it in test builds.
- The empty-screen hint is centred on two lines and reads right-to-left in Persian (the canvas window is not mirrored).

## 0.2.0 — unreleased

- Animated GIFs: `lbf-imaging::decode_frames` composes frames (logical screen, offsets, premultiplied "over",
  disposal 2 and 3, browser-style 100 ms for 0–1 delays; capped at 192 MB of frames); playback on a timer, P to
  pause, comma/period to step.
- Comic mode (C) with two pages fitted together, R for right-to-left reading (arrow keys follow the direction).
- Webtoon mode (W): sizes read from headers on a worker, pictures decoded at strip width (`lbf-imaging::decode_box`,
  up to 16384 px tall) only around the viewport, scrolling by wheel, keys and dragging; the current index follows
  the middle of the window. The mode is remembered.
- The canvas draws several bitmaps per frame (cached per image, dropped when images are released).

## 0.1.0 — unreleased

- WIC decoding on a worker thread (EXIF orientation, size cap), Direct2D software rendering with high-quality cubic scaling.
- Folder navigation in natural order with prefetching of neighbours; zoom at cursor, pan, fit/100%, full screen.
- Delete to Recycle Bin, copy file, open dialog, drag-and-drop, window position remembered.
- English and Persian UI.
