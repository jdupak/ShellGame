//! Starting the game from an ordinary shell: whether the game shell may start, and what the player is
//! told when it cannot. The start itself is [`shell::launch`](fn@crate::shell::launch).

use std::process::Command;

use crate::env::Env;
use crate::sandbox;
use crate::session::{FAILURE, OK};
use crate::shell::{self, ENV_PENDING, LaunchOptions};
use crate::ui::{BOLD_RED, Term, screens};

/// Runs the game shell until the player leaves it and returns the exit status of `shellgame`; the
/// shell's own is not a failure. `confined`, it starts only where Landlock works; unconfined only
/// because the player asked for it with `--unsafe`. `pending` is what the new shell runs first.
pub fn start(env: &Env, forced: Option<&str>, confined: bool, pending: Option<String>) -> i32 {
    let term = Term::stdout();
    let fail = |text: &str| {
        term.print(&screens::say(&term, BOLD_RED, text));
        FAILURE
    };
    let Some(binary) = env.exe.clone() else {
        return fail("CHYBA: Nelze zjistit cestu k programu.");
    };
    if confined && !sandbox::probe(&binary, &env.state_dir) {
        term.print(&screens::refusal(&term));
        return FAILURE;
    }
    let options = LaunchOptions {
        shell: shell::detect(forced, env.shell.as_deref()),
        binary,
        state_dir: env.state_dir.clone(),
        fish_homes: [env.config_home.clone(), env.data_home.clone()],
        sandbox: confined,
    };
    let configure = |command: &mut Command| match pending {
        Some(pending) => drop(command.env(ENV_PENDING, pending)),
        None => drop(command.env_remove(ENV_PENDING)),
    };
    match shell::launch(&options, configure) {
        Ok(_) => OK,
        Err(error) => fail(&format!("CHYBA: Nepodařilo se spustit herní shell ({error})")),
    }
}
