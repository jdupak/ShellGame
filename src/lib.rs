//! ShellGame is a terminal course: students type real commands in a real bash, and the game prepares
//! the files, judges the result and moves on to the next level. This page explains how the parts work
//! together.
//!
//! * The course, with the goals of every section: [`levels`].
//! * Installing and playing: the [README](https://github.com/jdupak/ShellGame#readme).
//! * Changing the game: [CONTRIBUTING.md](https://github.com/jdupak/ShellGame/blob/main/CONTRIBUTING.md),
//!   and [AGENTS.md](https://github.com/jdupak/ShellGame/blob/main/AGENTS.md) for the rules that every
//!   change has to keep.
//!
//! # One program, two roles
//!
//! **In an ordinary shell** `shellgame` is a launcher ([`launcher`]). It starts a bash of its own, the
//! *game shell*, confined so that it can change files only in `/tmp`, the game's own directory and
//! `/dev` ([`sandbox`]), and waits until the player leaves it. `resume 3.2`, `reset` and `submit` start
//! it too; the other commands, such as `levels` or `update`, do their work without it.
//!
//! **In the game shell** `shellgame ...` runs the same program once per command ([`session`]). It reads
//! the saved game ([`state`]), does its work, prints ([`ui`]) and ends; nothing stays running in the
//! background.
//!
//! No program can change the directory or the variables of the shell that started it. The game shell
//! therefore sources a small script, `src/shell/bash.sh`, and the two talk both ways ([`shell`]):
//!
//! * the script defines functions named `shellgame`, `cd` and `chmod`, which run the program, and `pwd`,
//!   which leaves a file as a sign that the player has used it;
//! * the program answers with *directives*, lines on stderr that ask the script to `cd`, to `export` a
//!   variable or to `exit`.
//!
//! The script only passes messages. Every decision is made in Rust.
//!
//! # What happens in a level
//!
//! ```text
//! the player types       bash.sh                          shellgame, a new process each time
//! ─────────────────────────────────────────────────────────────────────────────────────────────
//! shellgame                                               launcher: can this system confine
//!   (ordinary shell)                                      a shell? Start bash with bash.sh
//!                        run `shellgame` once ──────────► session: load the saved game, create
//!                                                         the level's files, show the text
//!                        cd to the level's start ◄─────── directive `cd`
//!
//! cd docs                `cd-hook pre` ─────────────────► game::cd: does the level allow it?
//!                        stay, or really cd ◄──────────── status 3 blocks, anything else allows
//!                        `cd-hook post` ────────────────► game::cd: note the progress of a drill
//!
//! ls, cat, cp, ...       (not involved: bash runs them as always)
//!
//! shellgame submit 42    `submit 42` ───────────────────► Level::judge: the checks on files and
//!                                                         location, then the answer
//!                                                         wrong: count the attempt, say why
//!                                                         right: save, create the next level's
//!                                                         files, show its text
//!                        cd to the next start ◄────────── directive `cd`
//! ```
//!
//! # Where to look
//!
//! * A level is data, not code: one literal with its text, hints, files, checks and solution
//!   ([`levels`]). The engine that gives the fields meaning is [`game`]; it knows no particular level.
//! * Files are created, checked and deleted only through [`files`] and [`workspace`], which refuse
//!   paths that lead out of the workspace.
//! * The tests replay the solution of every level in a real game shell, so a level that cannot be solved
//!   does not get in.

pub mod cli;
pub mod env;
pub mod files;
pub mod game;
pub mod launcher;
pub mod levels;
pub mod sandbox;
pub mod session;
pub mod shell;
pub mod state;
pub mod ui;
pub mod workspace;

const BUILD: &str = match option_env!("SHELLGAME_BUILD") {
    Some(build) => build,
    None => "dev",
};

/// `shellgame 0.2.0 (build-123)`
pub fn version_line() -> String {
    format!("shellgame {} ({BUILD})", env!("CARGO_PKG_VERSION"))
}
