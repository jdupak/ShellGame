//! What every `shellgame` command does, on top of the course ([`crate::game`]), the saved game
//! ([`crate::state`]) and the screens ([`crate::ui`]).
//!
//! The wrapping shell is asked to export variables and to `cd` with directives, which are emitted
//! *before* any Enter prompt, so a Ctrl-C at the prompt (which ends it like Enter) cannot lose them.
//! The player's directory is tracked in memory and updated whenever the game moves them, so a
//! second check in the same run neither repeats the directive nor the notice.

mod update;

use std::borrow::Cow;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anstyle::Style;
use rustix::fs::{Access, access};

use crate::env::Env;
use crate::files::{self, canonical};
use crate::game::{self, CdMove, Ctx, Pos, cd, dedent, messages};
use crate::levels::COURSE;
use crate::sandbox::Isolation;
use crate::shell::{Directives, ENV_WORKSPACE};
use crate::state::{self, Progress, Saved, State};
use crate::ui::{
    DIM, DIM_VIOLET, GREEN, Line, PLAIN, RED, Term, YELLOW, markdown, prompt, screens, span, words,
};
use crate::{version_line, workspace};

pub const OK: i32 = 0;
/// A command that could not do what was asked: no game, an unknown level, an error, a declined `remove`.
pub const FAILURE: i32 = 1;
/// A `cd` or `chmod` that is refused.
pub const BLOCKED: i32 = 3;

const FIRST: Pos = Pos { section: 0, level: 1 };

/// Why a command stops early.
pub enum Halt {
    /// The player has been told already.
    Exit(i32),
    /// Something broke: a red panel, status [`FAILURE`].
    Fail(String),
}

impl From<io::Error> for Halt {
    fn from(error: io::Error) -> Halt {
        Halt::Fail(messages::fill(messages::FILESYSTEM_ERROR, error))
    }
}

/// A message that is ready for the player.
impl From<String> for Halt {
    fn from(message: String) -> Halt {
        Halt::Fail(message)
    }
}

pub type Flow<T = ()> = Result<T, Halt>;

/// What a saved game needed before it could go on.
#[derive(Clone, Copy, PartialEq)]
enum Repair {
    Nothing,
    /// The workspace was gone or held the files of another level.
    Workspace,
    /// The saved position no longer exists; the game is now at another level.
    Position,
}

/// The nearest level at or after a saved position that no longer exists; the last level if none follows.
fn nearest_level(saved: &str) -> Pos {
    let number = |digits: &str| digits.parse().ok();
    let (section, level) =
        saved.split_once('.').and_then(|(s, l)| Some((number(s)?, number(l)?))).unwrap_or((0, 0));
    Pos::all()
        .find(|pos| *pos >= Pos { section, level })
        .or_else(|| Pos::all().last())
        .unwrap_or(FIRST)
}

/// The directory a `cd` call names: its first non-option argument (`-` is a target, `--` ends the
/// options, a bare `cd` has the target `""`).
fn cd_target(args: &[OsString]) -> Cow<'_, str> {
    let mut options = true;
    for arg in args.iter().map(|arg| arg.to_string_lossy()) {
        match arg.as_ref() {
            "--" if options => options = false,
            option if options && option.starts_with('-') && option.len() > 1 => {}
            _ => return arg,
        }
    }
    "".into()
}

pub struct Session<'a> {
    env: &'a Env,
    term: Term,
    shell: Directives,
    /// Where the player's shell is.
    cwd: Option<PathBuf>,
    /// The player stands in a directory that preparing a level may have deleted and created again.
    /// The shell still holds the old one, so the next teleport is a `cd` even to the same path.
    recreated: bool,
    /// What the player must not miss (an old saved game set aside, a level that moved, a rebuilt
    /// workspace, a failed setup): told at the end of the command, after any screen that clears the
    /// terminal.
    notices: Vec<Line>,
}

impl<'a> Session<'a> {
    pub fn new(env: &'a Env) -> Session<'a> {
        Session {
            env,
            term: Term::stdout(),
            shell: Directives::new(env.replayed),
            cwd: env.cwd.clone(),
            recreated: false,
            notices: Vec::new(),
        }
    }

    /// The exit status of a finished command; a failure is shown as a red panel. The notices
    /// come last, so no screen clears them away.
    pub fn finish(&self, result: Flow) -> i32 {
        let code = match result {
            Ok(()) => OK,
            Err(Halt::Exit(code)) => code,
            Err(Halt::Fail(message)) => {
                let lost = self.env.cwd.is_none().then(|| format!("\n\n{}", messages::CWD_MISSING));
                self.print(screens::error(&self.term, &(message + &lost.unwrap_or_default())));
                FAILURE
            }
        };
        self.term.print(&self.notices);
        code
    }

    fn print(&self, lines: Vec<Line>) {
        self.term.print(&lines);
    }

    fn say(&self, style: Style, text: &str) {
        self.print(screens::say(&self.term, style, text));
    }

    /// Tells the player and stops the command with `code`.
    fn stop<T>(&self, style: Style, text: &str, code: i32) -> Flow<T> {
        self.say(style, text);
        Err(Halt::Exit(code))
    }

    fn ctx<'s>(&'s self, state: &'s State, pos: Pos) -> Ctx<'s> {
        Ctx::new(&state.workspace, pos, self.cwd.clone(), &self.env.home)
    }

    fn save(&self, state: &State) -> Flow {
        Ok(state.save(&self.env.state_dir)?)
    }

    /// The saved game, if there is one. A file of an older version is set aside, with a notice at the
    /// end of the command, and counts as none.
    fn load(&mut self) -> Flow<Option<State>> {
        match state::load(&self.env.state_dir)? {
            Saved::Game(state) => Ok(Some(state)),
            Saved::None => Ok(None),
            Saved::Old => {
                let file = state::retire(&self.env.state_dir)?;
                self.notices.extend(screens::retired(&self.term, &file.to_string_lossy()));
                Ok(None)
            }
        }
    }

    /// The saved game, for a command that needs one.
    fn require_game(&mut self) -> Flow<State> {
        match self.load()? {
            Some(state) => Ok(state),
            None => self.stop(YELLOW, "Hra ještě nezačala. Spusťte: shellgame", FAILURE),
        }
    }

    /// The saved game and its level, for a command about the current level. The command does not run
    /// when the game is finished (the completion screen is shown instead) or when the saved position
    /// no longer exists (the level it was moved to is).
    fn require_playable(&mut self) -> Flow<(State, Pos)> {
        let state = self.require_game()?;
        if state.finished {
            self.print(screens::complete(&self.term, &state));
            return Err(Halt::Exit(OK));
        }
        match self.make_playable(state)? {
            (state, pos, Repair::Position) => self.enter(state, pos).and(Err(Halt::Exit(OK))),
            (state, pos, _) => Ok((state, pos)),
        }
    }

    /// Makes a loaded game playable: a position that no longer exists becomes the nearest following
    /// level, a vanished workspace (a cleared `/tmp`) is rebuilt and one with the files of another level
    /// (the game went on on another computer) prepared again, each with a notice. A saved workspace that
    /// is not the player's own any more gives way to the one this process was given.
    fn make_playable(&mut self, mut state: State) -> Flow<(State, Pos, Repair)> {
        let taken = workspace::check(&state.workspace).is_err();
        if taken {
            state.workspace = self.env.workspace.clone();
        }
        let missing = !fs::symlink_metadata(&state.workspace).is_ok_and(|meta| meta.is_dir());
        workspace::ensure(&state.workspace)?;
        let (pos, moved) =
            state.pos().map_or_else(|| (nearest_level(&state.level), true), |pos| (pos, false));
        if moved {
            self.notices.extend(screens::stale(&self.term, &state.level, pos));
            state.level = pos.to_string();
        }
        if taken || moved {
            self.save(&state)?;
        }
        let unprepared = game::prepared(&state.workspace) != Some(pos);
        if missing || (unprepared && !moved) {
            let what = match missing {
                true => "⚠ Pracovní prostor byl smazán (např. restart systému), hra ho obnovila",
                false => "⚠ V pracovním prostoru nebyly soubory tohoto levelu, hra je připravila",
            };
            let text = format!("{what}: {}", state.workspace.display());
            self.notices.extend(screens::say(&self.term, YELLOW, &text));
        }
        let repair = match (moved, unprepared) {
            (true, _) => Repair::Position,
            (false, true) => Repair::Workspace,
            (false, false) => return Ok((state, pos, Repair::Nothing)),
        };
        self.prepare_or_report(pos, &state.workspace);
        // The player stood in what was replaced: bring them back, whatever the command is.
        if (self.cwd.is_none() || self.recreated)
            && let Some(dir) = self.move_player(&state, pos)
        {
            self.notices.extend(screens::teleport(&self.term, &dir.to_string_lossy()));
        }
        Ok((state, pos, repair))
    }

    fn prepare(&mut self, pos: Pos, workspace: &Path) -> io::Result<()> {
        let root = canonical(&pos.section_dir(workspace));
        if self.cwd.as_ref().is_some_and(|cwd| cwd.starts_with(&root)) {
            self.recreated = true;
        }
        game::prepare(pos, workspace)
    }

    /// Prepares a level, with a notice when that fails; true if it worked.
    fn prepare_or_report(&mut self, pos: Pos, workspace: &Path) -> bool {
        let prepared = self.prepare(pos, workspace);
        if let Err(error) = &prepared {
            self.notices.extend(screens::setup_error(&self.term, pos, &error.to_string()));
        }
        prepared.is_ok()
    }

    /// Inside the game, but not in the game shell itself: in another shell started from it or in a
    /// pipe. Nothing the game asks for would be done there, nor does it learn of `cd` and `pwd`.
    fn detached(&self) -> bool {
        self.env.sandbox.is_some() && !self.env.replayed
    }

    fn warn_detached(&mut self) {
        let text = "Příkaz shellgame běží ve vnořeném shellu nebo v rouře: hra vás odtud nemůže přesunout a neví o vašich příkazech cd a pwd. Jste-li ve vnořeném shellu, ukončete ho příkazem exit. V herním shellu pak spusťte samotné shellgame.";
        self.notices.extend(screens::say(&self.term, YELLOW, text));
    }

    /// Asks the shell to `cd` to the start of the level unless the player is there; returns the
    /// directory to announce when they were moved.
    fn teleport(&mut self, pos: Pos, workspace: &Path) -> Option<PathBuf> {
        let start = game::start_dir(pos, workspace);
        let target = canonical(&start);
        let there = self.cwd.as_deref() == Some(target.as_path());
        if there && !self.recreated {
            return None;
        }
        if !self.env.replayed {
            if self.detached() {
                self.warn_detached();
            }
            return None;
        }
        let told = self.shell.cd(&start);
        self.recreated = false;
        if !told {
            let text = "⚠ Hra vás nemohla přesunout, nejspíš je plný disk s /tmp. Smažte velké soubory, které jste v /tmp vytvořili, a spusťte shellgame.";
            self.notices.extend(screens::say(&self.term, RED, text));
        }
        if !told || !start.is_dir() {
            return None;
        }
        self.cwd = Some(target);
        (!there).then_some(start)
    }

    /// Tells the shell where the workspace is and moves it to the start of the level; returns the
    /// directory to announce, like `teleport`.
    fn move_player(&mut self, state: &State, pos: Pos) -> Option<PathBuf> {
        self.shell.export(ENV_WORKSPACE, &state.workspace);
        self.teleport(pos, &state.workspace)
    }

    fn clear(&self) {
        if self.env.escapes {
            self.term.clear();
        }
    }

    /// Pages of a section's intro, Enter between them; false when Ctrl-C stopped the paging.
    fn show_intro(&mut self, section: usize) -> bool {
        let text = dedent(COURSE[section].intro);
        let pages = markdown::pages(&text);
        pages.iter().enumerate().all(|(index, page)| {
            if index > 0 && !prompt::pause(&mut self.term) {
                return false;
            }
            self.clear();
            self.print(screens::intro_page(&self.term, section, page, index + 1, pages.len()));
            true
        })
    }

    /// The assignment, and the line about the isolation of the game shell.
    fn show_level(&self, pos: Pos) {
        self.clear();
        self.print(screens::level(&self.term, pos));
        self.print(screens::banner(&self.term, self.env.sandbox));
    }

    /// Shows a level the player has arrived at, after its section's intro with `intro`, and starts the
    /// level's clock. The game is read again for that: while the intro waited for Enter, the player
    /// may have played on in another terminal.
    fn show_arrival(&mut self, pos: Pos, notice: Option<PathBuf>, intro: bool) -> Flow {
        if intro && self.show_intro(pos.section) {
            prompt::pause(&mut self.term);
        }
        if let Saved::Game(mut state) = state::load(&self.env.state_dir)?
            && state.pos() == Some(pos)
            && state.arrive(pos)
        {
            self.save(&state)?;
        }
        self.show_level(pos);
        if let Some(dir) = notice {
            self.print(screens::teleport(&self.term, &dir.to_string_lossy()));
        }
        Ok(())
    }

    /// Puts the player at the saved level: the shell is moved, the screens are shown.
    fn enter(&mut self, state: State, pos: Pos) -> Flow {
        let notice = self.move_player(&state, pos);
        self.show_arrival(pos, notice, state.intro_due(pos))
    }

    /// `shellgame` inside the game shell: the current level, a new game on the first run.
    pub fn play(&mut self) -> Flow {
        let Some(state) = self.load()? else {
            return self.first_run();
        };
        if state.finished {
            self.print(screens::complete(&self.term, &state));
            self.print(screens::banner(&self.term, self.env.sandbox));
            return Ok(());
        }
        let (state, pos, repair) = self.make_playable(state)?;
        // The start directory is gone, or the player cannot enter it any more.
        let start = game::start_dir(pos, &state.workspace);
        if repair == Repair::Nothing && access(&start, Access::EXEC_OK).is_err() {
            self.prepare_or_report(pos, &state.workspace);
        }
        self.enter(state, pos)
    }

    fn first_run(&mut self) -> Flow {
        let workspace = self.env.workspace.clone();
        workspace::ensure(&workspace)?;
        // `remove` deletes both, so a workspace without a saved game means that the save was lost.
        if let Some(last) = game::prepared(&workspace).filter(|pos| *pos != FIRST) {
            self.notices.extend(screens::lost(&self.term, last));
        }
        let state = State::new(workspace, FIRST);
        self.prepare_or_report(FIRST, &state.workspace);
        self.save(&state)?;
        self.print(screens::init(&self.term, &self.env.user, &state.workspace.to_string_lossy()));
        self.enter(state, FIRST)
    }

    /// The hints unlocked so far and the next one, if there is one left; with `repeat` only the
    /// unlocked ones.
    pub fn hint(&mut self, repeat: bool) -> Flow {
        let (mut state, pos) = self.require_playable()?;
        let texts = pos.level().hints;
        let mut shown = (state.progress_mut(pos).hints as usize).min(texts.len());
        if repeat && shown == 0 {
            self.say(YELLOW, "Zatím jste v tomto levelu žádnou nápovědu neodemkli.");
            self.print(screens::cmd_note(
                &self.term,
                "První odemknete příkazem: ",
                "shellgame hint",
            ));
            self.print(vec![Line::new()]);
            return Ok(());
        }
        if !repeat && shown < texts.len() {
            shown += 1;
            state.progress_mut(pos).hints += 1;
            self.save(&state)?;
        }
        self.print(screens::hints(&self.term, texts, shown));
        Ok(())
    }

    /// A wrong answer is counted and explained; a right one is recorded and the game moves on.
    pub fn submit(&mut self, answer: Option<String>) -> Flow {
        let (mut state, pos) = self.require_playable()?;
        if let Err(message) = pos.level().judge(&self.ctx(&state, pos), answer.as_deref()) {
            let changed = pos.level().files_changed(&self.ctx(&state, pos));
            let intro = state.intro_due(pos);
            state.progress_mut(pos).attempts += 1;
            self.save(&state)?;
            if self.env.pending.is_some() {
                // Typed outside the game shell, which starts for it: the player has seen no level
                // yet, and the new shell does not know the workspace.
                self.shell.export(ENV_WORKSPACE, &state.workspace);
                self.show_arrival(pos, None, intro)?;
            }
            self.print(screens::failure(&self.term, &message, changed));
            if self.detached() {
                self.warn_detached();
            }
            return Ok(());
        }
        // A level solved again after `resume` keeps the time of its first completion.
        state.progress_mut(pos).done.get_or_insert_with(state::now);
        let done = state.progress_mut(pos).clone();
        self.advance(state, pos, done)
    }

    fn show_success(&self, pos: Pos, done: &Progress) {
        self.print(screens::success(&self.term, &dedent(pos.level().success), done));
    }

    /// Leaves `pos` with ONE atomic save (the completion and the next position), so a next level
    /// that cannot be prepared never costs the player their progress.
    fn advance(&mut self, mut state: State, pos: Pos, done: Progress) -> Flow {
        let Some(next) = pos.next() else {
            state.finished = true;
            self.save(&state)?;
            self.show_success(pos, &done);
            self.print(screens::complete(&self.term, &state));
            return Ok(());
        };
        state.level = next.to_string();
        self.save(&state)?;
        let ready = self.prepare_or_report(next, &state.workspace);
        let notice = if ready { self.move_player(&state, next) } else { None };
        self.show_success(pos, &done);
        prompt::pause(&mut self.term);
        if ready {
            self.show_arrival(next, notice, next.section != pos.section)?;
        }
        Ok(())
    }

    /// Rebuilds the level and puts the player back at its start, wherever they wandered off to. What
    /// they added goes too: the text counts and describes only the level's own files.
    pub fn reset(&mut self) -> Flow {
        let (state, pos) = self.require_playable()?;
        let cleared = files::remove_tree(&pos.section_dir(&state.workspace));
        if let Err(error) = cleared.and_then(|()| self.prepare(pos, &state.workspace)) {
            return self.stop(RED, &format!("Chyba při obnově levelu: {error}"), FAILURE);
        }
        let notice = self.move_player(&state, pos);
        self.show_level(pos);
        self.say(GREEN, &format!("✓ Level {pos} byl resetován."));
        if let Some(dir) = notice {
            self.print(screens::teleport(&self.term, &dir.to_string_lossy()));
        }
        Ok(())
    }

    /// The position a command line names: `S.L`, or `S` for the first level of a section.
    fn position(&self, target: &str) -> Flow<Pos> {
        target.parse().map_err(|error| {
            self.say(RED, &format!("Chyba: {error}"));
            self.print(screens::cmd_note(&self.term, "Seznam levelů: ", "shellgame levels"));
            self.print(vec![Line::new()]);
            Halt::Exit(FAILURE)
        })
    }

    /// Shows the assignment of a level (`S.L`) or the intro of a section (`S`) again, the current
    /// level's assignment without a target (the completion screen once the course is finished); the
    /// game is not touched.
    pub fn show(&mut self, target: Option<&str>) -> Flow {
        let Some(target) = target else {
            let (_, current) = self.require_playable()?;
            self.show_level(current);
            return Ok(());
        };
        self.require_game()?;
        let pos = self.position(target)?;
        if target.contains('.') {
            self.show_level(pos);
        } else {
            self.show_intro(pos.section);
            self.print(vec![Line::new()]);
        }
        Ok(())
    }

    /// Continues at a level (`S.L`) or at the first level of a section after its intro (`S`),
    /// starting a game if there is none. Every record is kept (earlier levels are not marked
    /// completed), the level's clock starts if it has not, a finished game is open again.
    /// Without a valid target: the error and the levels to choose from.
    pub fn resume(&mut self, target: Option<&str>) -> Flow {
        let Some(target) = target else {
            self.say(RED, "Chyba: Chybí pozice levelu.");
            self.print(screens::cmd_note(&self.term, "Použití: ", "shellgame resume <S.L | S>"));
            let state = self.load()?;
            self.print(screens::levels(&self.term, state.as_ref()));
            return Err(Halt::Exit(FAILURE));
        };
        let pos = self.position(target)?;
        let mut state = match self.load()? {
            Some(state) => state,
            None => State::new(self.env.workspace.clone(), pos),
        };
        workspace::ensure(&state.workspace)?;
        state.finished = false;
        state.level = pos.to_string();
        if !self.prepare_or_report(pos, &state.workspace) {
            return Err(Halt::Exit(FAILURE));
        }
        self.save(&state)?;
        let notice = self.move_player(&state, pos);
        self.show_arrival(pos, notice, !target.contains('.'))?;
        self.say(GREEN, &format!("✓ Pokračujete od levelu {pos}."));
        Ok(())
    }

    /// Every level, with the saved position and the completed ones marked; works without a game.
    pub fn levels(&mut self) -> Flow {
        let state = self.load()?;
        self.print(screens::levels(&self.term, state.as_ref()));
        Ok(())
    }

    pub fn status(&mut self) -> Flow {
        let state = self.require_game()?;
        self.print(screens::status(&self.term, &state));
        Ok(())
    }

    /// Stops a command that closes the game shell where it could not.
    fn require_attached(&self) -> Flow {
        if self.detached() {
            let text = "Odtud hru ukončit nejde: příkaz shellgame běží ve vnořeném shellu nebo v rouře. Jste-li ve vnořeném shellu, ukončete ho příkazem exit. V herním shellu pak příkaz zopakujte samostatně.";
            return self.stop(YELLOW, text, FAILURE);
        }
        Ok(())
    }

    /// Deletes the workspace (only inside `/tmp`, and only the player's own) and the saved game,
    /// whatever its state; closes the game shell. When deleting the workspace fails, the save stays,
    /// so that the player can try again. A declined confirmation is a failure.
    pub fn remove(&mut self, yes: bool) -> Flow {
        self.require_attached()?;
        if !self.env.state_dir.join(state::FILE).exists() {
            return self.stop(YELLOW, "Není co odstranit: hra ještě nezačala.", FAILURE);
        }
        let workspace =
            state::workspace_of(&self.env.state_dir).unwrap_or_else(|| self.env.workspace.clone());
        let question = format!(
            "Opravdu chcete odstranit uloženou hru a adresář {} se vším, co je v něm?",
            workspace.display()
        );
        if !yes && !prompt::confirm(&question) {
            return self.stop(YELLOW, "Odstranění zrušeno. Žádná data nebyla smazána.", FAILURE);
        }
        let refused = workspace::remove(&workspace)?;
        state::remove(&self.env.state_dir)?;
        match refused {
            None => self.say(GREEN, "Stav ShellGame a pracovní prostor odstraněny."),
            Some(why) => {
                let text = format!("Stav ShellGame odstraněn, pracovní prostor ne. {why}");
                self.say(YELLOW, &text);
            }
        }
        self.shell.exit();
        Ok(())
    }

    pub fn exit(&mut self) -> Flow {
        if self.env.sandbox.is_none() {
            return self.stop(YELLOW, "Nejste v herním shellu, není z čeho odejít.", FAILURE);
        }
        self.require_attached()?;
        self.say(YELLOW, "Ukončuji ShellGame...");
        if let Ok(Saved::Game(state)) = state::load(&self.env.state_dir)
            && !state.finished
        {
            let text = format!("Až hru znovu spustíte, budete pokračovat levelem {}.", state.level);
            self.say(PLAIN, &text);
            self.print(screens::resume_hint(&self.term, &state.level));
            self.print(vec![Line::new()]);
        }
        self.shell.exit();
        Ok(())
    }

    pub fn update(&mut self) -> Flow {
        if self.env.sandbox == Some(Isolation::Landlock) {
            return self.stop(
                RED,
                "Aktualizaci spusťte mimo herní shell: ukončete hru příkazem shellgame exit a ke spouštěcímu příkazu přidejte update (např. ./shellgame update).",
                FAILURE,
            );
        }
        self.say(DIM, "Hledám nejnovější verzi ShellGame...");
        let old = version_line();
        match update::run(self.env, &old) {
            Ok(Some(new)) => {
                self.say(GREEN, &format!("✓ ShellGame byl aktualizován: {old} -> {new}"))
            }
            Ok(None) => self.say(GREEN, &format!("Již používáte nejnovější verzi: {old}")),
            Err(update::Failed { why, installer }) => {
                self.say(RED, &why);
                if installer {
                    let command =
                        [words(DIM, "Aktualizaci můžete provést znovu instalačním skriptem:")];
                    self.print(screens::note(&self.term, &command));
                    self.print(vec![vec![span(format!("   {}", update::INSTALLER), DIM_VIOLET)]]);
                }
                return Err(Halt::Exit(FAILURE));
            }
        }
        Ok(())
    }

    /// The saved game, for a hook. Hooks fail open: without a readable game at a level that exists
    /// there is nothing to enforce, and the player's `cd` goes on.
    fn hook_game(&self) -> Option<(State, Pos)> {
        let Ok(Saved::Game(state)) = state::load(&self.env.state_dir) else {
            return None;
        };
        let pos = state.pos()?;
        Some((state, pos))
    }

    /// `cd-hook pre <pwd> <prev> -- <cd args...>`, before a move: [`BLOCKED`], with the reason on
    /// stderr, when the level forbids it. `prev` is where `cd -` would go, empty when unknown.
    pub fn before_cd(&self, pwd: &Path, prev: &Path, args: &[OsString]) -> i32 {
        let Some((state, pos)) = self.hook_game() else {
            return OK;
        };
        if args.first().is_some_and(|arg| arg == "--help" || arg == "-h") {
            return OK; // Only prints the help; it would look like a bare `cd`.
        }
        let (target, ctx) = (cd_target(args), self.ctx(&state, pos));
        let prev = Some(prev).filter(|dir| dir.is_absolute());
        match cd::before(pos, &CdMove { target: &target, pwd, prev, dest: None, ctx: &ctx }) {
            Ok(()) => OK,
            Err(message) => {
                let term = Term::stderr();
                term.print(&screens::cd_block(&term, pos, &message));
                BLOCKED
            }
        }
    }

    /// `cd-hook post <old pwd> <new pwd> -- <cd args...>`, after a move: records its evidence.
    pub fn after_cd(&self, pwd: &Path, dest: &Path, args: &[OsString]) {
        let Some((state, pos)) = self.hook_game() else {
            return;
        };
        let (target, ctx) = (cd_target(args), self.ctx(&state, pos));
        let dest = Some(dest).filter(|dir| dir.is_absolute());
        cd::after(pos, &CdMove { target: &target, pwd, prev: None, dest, ctx: &ctx });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cd_target_is_the_first_non_option_argument() {
        let target = |args: &[&str]| {
            cd_target(&args.iter().map(OsString::from).collect::<Vec<_>>()).into_owned()
        };
        assert_eq!(
            [target(&[]), target(&["-P"]), target(&[""]), target(&["-"])],
            ["", "", "", "-"]
        );
        assert_eq!(
            [target(&["-L", "-P", "dir", "x"]), target(&["--", "-P"]), target(&["-P", "--", "--"])],
            ["dir", "-P", "--"]
        );
    }
}
