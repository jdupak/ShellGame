//! Starting the game shell from an ordinary one, and the program on a real terminal: the prompts that
//! wait for Enter, Ctrl-C and a terminal that closes. The commands themselves are tests/cli.rs.

mod support;

use std::fs;
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::process::Command;

use serde_json::json;
use shellgame::game::{PWD_USED, dedent, start_dir};
use shellgame::levels::COURSE;
use shellgame::sandbox;
use shellgame::shell::ENV_WORKSPACE;
use support::game::*;
use support::{BIN, Run, World, have, landlock, squash};

#[test]
fn outside_the_game_shell_the_bare_command_starts_it_confined_unconfined_or_not_at_all() {
    let mut g = World::new();
    let (fakes, log) = (g.tools.join("fakes"), g.root.join("shell.log"));
    fs::create_dir_all(&g.state).unwrap();
    fs::create_dir(&fakes).unwrap();
    let script = format!(
        r#"
            #!/bin/sh
            env > {}
            exit 7
        "#,
        log.display()
    );
    write_script(&fakes.join("bash"), &script);
    g.unset("SHELLGAME_SANDBOX");
    g.set("PATH", format!("{}:{}", fakes.display(), std::env::var("PATH").unwrap()));
    // `--unsafe` starts it as it is; the shell's own exit status is not an error.
    g.run(&["--unsafe"]).code(0);
    let env = fs::read_to_string(&log).unwrap();
    for set in ["SHELLGAME_SANDBOX=off", "TMPDIR=/tmp"] {
        assert!(env.lines().any(|line| line == set), "{set}: {env}");
    }
    // Without it the shell runs confined where Landlock works.
    fs::remove_file(&log).unwrap();
    if landlock() {
        g.run(&[]).code(0);
        assert!(fs::read_to_string(&log).unwrap().contains("SHELLGAME_SANDBOX=landlock\n"));
        fs::remove_file(&log).unwrap();
    }
    // Where it does not, no shell runs unless the player asks for an unconfined one: on a kernel
    // without it, and below 16 rulesets, the most that the kernel stacks.
    let stacked = |game: &mut Command| {
        for _ in 0..if landlock() { 16 } else { 0 } {
            sandbox::confine(game, &g.state).unwrap();
        }
    };
    for hinder in [&stacked as &dyn Fn(&mut Command), &hide_landlock] {
        let run = |args: &[&str]| {
            let mut game = g.command(BIN);
            hinder(&mut game);
            g.exec(game.args(args), "")
        };
        run(&[]).code(1).says("--unsafe");
        assert!(!log.exists(), "a shell was started unconfined");
        run(&["--unsafe"]).code(0);
        fs::remove_file(&log).unwrap();
    }
}

/// Answers the program as a kernel without Landlock does: there is no such system call.
#[cfg(target_os = "linux")]
fn hide_landlock(program: &mut Command) {
    use libc::*;
    // SAFETY: the two functions only fill in a struct.
    let filter = unsafe {
        [
            BPF_STMT((BPF_LD | BPF_W | BPF_ABS) as u16, 0), // the number of the system call
            BPF_JUMP((BPF_JMP | BPF_JEQ | BPF_K) as u16, SYS_landlock_create_ruleset as u32, 0, 1),
            BPF_STMT((BPF_RET | BPF_K) as u16, SECCOMP_RET_ERRNO | ENOSYS as u32),
            BPF_STMT((BPF_RET | BPF_K) as u16, SECCOMP_RET_ALLOW),
        ]
    };
    // SAFETY: the closure only makes two system calls, with a filter that it owns.
    unsafe {
        program.pre_exec(move || {
            let filter =
                sock_fprog { len: filter.len() as u16, filter: filter.as_ptr().cast_mut() };
            if prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
                && prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &filter) == 0
            {
                return Ok(());
            }
            Err(std::io::Error::last_os_error())
        });
    }
}

#[cfg(not(target_os = "linux"))]
fn hide_landlock(_program: &mut Command) {}

#[test]
fn outside_the_game_shell_resume_runs_in_a_new_game_shell_and_listings_start_none() {
    let mut g = World::new();
    g.unset("SHELLGAME_SANDBOX");
    let (fakes, log) = (g.tools.join("fakes"), g.root.join("shell.log"));
    fs::create_dir(&fakes).unwrap();
    write_script(&fakes.join("bash"), &format!("#!/bin/sh\ntouch {}\n", log.display()));
    let path = format!("{}:{}", fakes.display(), std::env::var("PATH").unwrap());
    // Print-only commands never start a shell, `resume` with a level does.
    g.set("PATH", path);
    g.expect(&[
        (&["levels"], 0, "shellgame resume"),
        (&["resume"], 1, &section_title(0)),
        (&["resume", "99"], 1, "shellgame levels"),
        (&["submit", "x"], 1, "Spusťte: shellgame"),
        (&["reset"], 1, "Spusťte: shellgame"),
    ]);
    assert!(!log.exists());
    g.run(&["--unsafe", "resume", "3.2"]);
    assert!(log.exists());
    // In a real shell the player ends up at the level, saved, and the command runs only once.
    let (pos, here) = (at(3, 2), g.root.join("here"));
    g.set("PATH", std::env::var("PATH").unwrap());
    let typed = format!(
        "pwd > '{}'; echo \"[$SHELLGAME_PENDING]\" >> '{}'\nexit\n",
        here.display(),
        here.display()
    );
    let args = ["--unsafe", "resume", &pos.to_string()];
    let run = g.exec(g.command(BIN).args(args), &typed);
    run.code(0).says(&heading(pos));
    let written = fs::read_to_string(&here).unwrap();
    assert_eq!(written, format!("{}\n[]\n", start_dir(pos, &g.ws).display()), "{run:?}");
    assert_eq!(g.state()["level"], "3.2");
    // A wrong answer typed outside shows the level too, and the new shell can record `pwd`. It
    // finds the save from every directory, also when the player gave a relative path.
    let mut state = g.state();
    state["levels"]["3.2"]["started"] = 100.into();
    g.put_state(&state);
    let evidence = g.ws.join(PWD_USED);
    fs::remove_file(&evidence).unwrap();
    let mut submit = g.command(BIN);
    submit.args(["--unsafe", "submit"]).env_remove(ENV_WORKSPACE);
    submit.current_dir(g.state.parent().unwrap());
    submit.env("SHELLGAME_STATE_DIR", g.state.file_name().unwrap());
    let run = g.exec(&mut submit, "pwd\ncd /\nshellgame hint\n");
    run.code(0).says(&heading(pos));
    assert!(evidence.exists(), "{run:?}");
    let progress = g.progress(pos);
    assert_eq!((progress.attempts, progress.hints), (1, 1), "{run:?}");
    assert!(progress.started > 100, "the time away from the game does not count");
}

#[test]
fn the_game_shell_spares_the_history_drops_a_missing_locale_and_closes_with_a_stopped_job() {
    let mut g = World::new();
    g.unset("SHELLGAME_SANDBOX").set("LC_ALL", "xx_YY.UTF-8");
    // More lines than bash keeps by default: the player's own ~/.bashrc, which raises that, is not read.
    let (history, lines) = (g.home.join(".bash_history"), "ls\n".repeat(900));
    fs::write(&history, &lines).unwrap();
    let typed = r#"
        bash -c : 2> ~/warnings
        set -m
        sleep 60 &
        kill -STOP $!
        shellgame exit
        touch ~/still-here
    "#;
    let run = g.exec(g.command(BIN).args(["--unsafe"]), &(dedent(typed) + "\n"));
    run.code(0);
    assert_eq!(fs::read_to_string(&history).unwrap(), lines);
    assert_eq!(fs::read_to_string(g.home.join("warnings")).unwrap(), "");
    assert!(!g.home.join("still-here").exists(), "{run:#?}");
}

/// Runs a binary on a terminal and answers each prompt with the next key. A prompt is the program
/// waiting in non-canonical mode (as `pause` does) after printing something new since the last key.
/// An empty key closes the terminal instead.
/// Unless `capture` is empty, stderr is a pipe, as the shell function makes it a file, and replayed.
/// Prints what the terminal showed (and stderr), the offsets in it where keys were sent, and the status.
const PTY_HELPER: &str = r#"
import fcntl, json, os, pty, select, struct, sys, termios, time
capture, binary, cwd, keys, *args = sys.argv[1:]
keys = [key.encode() for key in json.loads(keys)]
stderr, captured = os.pipe()
pid, fd = pty.fork()
if pid == 0:
    if capture:
        os.dup2(captured, 2)
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 100, 0, 0))
    os.chdir(cwd)
    os.execv(binary, [binary] + args)
os.close(captured)

def waits():
    try:
        return not termios.tcgetattr(fd)[3] & termios.ICANON
    except termios.error:
        return False

out, sent, fresh, streams, deadline = b"", [], True, [stderr, fd], time.time() + 30
while time.time() < deadline:
    ready = select.select(streams, [], [], 0.05)[0]
    if ready:
        try:
            data = os.read(ready[0], 65536)
        except OSError:
            break
        if not data and ready[0] == stderr:
            streams.remove(stderr)
            continue
        if not data:
            break
        out, fresh = out + data, True
    elif keys and fresh and waits():
        sent.append(len(out))
        if not keys[0]:
            os.close(fd)
            break
        os.write(fd, keys.pop(0))
        fresh = False
for _ in range(500):
    done, status = os.waitpid(pid, os.WNOHANG)
    if done:
        break
    time.sleep(0.01)
else:
    os.kill(pid, 9)
    _, status = os.waitpid(pid, 0)
code = os.waitstatus_to_exitcode(status)
sys.stdout.buffer.write(out + ("\nKEYS:%s\nSTATUS:%d" % (json.dumps(sent), code)).encode())
"#;

/// What the program showed on a terminal and at which offsets of it each key was sent.
fn in_pty(g: &World, args: &[&str], keys: &[&str]) -> Option<(Run, Vec<usize>)> {
    pty(g, "capture", args, keys)
}

fn pty(g: &World, capture: &str, args: &[&str], keys: &[&str]) -> Option<(Run, Vec<usize>)> {
    if !have("python3") {
        eprintln!("SKIPPED: python3 is needed for a terminal");
        return None;
    }
    let mut python = g.command("python3");
    if capture.is_empty() {
        python.env_remove("SHELLGAME_REPLAY");
    }
    python.args(["-I", "-c", PTY_HELPER, capture, BIN]).arg(&g.cwd);
    python.arg(json!(keys).to_string()).args(args);
    let text = g.exec(&mut python, "").out;
    let (rest, status) = text.rsplit_once("\nSTATUS:").unwrap_or_else(|| panic!("{text}"));
    let (shown, sent) = rest.rsplit_once("\nKEYS:").unwrap_or_else(|| panic!("{text}"));
    let run = Run { code: status.trim().parse().unwrap(), out: shown.into(), err: shown.into() };
    Some((run, serde_json::from_str(sent).unwrap()))
}

#[test]
fn enter_pages_through_an_intro_and_ctrl_c_stops_it_without_losing_anything() {
    let Some((run, sent)) = in_pty(&World::new(), &[], &["\n"; 8]) else { return };
    run.code(0).says(&section_title(0)).says(&heading(FIRST));
    assert!(!sent.is_empty(), "the intro waited for Enter: {run:#?}");
    // Ctrl-C at the first prompt of an intro with more pages ends the paging, not the command.
    let n = COURSE.iter().position(|s| pages(s.intro) > 1).expect("an intro with several pages");
    let g = World::new();
    let Some((run, sent)) = in_pty(&g, &["resume", &n.to_string()], &["\x03"]) else { return };
    run.code(0).says(&heading(at(n, 1)));
    assert_eq!(sent.len(), 1, "one prompt, then no more pages: {run:#?}");
    // The directives were emitted before the prompt, so Ctrl-C could not lose them.
    let at: Vec<_> = run.err.match_indices("__SHELLGAME_EXEC__").map(|(at, _)| at).collect();
    assert!(!at.is_empty() && at.iter().all(|at| *at < sent[0]), "{run:?}");
    assert_eq!(g.state()["level"], format!("{n}.1"));
}

/// A player who starts another shell in the game shell, or puts the command in a pipe, runs the program
/// without the function that replays directives: it must not print them, nor claim that it moved the
/// player.
#[test]
fn without_the_shell_function_no_directive_reaches_the_terminal() {
    let g = World::started();
    let Some((run, _)) = pty(&g, "", &["reset"], &[]) else { return };
    run.code(0).says("vnořeném shellu").says(&heading(FIRST));
    assert!(!run.err.contains("__SHELLGAME_EXEC__"), "{run:#?}");
    let piped = &g.shell("", &["shellgame reset 2>&1 | cat"]).steps[0].out;
    assert!(!piped.contains("__SHELLGAME_EXEC__") && squash(piped).contains("vnořeném"), "{piped}");
    // Nor may it claim that the game shell closes, or delete the game while that shell goes on.
    for args in [&["exit"][..], &["remove", "--yes"]] {
        pty(&g, "", args, &[]).unwrap().0.code(1).says("vnořeném shellu");
        assert!(g.state_file().exists());
    }
}

#[test]
fn an_intro_missed_when_the_terminal_closes_is_shown_next_time() {
    let (g, next) = (World::started(), FIRST.next().unwrap());
    assert_eq!(next.level, 1, "the first section has one level");
    // Closed at the prompt after the right answer, then on a page of the intro.
    let Some((run, _)) = in_pty(&g, &["submit", &first_answer()], &[""]) else { return };
    run.says(FIRST.level().success).says_not(&section_title(next.section));
    assert!(run.moved_to(&start_dir(next, &g.ws)), "moved before the prompt: {run:#?}");
    assert!(g.progress(FIRST).done.is_some() && g.state()["level"] == next.to_string());
    for args in [&[][..], &["resume", &next.section.to_string()]] {
        let (run, sent) = in_pty(&g, args, &[""]).unwrap();
        run.says(&section_title(next.section)).says_not(&heading(next));
        assert_eq!(sent.len(), 1);
    }
    g.ok(&[], &section_title(next.section)).says(&heading(next));
    g.ok(&[], &heading(next)).says_not(&section_title(next.section));
}
