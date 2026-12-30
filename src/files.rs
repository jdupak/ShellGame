//! Paths the game may touch, and every way it creates and deletes files. Declared paths are relative to
//! the section root and cannot leave it; paths the player is at or is going to are compared after
//! resolving symlinks. Nothing here writes or deletes through a symlink, and lost permissions are
//! restored on the way.

use std::ffi::{CStr, CString};
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{
    AtFlags, CWD, Dir, FileType, Mode, OFlags, chmodat, fstat, openat, statat, unlinkat,
};

/// Nothing there (a missing path or parent), as opposed to a real error.
pub fn absent(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

fn refused(what: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what)
}

/// The components of a declared path (`""` and `"."` are the root). Absolute paths, `..` and NUL
/// are refused.
pub fn split(rel: &str) -> io::Result<Vec<&str>> {
    if rel.starts_with('/') || rel.contains('\0') || rel.split('/').any(|part| part == "..") {
        return Err(refused(format!("není prostá relativní cesta: {rel:?}")));
    }
    Ok(rel.split('/').filter(|part| !matches!(*part, "" | ".")).collect())
}

/// `rel` below `root`, lexically; a refused path is the root itself.
pub fn join(root: &Path, rel: &str) -> PathBuf {
    split(rel)
        .unwrap_or_default()
        .into_iter()
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

/// A declared path below `root` that no symlink leads out of: the root and every component (the
/// last one only unless `leaf_link_ok`) must not be a symlink. Nothing is ever followed.
pub fn resolve(root: &Path, rel: &str, leaf_link_ok: bool) -> io::Result<PathBuf> {
    let parts = split(rel)?;
    let is_link = |path: &Path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink());
    let mut path = root.to_path_buf();
    if is_link(&path) {
        return Err(refused(format!("{} je symbolický odkaz", path.display())));
    }
    for (index, part) in parts.iter().enumerate() {
        path.push(part);
        if !(leaf_link_ok && index + 1 == parts.len()) && is_link(&path) {
            return Err(refused(format!("{rel:?} vede přes symbolický odkaz")));
        }
    }
    Ok(path)
}

/// Resolves `.` and `..` textually, as `cd -L` does for the logical `$PWD`.
pub fn normalize(path: &Path) -> PathBuf {
    let mut parts: Vec<Component> = vec![];
    for part in path.components() {
        match (part, parts.last()) {
            (Component::CurDir, _) | (Component::ParentDir, Some(Component::RootDir)) => {}
            (Component::ParentDir, Some(Component::Normal(_))) => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    if parts.is_empty() { PathBuf::from(".") } else { parts.into_iter().collect() }
}

/// Canonicalizes the longest existing prefix of `path` and appends the rest lexically, so a
/// directory that does not exist (yet) or a workspace below a symlink still compares correctly.
pub fn canonical(path: &Path) -> PathBuf {
    let parts: Vec<Component> = path.components().collect();
    let existing = (1..=parts.len()).rev().find_map(|end| {
        let real = fs::canonicalize(parts[..end].iter().collect::<PathBuf>()).ok();
        real.map(|real| (end, real))
    });
    match existing {
        Some((end, real)) => normalize(&real.join(parts[end..].iter().collect::<PathBuf>())),
        None => normalize(path),
    }
}

pub fn same_dir(a: &Path, b: &Path) -> bool {
    canonical(a) == canonical(b)
}

/// Whether `path` resolves to somewhere strictly inside `/tmp` (`/tmp` itself does not count): where
/// the game may delete (the workspace) and the shell may `chmod`.
pub fn inside_tmp(path: &Path) -> bool {
    let (tmp, real) = (canonical(Path::new("/tmp")), canonical(path));
    real != tmp && real.starts_with(&tmp)
}

/// A directory the game owns (the workspace, a section root): created when missing, made usable when
/// its owner permissions were taken away, and replaced when the player put a file or a symlink in its
/// place (the link is removed, never followed).
pub fn ensure_dir(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() => {
            if meta.mode() & 0o700 == 0o700 {
                Ok(())
            } else {
                chmod(dir, 0o755)
            }
        }
        Ok(_) => {
            remove_tree(dir)?;
            make_dir(dir)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            with_context(fs::create_dir_all(dir), "vytvořit", dir)?;
            chmod(dir, 0o755)
        }
        Err(error) => with_context(Err(error), "prozkoumat", dir),
    }
}

/// Removes a file, symlink or directory tree (never following a symlink), whatever permissions the
/// player took away. A missing path is fine.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => empty_dir(path).and_then(|()| fs::remove_dir(path)),
        Ok(_) => fs::remove_file(path),
        Err(error) if absent(&error) => return Ok(()),
        Err(error) => return with_context(Err(error), "prozkoumat", path),
    };
    with_context(removed, "smazat", path)
}

/// Deletes everything in the directory `top`. The walk holds one descriptor and climbs back through `..`,
/// so a tree nested deeper than the longest path allowed goes too. When a directory was moved away
/// meanwhile, its `..` is not where the walk came from, and nothing more is deleted.
fn empty_dir(top: &Path) -> io::Result<()> {
    let open = |at: BorrowedFd, name: &CStr| {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        openat(at, name, flags, Mode::empty())
    };
    let id = |dir: &OwnedFd| fstat(dir).map(|stat| (stat.st_dev, stat.st_ino));
    let top = CString::new(top.as_os_str().as_bytes())?;
    let _ = chmodat(CWD, &top, Mode::RWXU, AtFlags::empty());
    let (mut dir, mut above) = (open(CWD, &top)?, vec![]);
    loop {
        if let Some(name) = remove_files(&dir)? {
            let _ = chmodat(&dir, &name, Mode::RWXU, AtFlags::empty());
            let below = open(dir.as_fd(), &name)?;
            above.push((name, id(&dir)?));
            dir = below;
        } else if let Some((name, parent)) = above.pop() {
            dir = open(dir.as_fd(), c"..")?;
            if id(&dir)? != parent {
                return Err(io::Error::other("adresář se mezitím přesunul"));
            }
            unlinkat(&dir, &name, AtFlags::REMOVEDIR)?;
        } else {
            return Ok(());
        }
    }
}

/// Removes what is not a directory from `dir`, up to the first subdirectory, whose name it returns.
fn remove_files(dir: &OwnedFd) -> io::Result<Option<CString>> {
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == c"." || name == c".." {
            continue;
        }
        let stat = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(stat.st_mode).is_dir() {
            return Ok(Some(name.to_owned()));
        }
        unlinkat(dir, name, AtFlags::empty())?;
    }
    Ok(None)
}

fn with_context<T>(result: io::Result<T>, action: &str, path: &Path) -> io::Result<T> {
    let describe = |error: io::Error| {
        io::Error::new(error.kind(), format!("nelze {action} {}: {error}", path.display()))
    };
    result.map_err(describe)
}

pub fn chmod(path: &Path, mode: u32) -> io::Result<()> {
    with_context(fs::set_permissions(path, Permissions::from_mode(mode)), "změnit oprávnění", path)
}

/// Removes what is at `rel`; a symlink along the way is removed instead of what lies beyond it,
/// and directories along the way are made usable, so a parent the player locked cannot block it.
pub fn clean_path(root: &Path, rel: &str) -> io::Result<()> {
    let parts = split(rel)?;
    let mut path = root.to_path_buf();
    for (index, part) in parts.iter().enumerate() {
        path.push(part);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if absent(&error) => return Ok(()),
            Err(error) => return with_context(Err(error), "prozkoumat", &path),
        };
        if meta.is_symlink() || index + 1 == parts.len() {
            return remove_tree(&path);
        }
        if !meta.is_dir() {
            return Ok(());
        }
        if meta.mode() & 0o700 != 0o700 {
            let _ = fs::set_permissions(&path, Permissions::from_mode(0o755));
        }
    }
    Ok(())
}

/// Makes `rel` a real directory, component by component: a symlink or file in the way is replaced,
/// an existing directory is reset to 0o755. Also for `build` functions.
pub fn mkdir(root: &Path, rel: &str) -> io::Result<()> {
    let mut path = root.to_path_buf();
    for part in split(rel)? {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => {
                let _ = fs::set_permissions(&path, Permissions::from_mode(0o755));
            }
            Ok(_) => {
                remove_tree(&path)?;
                make_dir(&path)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => make_dir(&path)?,
            Err(error) => return with_context(Err(error), "prozkoumat", &path),
        }
    }
    Ok(())
}

fn make_dir(path: &Path) -> io::Result<()> {
    with_context(fs::create_dir(path), "vytvořit adresář", path)?;
    chmod(path, 0o755)
}

/// Creates the file `rel` anew (0o644 unless `mode` says otherwise) and its parents, replacing whatever
/// is there.
pub fn write_file(root: &Path, rel: &str, bytes: &[u8], mode: Option<u32>) -> io::Result<()> {
    let parts = split(rel)?;
    let Some((_, parents)) = parts.split_last() else {
        return with_context(Err(io::ErrorKind::InvalidInput.into()), "zapsat jako soubor", root);
    };
    mkdir(root, &parents.join("/"))?;
    let path = join(root, rel);
    remove_tree(&path)?;
    let open = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path);
    let mut file = with_context(open, "vytvořit soubor", &path)?;
    with_context(file.write_all(bytes), "zapsat", &path)?;
    with_context(
        file.set_permissions(Permissions::from_mode(mode.unwrap_or(0o644))),
        "změnit oprávnění",
        &path,
    )
}

/// Writes `<dir>/<name>` (mode 0600 whatever the umask is), creating `dir`, and returns its path.
/// Atomic: a temporary file in the same directory (Landlock ABI 1 forbids cross-directory renames),
/// synced, then renamed over the old one, so a reader never sees a partial file.
pub fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let mut staged = tempfile::Builder::new().prefix(".staged-").tempfile_in(dir)?;
    staged.write_all(bytes)?;
    staged.as_file().set_permissions(Permissions::from_mode(0o600))?;
    staged.as_file().sync_all()?;
    let target = dir.join(name);
    staged.persist(&target).map_err(|error| error.error)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use rustix::fs::{fchmod, mkdirat, symlinkat};

    use super::*;

    #[test]
    fn declared_paths_cannot_leave_the_root_or_pass_through_a_symlink() {
        assert!(["/etc", "../x", "a/../b", "a\0b"].iter().all(|bad| split(bad).is_err()));
        assert_eq!(split("a//b/./c/").unwrap(), ["a", "b", "c"]);
        let (tmp, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let root = tmp.path().join("root");
        fs::create_dir_all(root.join("real")).unwrap();
        symlink(outside.path(), root.join("link")).unwrap();
        symlink(outside.path(), root.join("real/leaf")).unwrap();
        assert!(resolve(&root, "real/not-yet-there", false).is_ok());
        assert!(
            resolve(&root, "link/file", false).is_err()
                && resolve(&root, "real/leaf", false).is_err()
        );
        assert!(
            resolve(&root, "real/leaf", true).is_ok(),
            "a leftover link is for the caller to report"
        );
        assert!(resolve(&root.join("link"), "x", false).is_err(), "the root itself");
    }

    #[test]
    fn directories_compare_after_resolving_links_even_when_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let (real, link) = (tmp.path().join("real"), tmp.path().join("link"));
        fs::create_dir(&real).unwrap();
        symlink(&real, &link).unwrap();
        assert!(
            same_dir(&link, &real) && same_dir(&link.join("missing/../new"), &real.join("new"))
        );
        assert!(!same_dir(&real, tmp.path()));
        assert_eq!(normalize(Path::new("/a/b/../c/./d")), Path::new("/a/c/d"));
        assert_eq!(normalize(Path::new("a/../../b")), Path::new("../b"));
    }

    #[test]
    fn a_tree_deeper_than_the_longest_path_is_removed() {
        let (tmp, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(outside.path().join("keep"), "mine").unwrap();
        let root = tmp.path().join("level-1");
        fs::create_dir_all(root.join("side/full")).unwrap();
        fs::write(root.join("side/full/file"), "").unwrap();
        // A path holds 4096 bytes at most (1024 on macOS), so the tree is made step by step.
        let (mut dir, name) = (OwnedFd::from(fs::File::open(&root).unwrap()), "d".repeat(100));
        for _ in 0..100 {
            mkdirat(&dir, &name, Mode::RWXU).unwrap();
            let below = openat(&dir, &name, OFlags::RDONLY, Mode::empty()).unwrap();
            symlinkat(outside.path(), &below, "link").unwrap();
            fchmod(&dir, Mode::RUSR | Mode::XUSR).unwrap();
            dir = below;
        }
        fchmod(&dir, Mode::empty()).unwrap();
        remove_tree(&root).unwrap();
        assert!(!root.exists() && outside.path().join("keep").exists());
    }

    #[test]
    fn a_directory_of_the_game_is_repaired() {
        let (tmp, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let root = tmp.path().join("level-1");
        ensure_dir(&root).unwrap();
        for mode_left in [0o000, 0o600] {
            chmod(&root, mode_left).unwrap();
            ensure_dir(&root).unwrap();
            assert_eq!(fs::metadata(&root).unwrap().mode() & 0o7777, 0o755);
        }
        fs::remove_dir(&root).unwrap();
        fs::write(&root, "a file").unwrap();
        ensure_dir(&root).unwrap();
        assert!(root.is_dir());
        // A link in its place is removed and its target left alone.
        fs::remove_dir(&root).unwrap();
        fs::write(outside.path().join("keep"), "mine").unwrap();
        symlink(outside.path(), &root).unwrap();
        ensure_dir(&root).unwrap();
        assert!(!root.is_symlink() && root.is_dir());
        assert_eq!(fs::read_to_string(outside.path().join("keep")).unwrap(), "mine");
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);
    }
}
