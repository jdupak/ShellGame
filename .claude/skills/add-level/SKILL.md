---
name: add-level
description: Write, change, move or remove a ShellGame level or section (a `Level { .. ..LEVEL }` struct literal in src/levels/sNN_<section>.rs) and verify it with the course validation and the replay in the game shell. Use when asked to add a level, fix a level's text, hints, answer, checks, cd policy or solution, reorder levels, or add a section.
---

# Add or change a level

The format and every rule (goals, positions, Czech texts, hints, no leaked answers, solutions, vocabulary)
are in `AGENTS.md`, section "Levels". Read it first: this skill is only the procedure and repeats none of it.

## 1. Find the place and the position

- Read the section's goals block (the `//!` comment at the top of its file) and decide which objective the
  level serves. If it serves none, it belongs to another section, or the block changes with it.
- Read the levels around the spot and copy their tone, difficulty and use of the vocabulary.
- Prefer the end of the section's `levels` list, which shifts nothing. Anywhere else the later positions
  shift, and saved games with them: say so in your report and in the commit message.

## 2. Decide what makes the level "solved"

- A discovery the player reports (a name, a content, a count, a size): `answer`. Add `.format("...")` only
  to show the shape of a `parts` answer or how to submit.
- Something the player must do to files or location: `check`, and no answer.
- Both, when the player must do something and report what they found.
- `cd` only for a level that practises one exact movement command; then add `cd_done()` to `check`.

## 3. Write the literal

Copy the shape from AGENTS.md or a neighbor and fill it in this order:

1. `setup`: everything the level needs, what the player may create (`clean`) and the graded permissions.
2. `answer` and `check`, then the replies: what does each likely mistake tell the player?
3. `text`: the goal, numbered steps, how to submit.
4. `hints`: three, from the idea to the command.
5. `success`: one sentence on what the command did.

## 4. Write the solution

Type what a student would type, then replace every answer you read off the screen by a command that finds
it. If that needs a tool the student does not know, reconsider the task.

## 5. Verify

```bash
cargo fmt
cargo test                           # course validation over every level, plus all other suites
cargo test --test e2e -- --exact solutions::3.2   # replay one level (here 3.2), fresh and re-prepared
cargo clippy --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps   # the goals blocks and their links between sections
```

If a validation test fails, it is usually right. Typical causes: an answer inside an error, mistake or
format text; an answer that ends in `/`; a solution that does not end in `shellgame submit`; a level
with neither answer nor check; tabs or text on the first line of an indented raw string; an absolute
or `..` path; a `level-N` or `Sekce N` mention that is not its own section's number (another section is
named by its title).

## 6. After moving, inserting or removing a level or section

Positions shift, so re-read the texts that mention them:

```bash
grep -nE 'level-[0-9]+|[Ss]ekc[ei] [0-9]+' src/levels/*.rs
```

Every hit, in texts, hints, answers (an answer can be `level-1`) and solutions, must match the position
of its own section; go through them one by one.

A new section is a new file `sNN_<name>.rs` with a `pub const SECTION: Section`, declared and listed at
its position in `src/levels/mod.rs`. Its `intro` follows the neighbors: the concept, a mental model, the
commands introduced. Every later section moves one position down: rename its file, and its `level-N`
directory changes too. Then fix the links between the goals blocks and the `pub mod` lines; `cargo doc`
(step 5) flags every stale one.

## 7. Look at it

Play the level the way a student does with the `playtest` skill; `shellgame resume S.L` takes you to it.
