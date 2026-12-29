//! Starting the game shell: writes the script, optionally confines the shell ([`crate::sandbox`])
//! and waits for it. Signals are not touched: an interactive shell makes itself the foreground
//! process group, so Ctrl-C reaches it and never this process.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};

use super::{ENV_AUTO_STARTED, ENV_BIN, ENV_INIT, ENV_SANDBOX, ENV_STATE_DIR, ShellKind};
use crate::files;
use crate::sandbox::{self, Isolation};

#[derive(Debug, Clone)]
pub struct LaunchOptions {
    pub shell: ShellKind,
    /// The game binary, usually `current_exe()`: an absolute path, since the shell runs it from
    /// every directory.
    pub binary: PathBuf,
    /// The game's state directory (absolute): holds the script and stays writable in the sandbox.
    pub state_dir: PathBuf,
    /// `$XDG_CONFIG_HOME` and `$XDG_DATA_HOME` or their defaults, where fish keeps its directories.
    pub fish_homes: [PathBuf; 2],
    /// Whether to confine the shell ([`sandbox::confine`]); without Landlock the launch then fails
    /// rather than start it unconfined. This process itself is never confined.
    pub sandbox: bool,
}

/// Whether `LC_ALL` names a locale this system does not have (it often comes over ssh from another
/// one). Every bash script would then start with a warning on stderr, among the errors that a level
/// asks the player to collect. A static binary cannot look locales up, so bash is asked.
fn locale_is_missing() -> bool {
    let mut bash = Command::new("bash");
    bash.args(["-c", ":"]).env_remove("BASH_ENV").stdin(Stdio::null());
    bash.output().is_ok_and(|run| String::from_utf8_lossy(&run.stderr).contains("LC_ALL"))
}

/// Starts the game shell and waits for it. The shell's own exit status is data, not an error.
/// `configure` may still adjust the command (stdio, extra environment) before the shell starts;
/// tests use it to run the real launch path without a terminal.
pub fn launch(
    options: &LaunchOptions,
    configure: impl FnOnce(&mut Command),
) -> io::Result<ExitStatus> {
    // Sourced once at startup; one fixed file per shell, replaced by a rename so that a game shell
    // starting at the same time never sees a partial file. In the state directory it is never left
    // behind in /tmp when a terminal closes.
    let name = format!("init.{}", options.shell.name());
    let init = files::write_atomic(&options.state_dir, &name, options.shell.script().as_bytes())?;

    let isolation = if options.sandbox { Isolation::Landlock } else { Isolation::Off };
    let mut command = Command::new(options.shell.name());
    match options.shell {
        // `--norc` would disable the script and `--noprofile` would drop the player's PATH setup.
        ShellKind::Bash => command.arg("--rcfile").arg(&init).arg("-i"),
        // No config files, universal variables or history writes: the sandbox forbids them anyway.
        ShellKind::Fish => command.args([
            "--no-config",
            "--init-command",
            "function fish_greeting; end; source $SHELLGAME_INIT",
        ]),
    };
    command
        .env(ENV_BIN, &options.binary)
        .env(ENV_INIT, &init)
        .env(ENV_SANDBOX, isolation.name())
        .env(ENV_STATE_DIR, &options.state_dir)
        .env("TMPDIR", "/tmp")
        .env("BASH_SILENCE_DEPRECATION_WARNING", "1")
        // Even inside another game shell the new one must autostart.
        .env_remove(ENV_AUTO_STARTED);
    if locale_is_missing() {
        command.env_remove("LC_ALL");
    }
    if options.sandbox {
        // fish makes its own directories on its first start, which the sandbox forbids, and fish 3.3
        // then warns on every start: make them as fish would, before the shell is confined.
        if options.shell == ShellKind::Fish {
            for home in &options.fish_homes {
                let _ = fs::create_dir_all(home.join("fish"));
            }
        }
        sandbox::confine(&mut command, &options.state_dir)?;
    }
    configure(&mut command);
    command.status()
}
