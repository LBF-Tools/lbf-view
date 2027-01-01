# Changelog

## 0.4.3 — unreleased

- Your place in a comic book and the window are also saved when Windows signs out or restarts.
- Settings survive a power cut; a damaged settings file is kept as `….toml.broken`; and when another program holds the file at
  the start, it is no longer replaced by the standard settings.
- A monitor that is connected or changed while the menu is open is noticed (colours).

## 0.4.2 — 2026-12-30

Fixes from a thorough check of the whole program:

- **Photos with a rotation (most portrait photos from phones) open at once:** a 24-megapixel photo took 42 seconds or more,
  now 0.1. Two rare orientations were swapped. The webtoon strip leaves the right amount of room for such photos.
- **Delete only works on the picture that is on the screen.** While the next one was loading, the old picture and its name
  were still shown, but Delete already went for the next file. Deleting in the webtoon strip no longer mixes up the rest.
- Comic mode with a touchpad: small movements add up to one page instead of turning a page each.
- Pictures with a path of more than 260 characters open; icon files show their largest picture; a path in other capital and
  small letters no longer adds the picture a second time.
- A picture cannot be dragged out of the window any more. A huge picture no longer holds up the next one.
- The title names the picture that is loading or cannot be opened, and the message for files that are no pictures is readable.

## 0.4.1 — 2026-12-30

- Fixed: a picture that finished loading while a menu or dialog was open was lost and stayed at "Loading…".
- Comic books: archives under a wrong extension are recognised, and page names in old encodings are read correctly.

## 0.4.0 — 2026-12-28

- Comic books: CBZ/CB7/CBT (and ZIP/7z/TAR) are read page by page through the new `lbf-archive::Reader`, nothing is
  unpacked to disk; pages in natural order, chapter folders first by name; macOS shadow files skipped; pages over
  256 MB refused. RAR and password-protected books get a clear message.
- Reading position, mode and direction are kept per book (last 200; a finished book starts over).
- Comic mode: a book's cover and double-width pages stand alone; the next and previous pair are prefetched; a page that
  is still loading keeps its place. Requests the reader has moved past are skipped.
- Colour management: ICC profile or EXIF Adobe RGB → the profile of the monitor the window is on, reloaded when it moves
  to a monitor with other colours. sRGB on sRGB is recognised and skipped. `color = false` turns it off;
  `LBF_VIEW_PROFILE=<file.icm>` pretends the screen has that profile (tests). Animations are not converted.
- Folders can be opened or dropped. "Comic book" is registered as its own file type (.cbz, .cb7, .cbt).
- Fixed: opening another picture in webtoon mode did not rebuild the strip; the facing page could appear only after the
  next repaint.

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
