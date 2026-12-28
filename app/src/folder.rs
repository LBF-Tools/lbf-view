// SPDX-License-Identifier: MIT
//! The list of images in the current folder, in natural order.

use crate::decode::is_image;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Folder {
    pub files: Vec<PathBuf>,
    pub index: usize,
}

impl Folder {
    /// Lists the folder of `file` and positions on it.
    pub fn open(file: &Path) -> Folder {
        let dir = file.parent().unwrap_or(Path::new("."));
        let mut files: Vec<PathBuf> =
            std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && is_image(p)).collect()).unwrap_or_default();
        files.sort_by(|a, b| lbf_text::natural_cmp(&a.file_name().unwrap_or_default().to_string_lossy(), &b.file_name().unwrap_or_default().to_string_lossy()));
        let index = files.iter().position(|p| p == file).unwrap_or_else(|| {
            files.push(file.to_path_buf());
            files.len() - 1
        });
        Folder { files, index }
    }

    pub fn current(&self) -> Option<&PathBuf> {
        self.files.get(self.index)
    }

    /// Moves by `delta` (wrapping). Returns the new current file.
    pub fn step(&mut self, delta: isize) -> Option<&PathBuf> {
        if self.files.is_empty() {
            return None;
        }
        let n = self.files.len() as isize;
        self.index = ((self.index as isize + delta).rem_euclid(n)) as usize;
        self.current()
    }

    pub fn go(&mut self, index: usize) -> Option<&PathBuf> {
        if index < self.files.len() {
            self.index = index;
        }
        self.current()
    }

    /// Neighbours to prefetch (next first).
    pub fn neighbours(&self) -> Vec<PathBuf> {
        let n = self.files.len();
        if n < 2 {
            return vec![];
        }
        let mut v = vec![self.files[(self.index + 1) % n].clone()];
        if n > 2 {
            v.push(self.files[(self.index + n - 1) % n].clone());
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
        let mut f = Folder::open(&d.join("page2.png"));
        let names: Vec<String> = f.files.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["page1.png", "page2.png", "page10.png"]);
        assert_eq!(f.index, 1);
        assert_eq!(f.neighbours(), vec![d.join("page10.png"), d.join("page1.png")]);
        assert_eq!(f.step(2), Some(&d.join("page1.png"))); // wraps
        let _ = std::fs::remove_dir_all(&d);
    }
}
