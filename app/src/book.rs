// SPDX-License-Identifier: MIT
//! Comic books: a zip, 7z or tar of pictures (.cbz, .cb7, .cbt), read page by page without unpacking to disk.
//!
//! A page is named by a made-up path, `book.cbz\<number in the archive>\page01.jpg`: unique, and its file name is the
//! page's own. Such paths are only keys and labels; pages are always read through [`Book`], never from the disk.

use lbf_archive::{Error, Reader};
use lbf_i18n::tr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Archives offered as books when opened directly.
pub const EXTENSIONS: &[&str] = &["cbz", "cb7", "cbt", "cbr", "zip", "7z", "tar"];
/// The ones LBF View registers for in Windows (RAR cannot be read, plain archives belong to an archiver).
pub const COMIC_EXTENSIONS: &[&str] = &[".cbz", ".cb7", ".cbt"];

/// Larger pages are refused (a damaged or hostile archive, not a picture).
const MAX_PAGE: u64 = 256 * 1024 * 1024;

pub struct Book {
    pub path: PathBuf,
    reader: Mutex<Reader>,
    pages: Vec<(PathBuf, usize)>,
}

pub fn is_book(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn explain(e: Error) -> String {
    match e {
        Error::NeedPassword | Error::WrongPassword => tr("book-locked"),
        other => other.to_string(),
    }
}

fn is_rar(p: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 6];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"Rar!\x1a\x07"
}

impl Book {
    /// Opens a book and lists its pages in natural order. The error is a message for the user.
    pub fn open(path: &Path) -> Result<Book, String> {
        if is_rar(path) {
            return Err(tr("book-rar"));
        }
        let reader = Reader::open(path, None).map_err(explain)?;
        let mut pages: Vec<(String, usize)> = reader
            .entries()
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.is_dir)
            .map(|(i, e)| (e.name.replace('\\', "/"), i))
            // macOS adds a "._name" shadow for every file.
            .filter(|(n, _)| !n.starts_with("__MACOSX/") && !base(n).starts_with('.') && lbf_imaging::is_image(Path::new(base(n))))
            .collect();
        if pages.is_empty() {
            return Err(tr("book-empty"));
        }
        // Chapter by chapter: folders are compared before file names.
        pages.sort_by(|(a, _), (b, _)| {
            let (mut x, mut y) = (a.split('/'), b.split('/'));
            loop {
                match (x.next(), y.next()) {
                    (Some(p), Some(q)) => match lbf_text::natural_cmp(p, q) {
                        std::cmp::Ordering::Equal => {}
                        o => return o,
                    },
                    (p, q) => return p.is_some().cmp(&q.is_some()),
                }
            }
        });
        let pages = pages.into_iter().map(|(n, i)| (path.join(i.to_string()).join(base(&n)), i)).collect();
        Ok(Book { path: path.to_path_buf(), reader: Mutex::new(reader), pages })
    }

    pub fn pages(&self) -> Vec<PathBuf> {
        self.pages.iter().map(|(p, _)| p.clone()).collect()
    }

    fn with<R>(&self, page: &Path, f: impl FnOnce(&mut Reader, usize) -> lbf_archive::Result<R>) -> Result<R, String> {
        let i = self.pages.iter().find(|(p, _)| p == page).map(|(_, i)| *i).ok_or_else(|| tr("book-empty"))?;
        let mut r = self.reader.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut r, i).map_err(explain)
    }

    pub fn read(&self, page: &Path) -> Result<Vec<u8>, String> {
        self.with(page, |r, i| r.read(i, MAX_PAGE))
    }

    /// The first `limit` bytes of a page.
    pub fn read_start(&self, page: &Path, limit: u64) -> Result<Vec<u8>, String> {
        self.with(page, |r, i| r.read_start(i, limit))
    }
}

fn base(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_in_reading_order() {
        let d = std::env::temp_dir().join(format!("lbfview-book-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let src = d.join("Vol 1");
        for (n, text) in [("ch10/1.jpg", "e"), ("ch2/10.jpg", "d"), ("ch2/9.png", "c"), ("ch2/._9.png", "x"), ("cover.jpg", "z"), ("info.xml", "x")] {
            std::fs::create_dir_all(src.join(n).parent().unwrap()).unwrap();
            std::fs::write(src.join(n), text).unwrap();
        }
        for (ext, fmt) in [("cbz", lbf_archive::Format::Zip), ("cb7", lbf_archive::Format::SevenZ), ("cbt", lbf_archive::Format::Tar)] {
            let p = d.join(format!("book.{ext}"));
            lbf_archive::create(std::slice::from_ref(&src), &p, fmt, None, &mut |_, _| true).unwrap();
            let b = Book::open(&p).unwrap();
            let text: String = b.pages().iter().map(|p| String::from_utf8(b.read(p).unwrap()).unwrap()).collect();
            assert_eq!(text, "cdez", "{ext}");
            assert_eq!(b.pages()[0].file_name().unwrap(), "9.png");
            assert!(b.pages().iter().all(|x| x.starts_with(&p)));
        }
        std::fs::write(d.join("r.cbr"), b"Rar!\x1a\x07\x01\0rest").unwrap();
        assert!(Book::open(&d.join("r.cbr")).is_err());
        std::fs::write(d.join("bad.cbz"), b"not an archive").unwrap();
        assert!(Book::open(&d.join("bad.cbz")).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
