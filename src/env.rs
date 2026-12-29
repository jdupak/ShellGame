//! The process environment, read once in `main` and passed down, so nothing below reads
//! `std::env` or the working directory. An empty variable counts as unset.

use std::ffi::OsString;
#[cfg(target_os = "macos")]
use std::fs::File;
use std::io::{self, IsTerminal};
#[cfg(target_os = "macos")]
use std::os::unix::ffi::OsStringExt;
use std::path::{self, PathBuf};

use crate::files::canonical;
use crate::sandbox::Isolation;
use crate::shell::{ENV_PENDING, ENV_SANDBOX, ENV_STATE_DIR, ENV_WORKSPACE};

#[derive(Clone, Debug)]
pub struct Env {
    /// The logical `$HOME`.
    pub home: PathBuf,
    pub user: String,
    /// The player's directory, canonical (every symlink resolved), also when a parent lacks `x`;
    /// `None` when it no longer exists.
    pub cwd: Option<PathBuf>,
    /// `$XDG_CONFIG_HOME` or `~/.config`, and `$XDG_DATA_HOME` or `~/.local/share`.
    pub config_home: PathBuf,
    pub data_home: PathBuf,
    /// Where `state.json` lives: `$SHELLGAME_STATE_DIR` or `<config_home>/shellgame`.
    pub state_dir: PathBuf,
    /// The workspace of a new game: `$SHELLGAME_WORKSPACE` or `/tmp/shellgame-<user>`.
    pub workspace: PathBuf,
    /// `$SHELLGAME_SANDBOX`, which only the launcher sets: how the game shell this runs in is isolated,
    /// `None` outside it. An unknown value counts as no isolation, so the warning is never lost.
    pub sandbox: Option<Isolation>,
    /// Whether the directives on stderr are replayed: inside the game shell its `shellgame` function
    /// captures stderr and runs them. When stderr is a terminal, the program was started without that
    /// function, from another shell that inherited the variables, and nobody would run them.
    pub replayed: bool,
    /// Whether the terminal understands escape sequences (`$TERM` is set and not `dumb`).
    pub escapes: bool,
    /// A command typed outside the game shell, left by the launcher for the autostart: the subcommand
    /// and its arguments joined by U+001F.
    pub pending: Option<String>,
    /// `$SHELL`, for shell detection.
    pub shell: Option<OsString>,
    pub update_url: Option<String>,
    /// This binary, canonical.
    pub exe: Option<PathBuf>,
}

/// `getcwd` resolves every symlink, and unlike `canonicalize` it works when a parent lacks `x`.
#[cfg(not(target_os = "macos"))]
fn current_dir() -> Option<PathBuf> {
    std::env::current_dir().ok()
}

/// The `getcwd` of macOS refuses when a parent lacks `x`, but the open directory still knows its
/// path. It is asked only then, because for a deleted directory it may name the old path.
#[cfg(target_os = "macos")]
fn current_dir() -> Option<PathBuf> {
    match std::env::current_dir() {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let path = rustix::fs::getpath(File::open(".").ok()?).ok()?;
            Some(OsString::from_vec(path.into_bytes()).into())
        }
        dir => dir.ok(),
    }
}

impl Env {
    pub fn from_process() -> Env {
        let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let text = |name: &str| var(name).map(|value| value.to_string_lossy().into_owned());
        let home = var("HOME")
            .map(PathBuf::from)
            .or_else(std::env::home_dir)
            .unwrap_or_else(|| "/".into());
        let user = text("USER").unwrap_or_else(|| "player".into());
        let absolute = |dir: PathBuf| path::absolute(&dir).unwrap_or(dir);
        let config_home =
            absolute(var("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from));
        let data_home =
            absolute(var("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from));
        let state_dir =
            var(ENV_STATE_DIR).map_or_else(|| config_home.join("shellgame"), PathBuf::from);
        let workspace = var(ENV_WORKSPACE)
            .map(PathBuf::from)
            .unwrap_or_else(|| format!("/tmp/shellgame-{user}").into());
        let sandbox = text(ENV_SANDBOX).map(|name| match name == Isolation::Landlock.name() {
            true => Isolation::Landlock,
            false => Isolation::Off,
        });
        Env {
            cwd: current_dir(),
            state_dir: absolute(state_dir),
            config_home,
            data_home,
            workspace: absolute(workspace),
            sandbox,
            replayed: sandbox.is_some() && !io::stderr().is_terminal(),
            escapes: text("TERM").is_some_and(|term| term != "dumb"),
            pending: text(ENV_PENDING),
            shell: var("SHELL"),
            update_url: text("SHELLGAME_UPDATE_URL"),
            exe: std::env::current_exe().ok().and_then(|exe| exe.canonicalize().ok()),
            home,
            user,
        }
    }

    /// The state directory stays writable inside the sandbox, so it must not be `$HOME` or above it.
    pub fn check(&self) -> Result<(), String> {
        if canonical(&self.home).starts_with(canonical(&self.state_dir)) {
            let what = "Adresář pro uložení hry nesmí být domovský adresář ani adresář nad ním";
            return Err(format!("{what}: {}", self.state_dir.display()));
        }
        Ok(())
    }
}
