//! The command line against the real binary, run the way the game shell runs it: with
//! `SHELLGAME_SANDBOX` set, so the directives on stderr show and are decoded here. Every test gets
//! its own world (see support/). Positions come from the course (first strict `cd` level, ...);
//! written down are only where a few sections begin. What the game says is taken from the course
//! (titles, hints, answers), from `messages` or from the screens the binary draws where they have it, so
//! that a reworded text breaks no test.
//! The solutions and strict `cd` levels in the real shells are tests/e2e.rs.

mod support;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;
use shellgame::files::remove_tree;
use shellgame::game::{Pos, messages, start_dir};
use shellgame::levels::COURSE;
use shellgame::state::State;
use shellgame::ui::{Line, Term, plain, screens};
use support::game::*;
use support::{BIN, Run, World, have, squash};

/// The binary draws for 80 columns without color when it has no terminal, as here.
const TERM: Term = Term { width: 80, color: false, stderr: false };

/// The first level that sets files up.
fn with_files() -> Pos {
    Pos::all().find(|pos| !pos.level().setup.is_empty()).unwrap()
}

/// The text of a screen as the binary prints it.
fn screen(lines: Vec<Line>) -> String {
    lines.iter().map(|line| plain(line)).collect::<Vec<_>>().join("\n")
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Every path below a directory.
fn tree(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        found.push(entry.path());
        if entry.file_type().unwrap().is_dir() {
            found.extend(tree(&entry.path()));
        }
    }
    found.sort();
    found
}

#[test]
fn the_first_run_starts_a_game_with_the_intro_and_the_first_level() {
    let g = World::new();
    let r = g.ok(&[], &section_title(0));
    r.says(&heading(FIRST)).says("--unsafe"); // the world runs without the sandbox, and is told so
    let (state, ws) = (g.state(), g.ws.display());
    assert_eq!([&state["version"], &state["level"]], [&json!(3), &json!("0.1")]);
    assert!(state["levels"].as_object().unwrap().keys().eq(["0.1"]));
    let expected = [format!("export SHELLGAME_WORKSPACE {ws}"), format!("cd {ws}/level-0")];
    assert_eq!(r.directives(), expected);
    assert_eq!(r.err.lines().count(), 2, "nothing but the directives");
    // Back at the level, nothing is moved and no intro is shown again.
    let again = g.exec(g.command(BIN).current_dir(start_dir(FIRST, &g.ws)), "");
    again.code(0).says(&heading(FIRST)).says_not(&section_title(0));
    assert!(again.directives().iter().all(|directive| !directive.starts_with("cd ")));
}

#[test]
fn without_a_state_directory_of_its_own_the_game_is_saved_in_the_config_directory() {
    let mut g = World::new();
    g.unset("SHELLGAME_STATE_DIR").run(&[]).code(0);
    assert!(g.home.join(".config/shellgame/state.json").is_file());
}

#[test]
fn answers_are_counted_and_a_right_one_moves_on_into_the_next_section() {
    let g = World::started();
    let reply = FIRST.level().answer.judge(Some("wrong")).unwrap_err();
    // Several words are one answer, a dash is not an option, a missing answer is asked for.
    #[rustfmt::skip]
    g.expect(&[
        (&["submit", "wrong"], 0, &reply), (&["submit", "-5", "a", "b"], 0, &reply),
        (&["submit"], 0, messages::ANSWER_REQUIRED), (&["hint"], 0, FIRST.level().hints[0]),
    ]);
    assert!(g.state()["levels"]["0.1"]["done"].is_null());
    let r = g.ok(&["submit", &first_answer()], FIRST.level().success);
    let done = g.progress(FIRST);
    assert_eq!((done.attempts, done.hints), (3, 1), "every wrong or missing answer counts");
    r.says(&screens::stats(&done));
    r.says(&section_title(1)).says(&heading(at(1, 1)));
    let state = g.state();
    assert_eq!(state["level"], "1.1");
    assert!(state["levels"]["0.1"]["done"].is_u64() && state["levels"]["1.1"]["done"].is_null());
    g.ok(&["status"], "shellgame resume 1.1");
}

#[test]
fn every_hint_shows_the_unlocked_ones_and_one_more_until_none_is_left() {
    let g = World::started();
    let hints = FIRST.level().hints;
    let shown =
        |r: &Run| hints.iter().filter(|hint| squash(&r.out).contains(&squash(hint))).count();
    let saved = || g.state()["levels"]["0.1"]["hints"].clone();
    // Repeating before the first hint unlocks nothing and shows none.
    let r = g.run(&["hint", "-r"]);
    assert_eq!((r.code, shown(&r), saved()), (0, 0, json!(0)), "{r:#?}");
    for n in 1..=hints.len() {
        let r = g.ok(&["hint"], hints[n - 1]);
        assert_eq!(shown(&r), n, "{r:#?}");
        // `--repeat` shows the same hints again without unlocking another.
        let again = g.run(&["hint", "--repeat"]);
        assert_eq!((again.code, shown(&again), saved()), (0, n, json!(n)), "{again:#?}");
    }
    let r = g.run(&["hint"]);
    assert_eq!((r.code, shown(&r), saved()), (0, hints.len(), json!(hints.len())), "{r:#?}");
}

#[test]
fn reset_rebuilds_the_level_and_brings_the_player_back() {
    let (g, pos) = (World::new(), with_files());
    g.resume(pos);
    let root = pos.section_dir(&g.ws);
    let before = tree(&root);
    assert!(before.len() > 1);
    for entry in fs::read_dir(&root).unwrap().flatten() {
        let is_dir = entry.file_type().unwrap().is_dir();
        let gone =
            if is_dir { fs::remove_dir_all(entry.path()) } else { fs::remove_file(entry.path()) };
        gone.unwrap();
    }
    fs::create_dir(root.join("added")).unwrap();
    fs::write(root.join("added/file"), "added").unwrap();
    let r = g.ok(&["reset"], &heading(pos));
    assert!(r.moved_to(&start_dir(pos, &g.ws)));
    assert_eq!(tree(&root), before);
}

/// What a player can do to the directories of the game: (what, damage to the workspace and the
/// section directory, given a directory outside the game).
type Damage = (&'static str, fn(&Path, &Path, &Path));

/// Whatever the player did to the workspace or the section directory, `reset` rebuilds the level,
/// leaves both usable and brings the player to the start. A link is removed, never followed.
#[test]
fn reset_repairs_the_workspace_and_the_section_directory() {
    let pos = with_files();
    let damages: [Damage; 6] = [
        ("chmod 000 on the workspace", |ws, _, _| chmod(ws, 0o000)),
        ("chmod a-x on the workspace", |ws, _, _| chmod(ws, mode(ws) & !0o111)),
        ("a file in place of the workspace", |ws, _, _| {
            remove_tree(ws).unwrap();
            fs::write(ws, "a file").unwrap();
        }),
        ("a link to elsewhere in place of the workspace", |ws, _, outside| {
            remove_tree(ws).unwrap();
            symlink(outside, ws).unwrap();
        }),
        ("a link to elsewhere in place of the section directory", |_, section, outside| {
            remove_tree(section).unwrap();
            symlink(outside, section).unwrap();
        }),
        ("chmod 000 on the section directory", |_, section, _| chmod(section, 0o000)),
    ];
    for (what, damage) in damages {
        let g = World::new();
        g.resume(pos);
        let (section, outside) = (pos.section_dir(&g.ws), g.out.join("outside"));
        let before = tree(&section);
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep"), "keep").unwrap();

        damage(&g.ws, &section, &outside);
        let r = g.run(&["reset"]);

        r.code(0).says(&heading(pos));
        assert!(r.moved_to(&start_dir(pos, &g.ws)), "{what}: {r:#?}");
        for dir in [&g.ws, &section] {
            assert!(!dir.is_symlink() && mode(dir) & 0o700 == 0o700, "{what}: {dir:?}");
        }
        assert_eq!(tree(&section), before, "{what}");
        assert_eq!(tree(&outside), [outside.join("keep")], "{what}: the link was followed");
        assert_eq!(fs::read_to_string(outside.join("keep")).unwrap(), "keep", "{what}");
    }
}

#[test]
fn show_shows_an_assignment_or_an_intro_without_touching_the_game() {
    let g = World::started();
    let before = g.raw_state();
    let (first, second, third) = (heading(FIRST), heading(at(1, 2)), section_title(2));
    // `repeat` is another name for `show`.
    #[rustfmt::skip]
    g.expect(&[
        (&["show"], 0, &first), (&["show", "0.1"], 0, &first), (&["show", "1.2"], 0, &second),
        (&["show", "2"], 0, &third), (&["show", "0"], 0, &section_title(0)),
        (&["repeat"], 0, &first), (&["repeat", "1.2"], 0, &second),
        (&["show", "1.99"], 1, "shellgame levels"), (&["show", "99"], 1, "shellgame levels"),
        (&["show", "x"], 1, "shellgame levels"),
    ]);
    assert_eq!(g.raw_state(), before);
}

#[test]
fn resume_continues_on_another_computer() {
    let g = World::new();
    let r = g.resume(at(3, 2));
    r.says_not(&section_title(3));
    assert!(r.moved_to(&start_dir(at(3, 2), &g.ws)));
    assert!(g.state()["levels"].as_object().unwrap().keys().eq(["3.2"]), "nothing else completed");
    g.ok(&["status"], &screen(screens::resume_hint(&TERM, "3.2")));
    // A section starts with its intro and its first level.
    g.ok(&["resume", "3"], &section_title(3)).says(&heading(at(3, 1)));
    // Without a target the levels are listed; a wrong one leads to them.
    let row = format!("3.1 {}", at(3, 1).level().title);
    g.run(&["resume"]).code(1).says(&section_title(0)).says(&row);
    for target in ["99", "1.99", "x", ""] {
        g.run(&["resume", target]).code(1).says("shellgame levels");
    }
    assert_eq!(g.state()["level"], "3.1");
    let r = g.ok(&["exit"], "shellgame resume 3.1");
    assert_eq!(r.directives(), ["exit"]);
}

#[test]
fn resume_keeps_every_record_and_plays_a_finished_game_on() {
    let g = World::started();
    g.ok(&["submit", &first_answer()], FIRST.level().success);
    let done = g.state()["levels"]["0.1"].clone();
    assert!(done["done"].is_u64());
    g.resume(FIRST);
    assert_eq!(g.state()["levels"]["0.1"], done);
    assert_eq!(g.state()["level"], "0.1");
    // Solving it again keeps the time of the first completion.
    let done = json!({"started": 100, "done": 160, "attempts": 0, "hints": 0});
    g.put_state(&json!({"version": 3, "workspace": g.ws, "level": "0.1", "finished": false, "levels": {"0.1": done}}));
    g.ok(&["submit", &first_answer()], FIRST.level().success);
    assert_eq!(g.state()["levels"]["0.1"], done);
    let begun = json!({"started": 100, "done": null, "attempts": 2, "hints": 1});
    g.put_state(&json!({"version": 3, "workspace": g.ws, "level": "0.1", "finished": true, "levels": {"0.1": done, "1.2": begun}}));
    g.resume(at(1, 1));
    let state = g.state();
    assert_eq!([&state["finished"], &state["level"]], [&json!(false), &json!("1.1")]);
    assert_eq!(state["levels"]["0.1"], done);
    assert!(state["levels"]["1.1"]["started"].as_u64() > Some(0));
    g.resume(at(1, 2));
    assert_eq!(g.state()["levels"]["1.2"], begun, "the clock of a level begun earlier runs on");
}

#[test]
fn levels_lists_every_level_marking_the_saved_and_the_completed_ones() {
    let g = World::new();
    let r = g.ok(&["levels"], "shellgame resume");
    assert!(!g.state_file().exists(), "listing starts no game");
    let rows = |r: &Run| -> Vec<String> {
        r.out.lines().map(squash).filter(|line| !line.is_empty()).collect()
    };
    // Every section and level, in course order; no marks without a game.
    let mut expected = Vec::new();
    for (n, section) in COURSE.iter().enumerate() {
        expected.push(section_title(n));
        let row = |level: usize| format!("{} {}", at(n, level), section.levels[level - 1].title);
        expected.extend((1..=section.levels.len()).map(row));
    }
    let shown = rows(&r);
    let found: Vec<_> =
        expected.iter().map(|text| shown.iter().position(|line| line == text)).collect();
    assert!(
        found.windows(2).all(|pair| pair[0] < pair[1]) && found[0].is_some(),
        "{expected:?}\n{r:#?}"
    );
    r.says_not("▸").says_not("✓");
    // Marks follow the saved game; the section heading is not a row.
    let done = json!({"started": 100, "done": 160, "attempts": 0, "hints": 0});
    let levels = json!({"0.1": done, "1.1": done, "1.2": {"started": 100, "done": null, "attempts": 0, "hints": 0}});
    g.put_state(&json!({"version": 3, "workspace": g.ws, "level": "1.2", "finished": false, "levels": levels}));
    let marked = rows(&g.ok(&["levels"], "shellgame resume"));
    let mark = |pos: Pos| marked.iter().find(|line| line.starts_with(&format!("{pos} "))).unwrap();
    assert!(mark(FIRST).ends_with('✓') && mark(at(1, 1)).ends_with('✓'));
    assert!(mark(at(1, 2)).contains('▸') && !mark(at(1, 2)).contains('✓'));
    assert!(!mark(at(1, 3)).contains(['✓', '▸']));
}

/// A save that its owner cannot read would stop every command, `reset` included.
#[test]
fn the_save_stays_readable_whatever_the_umask_is() {
    let g = World::started();
    let mut hint = g.command("sh");
    hint.args(["-c", r#"umask 777; exec "$0" "$@""#, BIN, "hint"]);
    g.exec(&mut hint, "").code(0);
    assert_eq!(mode(&g.state_file()) & 0o777, 0o600);
    g.run(&["reset"]).code(0);
}

#[test]
fn remove_deletes_the_workspace_and_the_state_after_asking() {
    let g = World::started();
    for answer in ["", "\n", "n\n"] {
        g.run_with(&["remove"], answer).code(1);
        assert!(g.ws.is_dir() && g.state_file().is_file(), "declining deletes nothing");
    }
    let r = g.run_with(&["remove"], "y\n");
    r.code(0);
    assert!(!g.ws.exists() && !g.state_file().exists() && r.directives() == ["exit"]);
    g.run(&["remove", "--yes"]).code(1);
    // While the workspace cannot be deleted, the save stays, so that the player can try again.
    g.run(&[]).code(0);
    chmod(g.ws.parent().unwrap(), 0o555);
    g.run(&["remove", "--yes"]).code(1);
    chmod(g.ws.parent().unwrap(), 0o755);
    assert!(g.state_file().is_file());
    // It works on a damaged state too, which nothing else repairs.
    for damaged in [&b"{ not json"[..], b"\xff\xfe"] {
        g.run(&[]).code(0);
        fs::write(g.state_file(), damaged).unwrap();
        g.run(&[]).code(1).says("shellgame remove");
        assert_eq!(g.raw_state(), damaged);
        g.run(&["remove", "--yes"]).code(0);
        assert!(!g.ws.exists() && !g.state_file().exists());
    }
    // A workspace outside /tmp, directly or behind a link, is left alone; the save goes.
    let (outside, door) = (g.out.join("outside"), g.root.join("door"));
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), "keep").unwrap();
    symlink(&g.out, &door).unwrap();
    for ws in [&outside, &door.join("outside")] {
        g.put_state(&json!({"version": 3, "workspace": ws, "level": "0.1", "finished": false, "levels": {}}));
        let r = g.run(&["remove", "--yes"]);
        assert_eq!(tree(&outside), [outside.join("keep")], "{ws:?}");
        r.code(0);
        assert!(!g.state_file().exists() && r.directives() == ["exit"], "{ws:?}: {r:#?}");
    }
}

/// A link in the workspace or in its place is removed and never followed, also when the path of the
/// workspace ends with a slash.
#[test]
fn a_link_is_never_followed_out_of_the_workspace() {
    for (end, inside) in [("", false), ("/", false), ("", true), ("/", true), ("/.", true)] {
        let mut g = World::new();
        g.set("SHELLGAME_WORKSPACE", format!("{}{end}", g.ws.display()));
        let outside = if inside { &g.root } else { &g.out }.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep"), "keep").unwrap();
        for (args, in_place) in
            [(&["reset"][..], true), (&["remove", "--yes"], true), (&["remove", "--yes"], false)]
        {
            let what = format!("{args:?}, path ends with {end:?}, in place: {in_place}");
            g.run(&[]).code(0);
            if in_place {
                remove_tree(&g.ws).unwrap();
                symlink(&outside, &g.ws).unwrap();
            } else {
                symlink(&outside, g.ws.join("link")).unwrap();
            }
            let r = g.run(args);
            assert_eq!(tree(&outside), [outside.join("keep")], "{what}: the link was followed");
            r.code(0);
            assert!(!g.ws.is_symlink() && g.ws.exists() == (args == ["reset"]), "{what}");
        }
    }
}

#[test]
fn a_saved_game_of_an_older_version_is_set_aside_and_of_a_newer_one_refused() {
    let g = World::new();
    for (old, name) in [("2.0", "state-old.json"), ("2.1", "state-old-2.json")] {
        let old = json!({"version": old, "workspace": g.ws});
        g.put_state(&old);
        let r = g.ok(&[], &heading(FIRST));
        let file = g.state.join(name);
        assert_eq!(fs::read_to_string(&file).unwrap(), old.to_string());
        assert_eq!(g.state()["version"], 3);
        let notice = squash(&screen(screens::retired(&TERM, &file.display().to_string())));
        assert!(squash(&r.out).ends_with(&notice), "not last: {notice:?} in {r:#?}");
    }
    // A save of a newer version is refused and left as it is.
    let newer =
        json!({"version": 4, "workspace": g.ws, "level": "0.1", "finished": false, "levels": {}});
    g.put_state(&newer);
    for args in [&[][..], &["status"], &["hint"]] {
        g.run(args).code(1).says("novější verze").says("shellgame update");
        assert_eq!(g.raw_state(), newer.to_string().into_bytes());
    }
    assert!(!g.state.join("state-old-3.json").exists(), "a newer save is not set aside");
}

#[test]
fn a_finished_game_is_inert() {
    let g = World::started();
    let done = json!({"started": 100, "done": 160, "attempts": 0, "hints": 0});
    let last = Pos::all().last().unwrap().to_string();
    let finished = json!({"version": 3, "workspace": g.ws, "level": last, "finished": true, "levels": {"0.1": done}});
    g.put_state(&finished);
    let complete =
        screen(screens::complete(&TERM, &serde_json::from_value::<State>(finished).unwrap()));
    let before = g.raw_state();
    for args in [&["hint"][..], &["submit", "x"], &["reset"], &[], &["show"]] {
        g.ok(args, &complete).says(&screens::duration(60));
    }
    assert_eq!(g.raw_state(), before);
    g.ok(&["show", "1.2"], &heading(at(1, 2))).says_not(&complete);
    assert_eq!(g.raw_state(), before);
    g.resume(at(1, 1));
    assert_eq!(g.state()["finished"], false, "resuming plays on");
}

#[test]
fn a_position_that_no_longer_exists_resumes_at_the_nearest_following_level() {
    let g = World::started();
    for (saved, resumed) in [("1.99", "2.1"), ("garbage", "0.1")] {
        let resumed: Pos = resumed.parse().unwrap();
        g.put_level(saved, false);
        let r = g.ok(&["hint"], &heading(resumed));
        let notice = squash(&screen(screens::stale(&TERM, saved, resumed)));
        assert!(squash(&r.out).ends_with(&notice), "not last: {notice:?} in {r:#?}");
        let start = start_dir(resumed, &g.ws);
        assert!(start.is_dir() && r.moved_to(&start), "{r:#?}");
        assert_eq!(g.state()["level"], resumed.to_string());
        assert_eq!(g.progress(resumed).hints, 0, "the command was not applied to it");
    }
}

#[test]
fn a_cleared_workspace_is_rebuilt() {
    let (g, pos) = (World::new(), with_files());
    g.resume(pos);
    let before = tree(&g.ws);
    assert!(before.len() > 1);
    fs::remove_dir_all(&g.ws).unwrap();
    g.ok(&["hint"], pos.level().hints[0]);
    assert_eq!(tree(&g.ws), before);
    // The notice names the workspace and comes last, where no screen clears it away.
    fs::remove_dir_all(&g.ws).unwrap();
    let r = g.ok(&[], &heading(pos));
    assert!(squash(&r.out).ends_with(&g.ws.display().to_string()), "{r:#?}");
    assert_eq!(tree(&g.ws), before);
    // So is a level that lost its start directory while the workspace stayed, or cannot enter it.
    fs::remove_dir_all(pos.section_dir(&g.ws)).unwrap();
    assert!(g.ok(&[], &heading(pos)).moved_to(&start_dir(pos, &g.ws)));
    assert_eq!(tree(&g.ws), before);
    chmod(&start_dir(pos, &g.ws), 0o000);
    g.ok(&[], &heading(pos));
    assert_eq!(tree(&g.ws), before);
}

/// The home may be shared by computers that each have a `/tmp` of their own, so the saved game can
/// come back to a workspace it left levels ago. The work and the evidence in it do not count.
#[test]
fn a_workspace_with_the_files_of_another_level_is_prepared_again() {
    let (g, fresh) = (World::new(), World::new());
    let here = Pos::all().max_by_key(|pos| pos.level().setup.len()).unwrap();
    let other = Pos::all().find(|pos| pos.section == here.section && *pos != here).unwrap();
    fresh.resume(here);
    let files = || tree(&fresh.ws).into_iter().filter(|path| path.is_file());
    let twin = |path: &Path| g.ws.join(path.strip_prefix(&fresh.ws).unwrap());
    g.resume(here);
    for args in [&["hint"][..], &["submit"], &[]] {
        files().for_each(|path| fs::remove_file(twin(&path)).unwrap());
        g.resume(other);
        fs::write(g.ws.join(".cd_done"), "").unwrap();
        g.put_level(&here.to_string(), false);
        g.run(args);
        for path in files() {
            assert_eq!(fs::read(twin(&path)).ok(), fs::read(&path).ok(), "{args:?}: {path:?}");
        }
        assert!(!g.ws.join(".cd_done").exists());
        assert_eq!(g.state()["level"], here.to_string(), "{args:?} does not complete it");
    }
    // Once prepared, what the player does there stays.
    let work = twin(&files().next_back().unwrap());
    fs::write(&work, "mine").unwrap();
    g.run(&["submit"]);
    assert_eq!(fs::read_to_string(work).unwrap(), "mine");
}

/// `rm -rf ~` in the game shell spares the home but not the saved game, which the game has to write.
#[test]
fn a_lost_save_starts_a_new_game_and_says_where_the_old_one_was() {
    let (g, pos) = (World::new(), with_files());
    g.resume(pos);
    fs::remove_file(g.state_file()).unwrap();
    let back = format!("shellgame resume {pos}");
    g.ok(&[], &heading(FIRST)).says(&back);
    g.ok(&[], &heading(FIRST)).says_not(&back);
}

/// Somebody else may own the usual name in `/tmp`, or have taken it after the game was saved.
#[test]
fn a_saved_workspace_that_cannot_be_used_gives_way_to_the_given_one() {
    let (g, pos) = (World::new(), with_files());
    let state = json!({"version": 3, "workspace": "/usr/x", "level": pos.to_string(), "finished": false, "levels": {}});
    g.put_state(&state);
    assert!(g.ok(&[], &heading(pos)).moved_to(&start_dir(pos, &g.ws)));
    assert_eq!(g.state()["workspace"], g.ws.to_str().unwrap());
}

/// The directives go to a file in `/tmp`. When it is full, the game must not say that it moved the player.
#[test]
fn a_full_disk_is_told_and_not_taken_for_a_move() {
    let g = World::started();
    let mut sh = g.command("sh");
    let run = g.exec(sh.args(["-c", r#""$0" reset 2> /dev/full"#, BIN]), "");
    if Path::new("/dev/full").exists() {
        run.says("shellgame").says("/tmp").says_not("teleportováni");
    }
}

#[test]
fn a_link_in_place_of_the_next_section_is_replaced_and_never_followed() {
    let g = World::started();
    let (next, outside) = (FIRST.next().unwrap(), g.out.join("outside"));
    assert_ne!(next.section, FIRST.section, "the first section has one level");
    fs::create_dir(&outside).unwrap();
    symlink(&outside, next.section_dir(&g.ws)).unwrap();
    let r = g.ok(&["submit", &first_answer()], FIRST.level().success);
    r.says(&heading(next));
    assert!(r.moved_to(&start_dir(next, &g.ws)));
    let state = g.state();
    assert!(state["levels"]["0.1"]["done"].is_u64() && state["level"] == next.to_string());
    assert!(!next.section_dir(&g.ws).is_symlink() && start_dir(next, &g.ws).is_dir());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "nothing was written through it");
}

#[test]
fn the_hooks_fail_open() {
    // Malformed calls and a missing game block nothing: a broken hook never locks the player in.
    let g = World::new();
    #[rustfmt::skip]
    g.expect(&[
        (&["cd-hook"], 0, ""), (&["cd-hook", "..", "/w"], 0, ""), (&["cd-hook", "pre", "/w"], 0, ""),
        (&["cd-hook", "pre", "/w", "", "--", "/etc"], 0, ""),
    ]);
}

#[test]
fn a_mistyped_command_names_what_was_typed_and_what_was_meant() {
    let g = World::new();
    let r = g.run(&["sumbit", "x"]);
    assert!(r.code == 2 && r.err.contains("'sumbit'") && r.err.contains("'submit'"), "{r:#?}");
    let r = g.run(&["resume", "1.1", "--unsafe"]);
    assert!(r.code == 2 && r.err.contains("'--unsafe' patří před"), "{r:#?}");
}

#[test]
fn update_replaces_the_binary_with_the_downloaded_release() {
    if !have("curl") || !have("tar") {
        return eprintln!("SKIPPED: curl and tar are needed");
    }
    let mut g = World::new();
    let (release, copy, archive) =
        (g.tools.join("release"), g.tools.join("shellgame"), g.root.join("release.tar.gz"));
    fs::create_dir(&release).unwrap();
    let script = r#"
        #!/bin/sh
        echo 'shellgame 9.9.9 (test)'
    "#;
    write_script(&release.join("shellgame"), script);
    let pack = || {
        let mut tar = Command::new("tar");
        tar.arg("-czf").arg(&archive).arg("-C").arg(&release).arg("shellgame");
        assert!(tar.status().unwrap().success());
    };
    pack();
    fs::copy(BIN, &copy).unwrap();
    // What an update that was interrupted left behind.
    fs::create_dir(g.tools.join(".shellgame-update")).unwrap();
    fs::write(g.tools.join(".shellgame-update/shellgame"), "half").unwrap();
    g.set("SHELLGAME_UPDATE_URL", format!("file://{}", archive.display()));
    let run = |g: &World, args: &[&str]| g.exec(g.command(&copy).args(args), "");
    let original = run(&g, &["--version"]).out;
    // Inside the sandbox the binary cannot be replaced, so it does not try.
    g.set("SHELLGAME_SANDBOX", "landlock");
    run(&g, &["update"]).code(1).says("shellgame update");
    assert_eq!(run(&g, &["--version"]).out, original);
    g.unset("SHELLGAME_SANDBOX");
    run(&g, &["update"]).code(0).says("9.9.9");
    assert_eq!(run(&g, &["--version"]).out, "shellgame 9.9.9 (test)\n");
    // A failed download changes nothing, nor does a release that does not run here; no scratch
    // directory is left next to the binary.
    let again = g.tools.join("again");
    fs::copy(BIN, &again).unwrap();
    let broken = r#"
        #!/bin/sh
        echo "shellgame 9.9.9 (test)"
        exit 1
    "#;
    write_script(&release.join("shellgame"), broken);
    pack();
    for url in ["file:///nonexistent.tar.gz", &format!("file://{}", archive.display())] {
        g.set("SHELLGAME_UPDATE_URL", url);
        g.exec(g.command(&again).arg("update"), "").code(1);
        assert_eq!(fs::read(&again).unwrap(), fs::read(BIN).unwrap());
    }
    let names: Vec<_> = fs::read_dir(&g.tools).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert!(names.iter().all(|name| !name.to_string_lossy().starts_with('.')), "{names:?}");
}

#[test]
fn the_version_works_anywhere_and_outside_the_game_shell_nothing_is_replayed() {
    let mut g = World::new();
    g.unset("SHELLGAME_SANDBOX");
    let version = format!("shellgame {} (", env!("CARGO_PKG_VERSION"));
    assert!(g.run(&["--version"]).code(0).out.starts_with(&version));
    assert!(g.run(&["-V"]).code(0).out.starts_with(&version));
    assert!(g.run(&["levels"]).code(0).err.is_empty());
    g.run(&["exit"]).code(1);
    g.run(&["status"]).code(1);
    assert!(!g.state_file().exists(), "`status` starts no game");
    g.put_level("0.1", false);
    assert!(g.run_with(&["remove"], "y\n").code(0).err.is_empty());
}

#[test]
fn a_workspace_outside_tmp_and_a_state_directory_above_home_are_refused() {
    let mut g = World::new();
    symlink("/usr", g.root.join("link")).unwrap();
    for workspace in [g.root.join("link/ws"), "/var/sg-test".into(), "/tmp".into()] {
        g.set("SHELLGAME_WORKSPACE", workspace);
        g.run(&[]).code(1);
        assert!(!g.state.exists());
    }
    for state_dir in [g.home.clone(), g.out.clone()] {
        g.set("SHELLGAME_STATE_DIR", &state_dir).unset("SHELLGAME_WORKSPACE");
        g.run(&[]).code(1);
        assert!(!state_dir.join("state.json").exists());
    }
}
