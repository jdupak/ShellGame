//! Shorthands for tests of the commands: levels, what a run said and did, and the saved game.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use shellgame::game::{Pos, dedent};
use shellgame::levels::COURSE;
use shellgame::state::Progress;

use super::{BIN, Run, World, squash};

pub const FIRST: Pos = Pos { section: 0, level: 1 };

pub fn at(section: usize, level: usize) -> Pos {
    Pos { section, level }
}

pub fn heading(pos: Pos) -> String {
    format!("{pos}: {}", pos.level().title)
}

pub fn section_title(n: usize) -> String {
    format!("Sekce {n}: {}", COURSE[n].title)
}

/// The answer that completes the first level: what its solution submits, a plain word.
pub fn first_answer() -> String {
    let solution = dedent(FIRST.level().solution);
    let answer = solution.lines().last().and_then(|line| line.strip_prefix("shellgame submit "));
    let answer = answer.expect("the first solution submits an answer").trim_matches(['"', '\'']);
    assert!(!answer.contains(['$', ' ']), "the first answer is a plain word: {answer:?}");
    answer.to_owned()
}

/// The pages of a section's intro: separated by a line `---`.
pub fn pages(intro: &str) -> usize {
    dedent(intro).lines().filter(|line| line.trim() == "---").count() + 1
}

/// An executable script from an indented block of lines (see `dedent`).
pub fn write_script(path: &Path, text: &str) {
    fs::write(path, dedent(text) + "\n").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Run {
    #[track_caller]
    pub fn code(&self, code: i32) -> &Run {
        assert_eq!(self.code, code, "{self:#?}");
        self
    }

    /// `text` appears in stdout, ignoring escapes, box drawing and line folds.
    #[track_caller]
    pub fn says(&self, text: &str) -> &Run {
        assert!(squash(&self.out).contains(&squash(text)), "no {text:?} in {self:#?}");
        self
    }

    #[track_caller]
    pub fn says_not(&self, text: &str) -> &Run {
        assert!(!squash(&self.out).contains(&squash(text)), "{text:?} in {self:#?}");
        self
    }

    /// The directives on stderr, decoded: `verb argument ...`.
    pub fn directives(&self) -> Vec<String> {
        let decode = |word: &str| String::from_utf8(STANDARD.decode(word).unwrap()).unwrap();
        let lines = self.err.lines().filter_map(|l| l.strip_prefix("__SHELLGAME_EXEC__v1 "));
        let join = |line: &str| -> String {
            let words = line.split(' ').enumerate();
            words
                .map(|(i, word)| if i == 0 { word.into() } else { decode(word) })
                .collect::<Vec<_>>()
                .join(" ")
        };
        lines.map(join).collect()
    }

    pub fn moved_to(&self, dir: &Path) -> bool {
        self.directives().contains(&format!("cd {}", dir.display()))
    }
}

impl World {
    /// A game whose intro and level 0.1 were shown.
    pub fn started() -> World {
        let game = World::new();
        game.run(&[]).code(0);
        game
    }

    pub fn run_with(&self, args: &[&str], stdin: &str) -> Run {
        self.exec(self.command(BIN).args(args), stdin)
    }

    /// Runs a command that must succeed and say `text`.
    #[track_caller]
    pub fn ok(&self, args: &[&str], text: &str) -> Run {
        let run = self.run(args);
        run.code(0).says(text);
        run
    }

    /// Runs commands that must end as expected: (arguments, status, a text on stdout).
    #[track_caller]
    pub fn expect(&self, cases: &[(&[&str], i32, &str)]) {
        for (args, code, text) in cases {
            self.run(args).code(*code).says(text);
        }
    }

    pub fn resume(&self, pos: Pos) -> Run {
        self.ok(&["resume", &pos.to_string()], &heading(pos))
    }

    pub fn state(&self) -> Value {
        serde_json::from_slice(&self.raw_state()).unwrap()
    }

    pub fn raw_state(&self) -> Vec<u8> {
        fs::read(self.state_file()).unwrap()
    }

    pub fn state_file(&self) -> PathBuf {
        self.state.join("state.json")
    }

    pub fn put_state(&self, state: &Value) {
        fs::create_dir_all(&self.state).unwrap();
        fs::write(self.state_file(), state.to_string()).unwrap();
    }

    /// The saved game with this current level and nothing completed.
    pub fn put_level(&self, level: &str, finished: bool) {
        self.put_state(&json!({"version": 3, "workspace": self.ws, "level": level, "finished": finished, "levels": {}}));
    }

    /// The saved progress of a level.
    pub fn progress(&self, pos: Pos) -> Progress {
        serde_json::from_value(self.state()["levels"][pos.to_string()].clone()).unwrap()
    }
}
