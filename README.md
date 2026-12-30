# ShellGame

**Learn the terminal by using it.** ShellGame is a course for first-semester students, played in a real
shell: about 80 short levels, from the first `ls` to pipes, permissions and `find`. The game gives you a task,
you solve it with ordinary commands, and it checks the result.

The game speaks Czech; the code and the documentation are in English.

[Install](#install) · [Course outline](https://jdupak.github.io/ShellGame/shellgame/levels/) ·
[How it works](https://jdupak.github.io/ShellGame/shellgame/) · [Contribute](CONTRIBUTING.md) ·
[How this was built](#how-this-was-built)

![A level: go to the directory alpha, find the file in it and submit its name without the extension. Below it, the player has typed cd alpha and ls.](docs/screenshots/level.png)

*A level says what to find or do. Everything below the panel is a normal shell.*

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/jdupak/ShellGame/main/scripts/install.sh | bash
./shellgame
```

The script downloads one program into the current directory. It needs `curl` and `tar`, and no root.
`... | SHELLGAME_INSTALL_DIR="$HOME/bin" bash` installs it somewhere else.

**Linux** on x86_64 or aarch64: Ubuntu 22.04, Debian 12, Fedora, Arch Linux, RHEL 9.6, or newer.
**Windows:** in WSL 2. **macOS** cannot isolate the game (see [below](#mistakes-stay-inside-the-game)), so
there is no download; [build it from source](CONTRIBUTING.md) and start it with `--unsafe`. You also need bash
3.2 or newer, `file`, `less` and `man`, which some containers lack.

## What makes it different

### It is a real shell

`shellgame` starts bash with the game built in, whatever shell you normally use. Tab completion, manual pages and
your own ideas all work. A task usually has more than one solution, and the game looks at the result, not at the
way you got there. A few levels practise one exact `cd` and refuse any other:

![The player typed cd absolute-target. The game refused it: you must use an absolute path, starting with a slash. A line below says that shellgame reset returns you to the start of the level.](docs/screenshots/blocked-cd.png)

*"You must use an absolute path (starting with /)."*

### You are never stuck

Hints come one at a time, from the idea to the command. `shellgame reset` rebuilds the level's files and takes you
back to its start, whatever you have done to them.

![The player typed shellgame hint twice. The first hint says that mkdir creates a directory, the second gives the whole command.](docs/screenshots/hint.png)

*First the idea ("the command `mkdir` creates a new directory"), then the command.*

### Mistakes stay inside the game

You type real commands, and a mistyped `rm` deletes real files. On Linux the game shell and everything started from
it can therefore change files only in `/tmp`, in the game's own directory and in `/dev`; the kernel refuses the rest
([Landlock](https://landlock.io)). Without Landlock (macOS, WSL 1, old kernels, some containers) the game does not
start, unless you ask for it with `shellgame --unsafe`.

This protects you from mistakes, not from a program that tries to get around it; a script can still change the
permissions of your files, for example. See the
[known limits](https://jdupak.github.io/ShellGame/shellgame/sandbox/#known-limits). The isolation also means that
`sudo` and `shellgame update` do not work in the game shell; use another terminal for them.

### Every level can be solved

Each level comes with its solution, and the tests play all of them in a real bash before a release.

## Commands

| Command | What it does |
| --- | --- |
| `shellgame` | start the game; inside it, show the current level |
| `shellgame submit <answer>` | submit an answer; levels that check your files or location take a bare `shellgame submit` |
| `shellgame hint` | one more hint (`-r` repeats the ones you have) |
| `shellgame reset` | rebuild the level and go back to its start |
| `shellgame status` | your progress |
| `shellgame levels` | all levels; `shellgame show 1.7` prints one of them |
| `shellgame resume 3.2` | continue at level 3.2, also on another computer |
| `shellgame exit` | leave the game; the next `shellgame` continues where you were |
| `shellgame update` | install the latest version (outside the game shell) |
| `shellgame remove` | delete the saved game and all level files (asks first) |

`shellgame --help` lists the rest. The saved game is in `~/.config/shellgame`, the level files in
`/tmp/shellgame-$USER`. `NO_COLOR=1` turns colors off.

## Troubleshooting

- **The game refuses every `cd`.** Some levels practise one exact command. `cd` back to the start of the level
  always works, and so does `shellgame reset`.
- **The level files are gone** (a reboot clears `/tmp`). Run `shellgame`: they are created again and your progress
  is kept.
- **"Uložená hra pochází ze starší verze".** The old save is kept as `state-old.json` and a new game starts. Find
  your level with `shellgame levels` and continue with, for example, `shellgame resume 3.2`.
- **"… pochází z novější verze ShellGame".** Run `shellgame update` outside the game shell.
- **The saved game is damaged.** ShellGame never overwrites it. Repair the file that the message names, or start
  over with `shellgame remove`.
- **Something else.** [Open an issue](https://github.com/jdupak/ShellGame/issues) with the output of
  `shellgame --version`, your system, the level and what happened.

## Use it for your own course

ShellGame can be adapted to another language or another course. Texts are written directly in the code, without a
translation layer, so an adaptation is a fork:

| What | Where |
| --- | --- |
| The course: tasks, hints, replies and the contents of exercise files | `src/levels/`, one file per section; `mod.rs` lists them in order |
| Panels, shared replies and the help | `src/ui/screens.rs`, `src/game/messages.rs`, `src/cli.rs` |
| Single messages | most of the other files; `grep -rl '[ěščřžýáíéúů]' src` finds them |
| Where updates come from | `src/session/update.rs`, `scripts/install.sh` |

The engine knows no particular level, so you can replace the whole course. The tests check your levels as they check
these: that each can be solved, that no reply gives the answer away, and more. Some tests quote a Czech message or use
a level of this course and need to change with it. The
[architecture overview](https://jdupak.github.io/ShellGame/shellgame/) and [CONTRIBUTING.md](CONTRIBUTING.md) are the
place to start.

## How this was built

Most of the current code was written by an AI coding agent (Claude Code), and the commits written with it say so. The
maintainer directs the work, makes the design decisions and merges every change.
<!-- TODO(maintainer), before merging: what you read or tested yourself; whether AI helped with the
     earlier Python version; whether students have used it; whether anyone else has reviewed the isolation. -->

Automated checks run on every change: the solution of every level is played through a real shell, and the isolation is
tested on Linux. The isolation protects against mistakes, not attacks; see its
[known limits](https://jdupak.github.io/ShellGame/shellgame/sandbox/#known-limits).

AI-assisted contributions are welcome. Say so in the pull request, and be ready to explain the change.

## License

Copyright (C) 2025-2026 Jakub Dupak <dev@jakubdupak.com>

[GPL-3.0-only](LICENSE). A fork that you publish stays under the same license.
