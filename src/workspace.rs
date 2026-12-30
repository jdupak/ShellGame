//! The workspace as a whole: the game prepares and deletes what is in it, so it must be inside
//! `/tmp` and the player's own. The levels' files in it are the engine's ([`crate::game`]).

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::files::{self, canonical, inside_tmp};
use crate::game::messages;

fn failed(error: io::Error) -> String {
    messages::fill(messages::FILESYSTEM_ERROR, error)
}

/// The path without a final slash or `/.`: with one, the system looks behind a link there.
fn bare(workspace: &Path) -> PathBuf {
    workspace.components().collect()
}

/// Whether the game may use and delete this directory; a missing one passes.
pub fn check(workspace: &Path) -> Result<(), String> {
    if !inside_tmp(workspace) {
        return Err(format!("Pracovní prostor musí být uvnitř /tmp: {}", workspace.display()));
    }
    match fs::symlink_metadata(workspace) {
        Ok(meta) if meta.is_symlink() || meta.uid() != rustix::process::getuid().as_raw() => {
            Err(format!(
                "Pracovní prostor {} musí být adresář, který patří vám (ne odkaz). Patří-li někomu jinému, zvolte si jiný název: SHELLGAME_WORKSPACE=/tmp/muj-shellgame shellgame",
                workspace.display()
            ))
        }
        _ => Ok(()),
    }
}

/// Removes a link the player left in place of the workspace, never what it points to. What counts is
/// where the link itself stands: it may lead out of `/tmp`.
fn unlink(workspace: &Path) -> Result<(), String> {
    let ours = fs::symlink_metadata(workspace)
        .is_ok_and(|meta| meta.is_symlink() && meta.uid() == rustix::process::getuid().as_raw());
    let tmp = canonical(Path::new("/tmp"));
    if ours && workspace.parent().is_some_and(|dir| canonical(dir).starts_with(tmp)) {
        fs::remove_file(workspace).map_err(failed)?;
    }
    Ok(())
}

/// Makes the workspace a usable directory: created when missing, repaired after whatever the player
/// did to it. Checked before and after.
pub fn ensure(workspace: &Path) -> Result<(), String> {
    let workspace = &bare(workspace);
    unlink(workspace)?;
    check(workspace)?;
    files::ensure_dir(workspace).map_err(failed)?;
    check(workspace)
}

/// Deletes the workspace with everything in it. One that fails the check is left alone, and the
/// reason returned.
pub fn remove(workspace: &Path) -> Result<Option<String>, String> {
    let workspace = &bare(workspace);
    unlink(workspace)?;
    if let Err(why) = check(workspace) {
        return Ok(Some(why));
    }
    files::remove_tree(workspace).map_err(failed)?;
    Ok(None)
}
