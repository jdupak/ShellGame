//! `shellgame update`: download the release archive for this platform (`curl`), unpack it (`tar`), check
//! that the new binary runs and replace the running one. All that happens next to the running one, so
//! the final `rename` stays on one filesystem and is atomic.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::env::Env;

const RELEASES: &str = "https://github.com/jdupak/ShellGame/releases/latest/download";
const INSTALLER: &str =
    "https://raw.githubusercontent.com/jdupak/ShellGame/main/scripts/install.sh";

/// Why the update failed, in Czech, and the command with which an administrator can do it.
pub struct Failed {
    pub why: String,
    pub as_admin: Option<String>,
}

fn failed(why: impl Into<String>) -> Failed {
    Failed { why: why.into(), as_admin: None }
}

fn needs_admin(why: String, dir: &Path) -> Failed {
    let dir = dir.display();
    let command = format!("curl -fsSL {INSTALLER} | sudo SHELLGAME_INSTALL_DIR='{dir}' bash");
    Failed { why, as_admin: Some(command) }
}

/// `shellgame-<linux|macos>-<x86_64|aarch64>.tar.gz`
fn asset() -> String {
    let os = if cfg!(target_os = "macos") { "macos" } else { "linux" };
    let arch = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x86_64" };
    format!("shellgame-{os}-{arch}.tar.gz")
}

/// Runs a tool and returns its stdout; a failure says `what` went wrong, in the tool's own words
/// where it has any. For a missing `curl` or `tar` the installer is no help: it needs them too.
fn tool(program: &str, command: &mut Command, what: &str) -> Result<Vec<u8>, Failed> {
    let output = command.stdin(Stdio::null()).output().map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => {
            failed(format!("Pro aktualizaci je potřeba příkaz '{program}', ale nebyl nalezen."))
        }
        _ => failed(format!("{what}: {error}")),
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = Some(stderr.trim())
            .filter(|text| !text.is_empty())
            .map_or_else(|| output.status.to_string(), str::to_owned);
        return Err(failed(format!("{what}: {detail}")));
    }
    Ok(output.stdout)
}

/// The new version line, or `None` when the downloaded binary is the one already running.
pub fn run(env: &Env, old: &str) -> Result<Option<String>, Failed> {
    let unknown = || failed("Nepodařilo se zjistit, kde je ShellGame nainstalován.");
    let exe = env.exe.as_deref().ok_or_else(unknown)?;
    let dir = exe.parent().ok_or_else(unknown)?;
    let url = env.update_url.clone().unwrap_or_else(|| format!("{RELEASES}/{}", asset()));
    // Ctrl-C skips the clean-up on drop; one fixed name lets the next update sweep what is left.
    let name = ".shellgame-update";
    let _ = fs::remove_dir_all(dir.join(name));
    let scratch = tempfile::Builder::new().prefix(name).rand_bytes(0).tempdir_in(dir).map_err(|error| {
        needs_admin(format!("Do adresáře {} nelze zapisovat, ShellGame se proto nemůže sám aktualizovat ({error}).", dir.display()), dir)
    })?;
    // `curl` does not write the file itself: the one from snap has a /tmp of its own, and Ubuntu's
    // AppArmor profile keeps it out of `~/bin` and /opt.
    let release = tool(
        "curl",
        // A dead connection must not hang the player's terminal.
        Command::new("curl")
            .args(["-fsSL", "--connect-timeout", "20", "--max-time", "300", "--retry", "2"])
            .arg(&url),
        &format!("Stažení {url} se nepodařilo"),
    )?;
    let archive = scratch.path().join(asset());
    fs::write(&archive, release)
        .map_err(|error| failed(format!("Stažený archiv nelze uložit: {error}")))?;
    tool(
        "tar",
        Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(scratch.path())
            .arg("shellgame"),
        "Rozbalení staženého archivu se nepodařilo",
    )?;
    let fresh = scratch.path().join("shellgame");
    fs::set_permissions(&fresh, fs::Permissions::from_mode(0o755))
        .map_err(|error| failed(error.to_string()))?;
    let new = version_of(&fresh)?;
    if new == old {
        return Ok(None);
    }
    fs::rename(&fresh, exe).map_err(|error| {
        needs_admin(format!("Nahrazení programu {} se nepodařilo: {error}", exe.display()), dir)
    })?;
    Ok(Some(new))
}

fn version_of(binary: &Path) -> Result<String, Failed> {
    let text =
        tool("shellgame", Command::new(binary).arg("--version"), "Stažený program nelze spustit")?;
    match String::from_utf8_lossy(&text).lines().next().map(str::trim) {
        Some(line) if !line.is_empty() => Ok(line.to_owned()),
        _ => Err(failed("Stažený program nelze spustit: `--version` nic nevypsalo")),
    }
}
