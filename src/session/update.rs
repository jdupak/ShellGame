//! `shellgame update`: download the release archive for this platform (`curl`) to /tmp, unpack it
//! (`tar`), check that the new binary runs and replace the running one. It is unpacked next to the
//! running one, so the final `rename` stays on one filesystem and is atomic.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::env::Env;

const RELEASES: &str = "https://github.com/jdupak/ShellGame/releases/latest/download";
pub const INSTALLER: &str =
    "curl -fsSL https://raw.githubusercontent.com/jdupak/ShellGame/main/scripts/install.sh | bash";

/// Why the update failed, in Czech; `installer` says that running the installer again would help.
pub struct Failed {
    pub why: String,
    pub installer: bool,
}

fn failed(why: impl Into<String>) -> Failed {
    Failed { why: why.into(), installer: false }
}

fn needs_installer(why: String) -> Failed {
    Failed { why, installer: true }
}

/// `shellgame-<linux|macos>-<x86_64|aarch64>.tar.gz`
fn asset() -> String {
    let os = if cfg!(target_os = "macos") { "macos" } else { "linux" };
    let arch = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x86_64" };
    format!("shellgame-{os}-{arch}.tar.gz")
}

/// Runs a tool and returns its stdout; a failure says `what` went wrong, in the tool's own words
/// where it has any. For a missing `curl` or `tar` the installer is no help: it needs them too.
fn tool(program: &str, command: &mut Command, what: &str) -> Result<String, Failed> {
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
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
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
        needs_installer(format!("Do adresáře {} nelze zapisovat, ShellGame se proto nemůže sám aktualizovat ({error}).", dir.display()))
    })?;
    // The AppArmor profile of `curl` (Ubuntu) lets it write to /tmp, but not to `~/bin` or /opt.
    let download = tempfile::Builder::new()
        .prefix("shellgame-update-")
        .tempdir_in("/tmp")
        .map_err(|error| failed(format!("Do adresáře /tmp nelze zapisovat: {error}")))?;
    let archive = download.path().join(asset());
    tool(
        "curl",
        // A dead connection must not hang the player's terminal.
        Command::new("curl")
            .args(["-fsSL", "--connect-timeout", "20", "--max-time", "300", "--retry", "2", "-o"])
            .arg(&archive)
            .arg(&url),
        &format!("Stažení {url} se nepodařilo"),
    )?;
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
        needs_installer(format!("Nahrazení programu {} se nepodařilo: {error}", exe.display()))
    })?;
    Ok(Some(new))
}

fn version_of(binary: &Path) -> Result<String, Failed> {
    let text =
        tool("shellgame", Command::new(binary).arg("--version"), "Stažený program nelze spustit")?;
    match text.lines().next().map(str::trim) {
        Some(line) if !line.is_empty() => Ok(line.to_owned()),
        _ => Err(failed("Stažený program nelze spustit: `--version` nic nevypsalo")),
    }
}
