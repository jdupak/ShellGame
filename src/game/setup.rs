//! What a level's files look like, applied with repair semantics.
//!
//! `shellgame reset` has to work after whatever the player did, so applying a setup makes
//! directories accessible before replacing what is in them (`chmod 000`), never follows a
//! symlink (a link at a declared path is replaced and its target left alone; files are created
//! with `O_EXCL`) and replaces a file where a directory belongs and the other way round.
//! Phases, whatever the order of the items: clean, dirs, files, builds, directory modes
//! (deepest first, so restricting a parent never blocks the chmod of a child). Everything
//! created or repaired ends with an explicit mode: 0o755 for directories, 0o644 for files.

use std::cmp::Reverse;
use std::io;
use std::path::Path;

use super::{Check, content_is, file_text};
pub use crate::files::mkdir;
use crate::files::{chmod, clean_path, join, split, write_file};

#[derive(Clone, Copy)]
enum Body {
    Text(&'static str),
    Bytes(&'static [u8]),
}

#[derive(Clone, Copy)]
enum Item {
    Dir(&'static str),
    File(&'static str, Body),
    Clean(&'static str),
    Build(fn(&Path) -> io::Result<()>),
}

/// One declaration of a level's files; all paths are relative to the section root.
#[derive(Clone, Copy)]
pub struct Setup {
    item: Item,
    mode: Option<u32>,
}

const fn new(item: Item) -> Setup {
    Setup { item, mode: None }
}

#[rustfmt::skip]
mod vocabulary {
    use super::*;

    /// A directory (and its parents).
    pub const fn dir(path: &'static str) -> Setup { new(Item::Dir(path)) }
    /// A text file, rewritten on every prepare. A `text` that starts with a newline is an indented
    /// block (see [`dedent`](crate::game::dedent)) and the file ends with a newline.
    pub const fn file(path: &'static str, text: &'static str) -> Setup { new(Item::File(path, Body::Text(text))) }
    /// A file with raw bytes; `&[b'x'; N]` repeats a byte.
    pub const fn binary(path: &'static str, bytes: &'static [u8]) -> Setup { new(Item::File(path, Body::Bytes(bytes))) }
    /// Removes whatever is at this path (file, tree or symlink) before anything is created.
    pub const fn clean(path: &'static str) -> Setup { new(Item::Clean(path)) }
    /// Files built by code. It gets the section root; use [`mkdir`] and [`write()`] to touch it.
    pub const fn build(build: fn(&Path) -> io::Result<()>) -> Setup { new(Item::Build(build)) }

    impl Setup {
        /// An exact mode for a file or directory (`0..=0o7777`); directory modes are applied last.
        pub const fn mode(self, mode: u32) -> Self {
            assert!(matches!(self.item, Item::Dir(_) | Item::File(..)), "`.mode` is for a file or a directory");
            Self { mode: Some(mode), ..self }
        }
    }
}
pub use vocabulary::*;

impl Setup {
    /// Holds while a text file is as it was declared; nothing for the other items.
    pub(super) fn intact(&self) -> Option<Check> {
        match self.item {
            Item::File(path, Body::Text(text)) => Some(content_is(path, text)),
            _ => None,
        }
    }
}

#[cfg(test)]
impl Setup {
    pub fn path(&self) -> Option<&'static str> {
        match self.item {
            Item::Dir(path) | Item::File(path, _) | Item::Clean(path) => Some(path),
            Item::Build(_) => None,
        }
    }
}

/// A file as `file` writes it (default mode), for `build` functions; see also [`mkdir`].
pub fn write(root: &Path, rel: &str, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    write_file(root, rel, bytes.as_ref(), None)
}

/// Makes the existing `root` match `items`.
pub(super) fn apply(root: &Path, items: &[Setup]) -> io::Result<()> {
    let mut modes = vec![];
    for phase in 0..4 {
        for setup in items {
            match (phase, setup.item) {
                (0, Item::Clean(path)) => clean_path(root, path)?,
                (1, Item::Dir(path)) => {
                    mkdir(root, path)?;
                    modes.extend(setup.mode.map(|mode| (path, mode)));
                }
                (2, Item::File(path, body)) => {
                    let bytes = match body {
                        Body::Text(text) => file_text(text).into_bytes(),
                        Body::Bytes(bytes) => bytes.to_vec(),
                    };
                    write_file(root, path, &bytes, setup.mode)?;
                }
                (3, Item::Build(build)) => build(root)?,
                _ => {}
            }
        }
    }
    modes.sort_by_key(|(path, _)| Reverse(split(path).map_or(0, |parts| parts.len())));
    modes.into_iter().try_for_each(|(path, mode)| chmod(&join(root, path), mode))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().mode() & 0o7777
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn chmod_all(root: &Path, mode: u32, paths: &[&str]) {
        for path in paths {
            fs::set_permissions(root.join(path), Permissions::from_mode(mode)).unwrap();
        }
    }

    #[test]
    fn builds_the_tree_with_explicit_modes_and_directory_modes_last() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let block = r#"
            one
              two
        "#;
        let items = [
            dir("a/b"),
            file("a/f.txt", "x"),
            file("run.sh", "#!").mode(0o755),
            binary("bin", b"\x00\xff"),
            build(|root| write(root, "made", "generated")),
            file("block", block),
            file("none", "").mode(0o000),
            dir("locked").mode(0o550),
            file("locked/in.txt", "y"),
            dir("deep").mode(0o500),
            dir("deep/er").mode(0o500),
        ];
        let paths = ["a", "a/b", "a/f.txt", "run.sh", "none", "locked", "deep", "deep/er"];
        for _ in 0..2 {
            apply(root, &items).unwrap();
            let modes = paths.map(|path| mode(&root.join(path)));
            assert_eq!(modes, [0o755, 0o755, 0o644, 0o755, 0, 0o550, 0o500, 0o500]);
            let texts = ["a/f.txt", "made", "locked/in.txt", "block"].map(|p| read(&root.join(p)));
            assert_eq!(texts, ["x", "generated", "y", "one\n  two\n"]);
            assert_eq!(fs::read(root.join("bin")).unwrap(), [0, 0xff]);
        }
        chmod_all(root, 0o755, &["locked", "deep/er", "deep"]);
    }

    #[test]
    fn repairs_whatever_the_player_left_behind() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let items = [
            clean("junk"),
            dir("d/e"),
            file("d/e/f.txt", "new"),
            file("g.txt", "new"),
            file("h/i.txt", "new"),
        ];
        apply(root, &items).unwrap();
        // A read-only edited file, a directory where a file belongs, a file where a directory
        // belongs, a tree to clean and chmod 000 on directories.
        fs::write(root.join("g.txt"), "edited").unwrap();
        chmod_all(root, 0o444, &["g.txt"]);
        fs::remove_file(root.join("g.txt")).unwrap();
        fs::create_dir(root.join("g.txt")).unwrap();
        fs::remove_dir_all(root.join("h")).unwrap();
        fs::write(root.join("h"), "a file").unwrap();
        fs::create_dir_all(root.join("junk/deep")).unwrap();
        chmod_all(root, 0o000, &["junk/deep", "junk", "d/e", "d"]);
        apply(root, &items).unwrap();
        assert!(!root.join("junk").exists());
        assert_eq!(
            ["d/e/f.txt", "g.txt", "h/i.txt"].map(|path| read(&root.join(path))),
            ["new", "new", "new"]
        );
        assert_eq!(
            [mode(&root.join("d")), mode(&root.join("d/e")), mode(&root.join("g.txt"))],
            [0o755, 0o755, 0o644]
        );
    }

    #[test]
    fn a_symlink_at_a_declared_path_is_replaced_and_its_target_left_alone() {
        let (tmp, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let root = tmp.path();
        fs::write(outside.path().join("secret"), "keep").unwrap();
        for link in ["d", "gone"] {
            symlink(outside.path(), root.join(link)).unwrap();
        }
        symlink(outside.path().join("secret"), root.join("f.txt")).unwrap();
        apply(
            root,
            &[clean("gone/secret"), dir("d/sub"), file("d/x.txt", "y"), file("f.txt", "new")],
        )
        .unwrap();
        assert_eq!(read(&outside.path().join("secret")), "keep");
        assert_eq!(
            fs::read_dir(outside.path()).unwrap().count(),
            1,
            "nothing was written through a link"
        );
        assert!(
            !root.join("gone").exists()
                && !root.join("d").is_symlink()
                && root.join("d/sub").is_dir()
        );
        assert_eq!(read(&root.join("f.txt")), "new");
    }

    #[test]
    fn declarations_stay_inside_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        for bad in ["/etc/x", "../x", "a/../../x"] {
            assert!(
                [dir(bad), file(bad, "x"), clean(bad)].iter().all(|item| apply(
                    tmp.path(),
                    &[*item]
                )
                .is_err())
            );
        }
        assert!(apply(tmp.path(), &[file("", "x")]).is_err(), "the root is not a file");
    }
}
