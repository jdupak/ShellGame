---
name: release
description: Build and publish ShellGame. Explains how CI turns a push to main into a build-N GitHub release, the dry run with workflow_dispatch, the PUBLISH_MACOS hold-back, and how scripts/install.sh and `shellgame update` pick up releases. Use when asked to release or publish, to test the release pipeline, to enable macOS assets, or to change .github/workflows/ci.yml or scripts/install.sh.
---

# Release

A push to `main` publishes to students: `scripts/install.sh` and `shellgame update` serve the latest
release. **Never push, merge or tag unless the maintainer asked for exactly that.** A dry run needs the
branch on the remote, so it needs their go-ahead too.

## How CI works (`.github/workflows/ci.yml`)

| Job | Runs on | Does |
| --- | --- | --- |
| `test` | ubuntu-24.04 | shellcheck of every tracked `*.sh`, `cargo fmt --check`, `cargo doc` (warnings denied), clippy `-D warnings`, `cargo test --locked` with `SHELLGAME_TEST_LANDLOCK=required`, and the course again in the Czech locale |
| `test-oldest` | an `ubuntu:22.04` container | `cargo test --locked` with Landlock required on the oldest supported Ubuntu (bash 5.1), as an ordinary user. A container, because GitHub retires the runner image in April 2027 |
| `test-macos` | macos-latest | system bash 3.2 first on `PATH`; `cargo test --locked`, and the course again in the Czech locale; the sandbox tests skip (no Landlock). It holds back only `build-macos`. Look at it before a release: a red one does not stop the Linux archives |
| `build` | Linux x86_64 and aarch64, after `test` and `test-oldest` | on a push to the default branch and on `workflow_dispatch`: one archive per target, each holding exactly one file, `shellgame`, which `scripts/install.sh` and `shellgame update` must find under its name; `SHELLGAME_BUILD=build-<run number>` is compiled in and shown by `--version`; the `Smoke test` step runs the built binary and checks that; on Linux, `Smoke test the game shell` checks that the binary is static and that it starts a confined game shell that runs a typed command, saves state and cannot write to the home |
| `build-macos` | macos-latest, after `test` and `test-macos` | the steps of `build` for both macOS targets, non-blocking (x86_64 runs under Rosetta, and only prints a notice when it is missing) |
| `publish` | after `build`, not `build-macos` | push to the default branch only, one run at a time, the others wait: a run whose commit is no longer the tip of the default branch (overtaken, or started again later) publishes nothing; otherwise GitHub release `build-<run number>` with the archives, marked latest |

Assets are `shellgame-{linux,macos}-{x86_64,aarch64}.tar.gz` (static musl on Linux). `scripts/install.sh`
and `shellgame update` download `releases/latest/download/<asset>`, so the names are an interface: do
not rename them. The publish job tags the built commit itself; do not create tags or releases by hand.
The crate version in `Cargo.toml` is not bumped per release.

GitHub cancels a macOS job that gets no runner in 15 minutes ("not acquired by Runner") and marks the
run as failed, whatever `continue-on-error` says. The Linux release does not depend on it; judge a run by
its jobs, and rerun the lost ones with `gh run rerun <id> --failed`.

## Dry run (builds everything, publishes nothing)

```bash
BRANCH=$(git branch --show-current)
gh workflow run ci.yml --ref "$BRANCH"       # the workflow file must exist on the default branch
RUN=$(gh run list -w ci.yml -b "$BRANCH" -e workflow_dispatch -L 1 --json databaseId --jq '.[0].databaseId')
gh run watch "$RUN" --exit-status
D=$(mktemp -d); gh run download "$RUN" -n shellgame-linux-x86_64.tar.gz -D "$D"
tar -tzf "$D/shellgame-linux-x86_64.tar.gz"  # must list only: shellgame
```

Run `gh workflow run` only after the maintainer pushed the branch. Archives of a dry run are workflow
artifacts; the `publish` job is skipped. In the run, the `Smoke test` step of every `build` leg prints
`shellgame <version> (build-<run number>)` (the x86_64 macOS leg may print a no-Rosetta notice instead).

## macOS assets: `PUBLISH_MACOS`

`build-macos` always builds (non-blocking), but `publish` does not wait for it and deletes
`shellgame-macos-*` while the `PUBLISH_MACOS` variable at the top of `ci.yml` is `"false"`. Flip it to
`"true"` only with a green `test-macos` and the maintainer's word. Do these together: drop
`continue-on-error` from `build-macos`, add it to the `needs` of `publish`, flip the variable, and
update the macOS sentence in `README.md` and the macOS message in `scripts/install.sh`.

## Before a release

1. `cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings`, then
   `SHELLGAME_TEST_LANDLOCK=required cargo test --locked`.
2. Playtest (the `playtest` skill): resume, strict cd, reset, the sandbox.
3. Hosted runners have recent kernels, so old Landlock ABIs and kernels without Landlock (Debian 11,
   RHEL 8 and 9.0 to 9.5, Ubuntu 20.04 with its original kernel, WSL 1) are checked by hand: the game
   must isolate as far as the kernel allows, or refuse and explain, and `--unsafe` must start it.
4. The docs site needs Settings > Pages > Source: "GitHub Actions"; without it `docs.yml` fails and the
   links to it in the README lead nowhere.
5. Ask the maintainer to push (a branch for a dry run, `main` for the release).

## After the publish run

`main` serves a new `scripts/install.sh` at once, the archive only after `publish`. When the two do not fit
together (as with the first Rust release, whose installer refuses the Python build before it), nobody can
install the game in between: watch the run, and fix a failed one right away.

```bash
gh release view                              # the newest release, build-<N>: the Linux archives are attached
curl -fsSL https://raw.githubusercontent.com/jdupak/ShellGame/main/scripts/install.sh | SHELLGAME_INSTALL_DIR="$(mktemp -d)" sh
```

The script prints where it installed `shellgame`; `<that path> --version` must report `build-<N>`.
From an older install, `shellgame update` (run outside the game shell) must replace the binary and keep
the save.

## Changing the pipeline or the installer

Keep `scripts/install.sh` POSIX `sh` (students pipe it into `sh` or `bash`; it must also run in dash
and bash 3.2), with its body in functions called from the last line, and clean under `shellcheck`. The `build` job installs
no `musl-tools`: no dependency compiles C (`Cargo.lock` has no `cc` crate), so rustc's bundled musl is
enough; a crate with a C build script would need `musl-tools` in the Linux legs again. Validate edits
locally and prove them with a dry run:

```bash
git ls-files -z '*.sh' | xargs -0 shellcheck   # the "Lint shell scripts" step: every tracked script
uv run --no-project --with pyyaml python -c 'import yaml; yaml.safe_load(open(".github/workflows/ci.yml"))'
```
