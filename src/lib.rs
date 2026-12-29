// The front page of the docs site: .github/workflows/docs.yml publishes `cargo doc` to GitHub Pages.
#![doc = include_str!("../README.md")]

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
