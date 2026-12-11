//! Small helpers around running commands and writing files, with dry-run support.
use anyhow::{Context, Result, bail};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

use std::sync::{Mutex, atomic::{AtomicBool, Ordering}};

/// Lines printed so far; the GUI shows them in its log panel.
pub static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// When set (GUI), child process output is captured into LOG instead of going to the terminal.
pub static CAPTURE: AtomicBool = AtomicBool::new(false);

pub fn say(msg: &str) {
    println!("{msg}");
    if let Ok(mut l) = LOG.lock() {
        l.push(msg.to_string());
        let excess = l.len().saturating_sub(500);
        l.drain(..excess);
    }
}

#[derive(Clone, Copy)]
pub struct Ctx {
    pub dry: bool,
}

impl Ctx {
    pub fn step(&self, msg: &str) {
        say(&format!("{}{}", if self.dry { "[dry-run] " } else { "==> " }, msg));
    }
}

/// A command that does not pop up a console window on Windows (the GUI build has no console of its own).
pub fn new_cmd(prog: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(prog);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Runs a prepared command; output goes to the terminal, or into LOG when the GUI is capturing.
fn execute(mut cmd: Command, label: &str) -> Result<()> {
    let start_err = || format!("could not start `{label}` (is it installed and on PATH?)");
    let status = if CAPTURE.load(Ordering::Relaxed) {
        let out = cmd.stdin(Stdio::null()).output().with_context(start_err)?;
        for line in String::from_utf8_lossy(&out.stdout).lines().chain(String::from_utf8_lossy(&out.stderr).lines()) {
            say(&format!("    {line}"));
        }
        out.status
    } else {
        cmd.status().with_context(start_err)?
    };
    if !status.success() {
        bail!("`{label}` failed with {status}");
    }
    Ok(())
}

/// Runs a command, inheriting stdio. Fails on a non-zero exit status.
pub fn run(ctx: Ctx, prog: &str, args: &[&str]) -> Result<()> {
    ctx.step(&format!("{} {}", prog, args.join(" ")));
    if ctx.dry {
        return Ok(());
    }
    let mut cmd = new_cmd(prog);
    cmd.args(args);
    #[cfg(target_os = "linux")]
    let shim = if prog == "mkcert" && CAPTURE.load(Ordering::Relaxed) {
        gui_sudo_shim(&mut cmd) // mkcert calls `sudo`; without a terminal that would hang or fail
    } else {
        None
    };
    let result = execute(cmd, &format!("{} {}", prog, args.join(" ")));
    #[cfg(target_os = "linux")]
    if let Some(dir) = shim {
        let _ = fs::remove_dir_all(dir);
    }
    result
}

pub fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Shell snippet (Linux / macOS) that writes `content` to a root-owned `path`. Single line, no quoting traps.
#[cfg(unix)]
pub fn sh_write(path: &str, content: &str) -> String {
    let dir = Path::new(path).parent().and_then(|p| p.to_str()).unwrap_or("/");
    // the parentheses + `|| exit 1` make a failure stop the script even under `set -e` (which ignores && chains)
    format!("( mkdir -p '{dir}' && echo {} | base64 --decode > '{path}' ) || exit 1", b64(content.as_bytes()))
}

#[cfg(unix)]
fn is_root() -> bool {
    capture("id", &["-u"]).as_deref() == Some("0")
}

/// Linux GUI: makes `sudo` resolve to pkexec for one child process, so a polkit dialog asks for the password.
#[cfg(target_os = "linux")]
fn gui_sudo_shim(cmd: &mut Command) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    if !exists("pkexec") {
        return None;
    }
    use std::os::unix::fs::DirBuilderExt;
    // a fresh private directory (mode 0700, must not exist yet): nobody else can plant a `sudo` in it
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("local-development-shim-{}-{nanos}", std::process::id()));
    if fs::DirBuilder::new().mode(0o700).create(&dir).is_err() || fs::write(dir.join("sudo"), "#!/bin/sh\n# drop sudo's own options (mkcert passes --prompt=...), pkexec would take them for the program\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    --) shift; break ;;\n    -*) shift ;;\n    *) break ;;\n  esac\ndone\nexec pkexec \"$@\"\n").is_err() {
        return None;
    }
    let _ = fs::set_permissions(dir.join("sudo"), fs::Permissions::from_mode(0o755));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut parts = vec![dir.clone()];
    parts.extend(std::env::split_paths(&path));
    if let Ok(joined) = std::env::join_paths(parts) {
        cmd.env("PATH", joined);
    }
    Some(dir)
}

/// Runs `script` with administrator rights and shows the system's own prompt where possible:
/// terminal: sudo; Linux window: pkexec (polkit dialog); macOS window: the administrator password dialog;
/// Windows: a UAC prompt. `script` is POSIX sh on Linux/macOS and PowerShell on Windows.
pub fn run_elevated(ctx: Ctx, why: &str, script: &str) -> Result<()> {
    ctx.step(&format!("as administrator: {why}"));
    if ctx.dry {
        return Ok(());
    }
    if let Ok(mut q) = QUEUE.lock() {
        if let Some(q) = q.as_mut() {
            q.push(script.to_string()); // collected, run together at commit(): one password / UAC prompt
            return Ok(());
        }
    }
    elevated(script)
}

static QUEUE: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// Collects administrator steps so the whole operation asks for the password / UAC only once.
pub struct Batch {
    owner: bool,
}

/// True while administrator steps are being collected (they have not run yet).
pub fn queued() -> bool {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Starts collecting. Nested calls join the outer batch; only the outermost one commits.
pub fn batch() -> Batch {
    let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if q.is_some() {
        return Batch { owner: false };
    }
    *q = Some(vec![]);
    Batch { owner: true }
}

impl Batch {
    /// Runs everything collected so far in ONE elevated process.
    pub fn commit(&self, ctx: Ctx) -> Result<()> {
        if !self.owner {
            return Ok(());
        }
        let steps = QUEUE.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(std::mem::take).unwrap_or_default();
        if steps.is_empty() || ctx.dry {
            return Ok(());
        }
        say(&format!("==> applying {} administrator step(s) with a single prompt", steps.len()));
        let script = if cfg!(windows) {
            format!("$ErrorActionPreference = 'Stop'; {}", steps.join("; "))
        } else {
            format!("set -e\n{}", steps.join("\n"))
        };
        elevated(&script)
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        if self.owner {
            *QUEUE.lock().unwrap_or_else(|e| e.into_inner()) = None; // anything not committed is discarded
        }
    }
}

#[cfg(unix)]
fn elevated(script: &str) -> Result<()> {
    let gui = CAPTURE.load(Ordering::Relaxed);
    let mut cmd;
    let mut via_pkexec = false;
    if is_root() {
        cmd = Command::new("sh");
        cmd.args(["-c", script]);
    } else if gui && cfg!(target_os = "macos") {
        let esc = script.replace('\\', "\\\\").replace('"', "\\\"");
        cmd = Command::new("osascript");
        cmd.args(["-e", &format!("do shell script \"{esc}\" with administrator privileges")]);
    } else if gui && exists("pkexec") {
        cmd = Command::new("pkexec");
        // the packaged helper has its own polkit message; without the package fall back to a plain shell
        const HELPER: &str = "/usr/libexec/local-development/admin-run";
        if std::path::Path::new(HELPER).exists() {
            cmd.args([HELPER, script]);
        } else {
            cmd.args(["sh", "-c", script]);
        }
        via_pkexec = true;
    } else {
        cmd = Command::new("sudo");
        cmd.args(["sh", "-c", script]);
    }
    let result = execute(cmd, "administrator command");
    if via_pkexec {
        if let Err(e) = &result {
            if e.to_string().contains("exit status: 127") {
                bail!("the password dialog could not open (pkexec found no authentication agent for this session). Start the app from the desktop menu instead of a terminal or ssh, or run `sudo local-development install` in a terminal");
            }
        }
    }
    result
}

#[cfg(windows)]
fn elevated(script: &str) -> Result<()> {
    let utf16 = |s: &str| s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
    let is_admin = capture("net", &["session"]).is_some();
    let mut cmd = new_cmd("powershell");
    cmd.args(["-NoProfile", "-NonInteractive"]);
    if is_admin {
        cmd.args(["-EncodedCommand", &b64(&utf16(script))]);
    } else {
        // UAC prompt: start an elevated PowerShell and pass its exit code back
        let inner = b64(&utf16(script));
        let outer = format!(
            "$p = Start-Process powershell -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{inner}'; exit $p.ExitCode"
        );
        cmd.args(["-EncodedCommand", &b64(&utf16(&outer))]);
    }
    execute(cmd, "administrator command")
}

#[cfg(test)]
mod tests {
    use super::b64;

    /// The snippet that writes root-owned files (resolver files) must round-trip arbitrary content.
    #[cfg(unix)]
    #[test]
    fn sh_write_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ti-shw-{}", std::process::id()));
        let path = dir.join("sub").join("resolver");
        let content = "127.0.0.1 localhost\n# BEGIN traefik-installer (managed block, do not edit)\n127.0.0.1 a.nl b.nl\n# it's \"quoted\" $HOME `x`\n";
        let script = super::sh_write(path.to_str().unwrap(), content);
        assert!(std::process::Command::new("sh").args(["-c", &script]).status().unwrap().success());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn elevated_steps_are_collected_and_discarded() {
        let ctx = super::Ctx { dry: false };
        let outer = super::batch();
        super::run_elevated(ctx, "one", "echo 1").unwrap();
        let inner = super::batch(); // nested: joins the outer batch, never commits on its own
        super::run_elevated(ctx, "two", "echo 2").unwrap();
        inner.commit(ctx).unwrap(); // no-op
        assert_eq!(super::QUEUE.lock().unwrap().as_ref().unwrap().len(), 2);
        drop(inner);
        assert!(super::QUEUE.lock().unwrap().is_some(), "inner drop must keep the outer batch");
        drop(outer); // not committed: discarded, nothing was run
        assert!(super::QUEUE.lock().unwrap().is_none());
    }

    #[test]
    fn base64() {
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"f"), "Zg==");
    }
}

/// Runs a command quietly and returns its trimmed stdout, or None if it fails / is missing.
pub fn capture(prog: &str, args: &[&str]) -> Option<String> {
    let out = new_cmd(prog).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Is `prog` on PATH? Looks the file up, without starting anything (cheap, and safe for slow programs).
pub fn exists(prog: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else { return false };
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into()).split(';').map(|e| e.to_lowercase()).collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&path).any(|dir| {
        exts.iter().any(|ext| {
            let p = dir.join(format!("{prog}{ext}"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::metadata(&p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
            }
            #[cfg(not(unix))]
            {
                // symlink_metadata: Windows app aliases (winget) are reparse points that metadata() cannot follow
                fs::symlink_metadata(&p).is_ok()
            }
        })
    })
}

pub fn write_file(ctx: Ctx, path: &Path, content: &str) -> Result<()> {
    ctx.step(&format!("write {}", path.display()));
    if ctx.dry {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content).with_context(|| format!("writing {}", path.display()))
}
