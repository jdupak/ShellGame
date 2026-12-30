# Contributing

Bug reports, corrections of the Czech texts and new levels are welcome. For a wrong or confusing level,
[open an issue](https://github.com/jdupak/ShellGame/issues) with its number (`shellgame status` shows it),
what you typed and what happened. Before a larger change, open an issue first, so that nobody works on
something that does not fit the course.

## Set up

You need [rustup](https://rustup.rs) (it installs the pinned toolchain on first use), a C compiler such as
`gcc` (Rust links with it), bash and `file`.
Work on Linux with Landlock if you can: elsewhere the game runs only with `--unsafe` and the tests of the
isolation are skipped.

```bash
git clone https://github.com/jdupak/ShellGame && cd ShellGame
cargo run              # play the version you are working on
cargo test             # solves every level in a real bash, among other things
```

`cargo run` uses the same saved game as an installed ShellGame. To keep yours, give it another place:
`SHELLGAME_STATE_DIR=~/.cache/shellgame-dev SHELLGAME_WORKSPACE=/tmp/shellgame-dev cargo run`.

## Find your way

- [How the parts work together](https://jdupak.github.io/ShellGame/shellgame/): one page with a diagram of
  what happens on `shellgame`, `cd` and `submit`.
- [AGENTS.md](AGENTS.md): the rules, for people and coding agents alike. Read *Levels* before you touch
  the course and *Invariants* before you touch anything else.

## Your first level

1. Pick a section in `src/levels/`. The comment at the top of its file says what it teaches and what it
   leaves for later; the level has to fit.
2. Copy a neighboring `Level { ... }` and change it: the text, three hints that lead from the idea to the
   command, the files it needs (`setup`), and how it is judged (`answer`, `check` or both). Put it at the
   end of the section if you can: a level in the middle renumbers those after it.
3. Write the `solution`, the commands a student would type. The tests replay it.
4. Run `cargo test`. It checks the format too, for example that no reply gives the answer away.
5. Play it: `cargo run -- resume 3.5` starts the game at the fifth level of section 3 (your saved game moves
   there too, unless you gave it another place, see above). Read the text as a student who knows only the
   levels before it, and submit a wrong answer to see the reply.

## Before you open a pull request

```bash
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
```

Keep one concern per commit and say in its message what changed and why. Code, comments and commit
messages are in English, the texts for players in Czech. If an AI tool wrote a part of the change, say so,
and be ready to explain every line of it.

A merge to `main` is published to students right away, so the maintainer merges.
