// SPDX-License-Identifier: MIT
//! The pictures to go through: those of a folder in natural order, or the pages of a comic book.

use crate::book::{Book, is_book};
use crate::decode::is_image;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Default)]
pub struct Folder {
    pub files: Vec<PathBuf>,
    pub index: usize,
    /// Set when `files` are the pages of this book.
    pub book: Option<Arc<Book>>,
}

fn pictures_in(dir: &Path) -> Vec<PathBuf> {
    // The kind of an entry comes with the listing; asking for each file again is slow in large and network folders.
    let is_file = |e: &std::fs::DirEntry| e.file_type().is_ok_and(|t| t.is_file() || (t.is_symlink() && e.path().is_file()));
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter(|e| is_image(Path::new(&e.file_name())) && is_file(e)).map(|e| e.path()).collect())
        .unwrap_or_default();
    files.sort_by(|a, b| lbf_text::natural_cmp(&a.file_name().unwrap_or_default().to_string_lossy(), &b.file_name().unwrap_or_default().to_string_lossy()));
    files
}

impl Folder {
    /// A picture: lists its folder and positions on it. A folder: its pictures. A comic book: its pages.
    /// The error is a message for the user.
    pub fn open(file: &Path) -> Result<Folder, String> {
        if file.is_dir() {
            let files = pictures_in(file);
            return if files.is_empty() { Err(lbf_i18n::tr("folder-empty")) } else { Ok(Folder { files, index: 0, book: None }) };
        }
        if is_book(file) {
            let book = Book::open(file)?;
            return Ok(Folder { files: book.pages(), index: 0, book: Some(Arc::new(book)) });
        }
        let mut files = pictures_in(file.parent().unwrap_or(Path::new(".")));
        // Windows does not tell capital and small letters apart, and neither may the caller.
        let same = |p: &PathBuf| p == file || p.to_string_lossy().to_lowercase() == file.to_string_lossy().to_lowercase();
        let index = files.iter().position(same).unwrap_or_else(|| {
            files.push(file.to_path_buf());
            files.len() - 1
        });
        Ok(Folder { files, index, book: None })
    }

    pub fn current(&self) -> Option<&PathBuf> {
        self.files.get(self.index)
    }

    /// The index `delta` further on: folders go round, a book ends at its covers.
    fn at(&self, delta: isize) -> Option<usize> {
        let n = self.files.len() as isize;
        let i = self.index as isize + delta;
        if n == 0 || (self.book.is_some() && !(0..n).contains(&i)) { None } else { Some(i.rem_euclid(n) as usize) }
    }

    /// Moves by `delta`. Returns the new current file, or None at the end of a book.
    pub fn step(&mut self, delta: isize) -> Option<&PathBuf> {
        self.index = self.at(delta)?;
        self.current()
    }

    pub fn go(&mut self, index: usize) -> Option<&PathBuf> {
        if index < self.files.len() {
            self.index = index;
        }
        self.current()
    }

    /// Up to `after` following and `before` preceding pictures to prefetch (next first, without the current one).
    pub fn neighbours(&self, before: isize, after: isize) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = vec![];
        for i in (1..=after).chain((1..=before).map(|d| -d)).filter_map(|d| self.at(d)) {
            if i != self.index && !v.contains(&self.files[i]) {
                v.push(self.files[i].clone());
            }
        }
        v
    }

    /// Removes the current entry (after deletion), keeping the position.
    pub fn remove_current(&mut self) {
        if self.index < self.files.len() {
            self.files.remove(self.index);
            if self.index >= self.files.len() && self.index > 0 {
                self.index -= 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order_and_neighbours() {
        let d = std::env::temp_dir().join(format!("lbfview-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for n in ["page10.png", "page2.png", "page1.png", "notes.txt"] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        let mut f = Folder::open(&d.join("page2.png")).unwrap();
        let names: Vec<String> = f.files.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["page1.png", "page2.png", "page10.png"]);
        assert_eq!(f.index, 1);
        assert_eq!(Folder::open(&d.join("PAGE2.PNG")).map(|f| (f.index, f.files.len())), Ok((1, 3)));
        assert_eq!(f.neighbours(1, 1), vec![d.join("page10.png"), d.join("page1.png")]);
        assert_eq!(f.neighbours(2, 3).len(), 2); // no repeats when the folder is small
        assert_eq!(f.step(2), Some(&d.join("page1.png"))); // wraps
        assert_eq!(Folder::open(&d).unwrap().files.len(), 3);
        // A book stops at its ends.
        let zip = d.join("b.cbz");
        lbf_archive::create(&f.files, &zip, lbf_archive::Format::Zip, None, &mut |_, _| true).unwrap();
        let mut b = Folder::open(&zip).unwrap();
        assert_eq!((b.files.len(), b.neighbours(1, 1).len()), (3, 1));
        assert!(b.step(-1).is_none() && b.step(3).is_none() && b.index == 0);
        assert!(b.step(2).is_some() && b.step(1).is_none() && b.index == 2);
        std::fs::create_dir(d.join("none")).unwrap();
        assert!(Folder::open(&d.join("none")).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
