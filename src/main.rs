#![cfg_attr(not(feature = "gui"), allow(dead_code))]
// Windows: no console window behind the GUI (the CLI re-attaches to the parent terminal, see attach_parent_console)
#![cfg_attr(all(windows, feature = "gui"), windows_subsystem = "windows")]
mod certs;
mod config;
mod dns;
#[cfg(feature = "gui")]
mod gui;
mod net;
mod ports;
mod prereq;
mod sys;

use anyhow::{Context, Result, bail};
use std::{fs, path::PathBuf};
use sys::{Ctx, capture, exists, run, say, write_file};

const USAGE: &str = "\
local-development - local Traefik + dnsmasq for *.localhost and the dev domains

USAGE:
    local-development <install|uninstall|status|certs|gui> [options]

COMMANDS:
    apply       re-apply domains.json to an installed stack (new certificate when names were added)
    ca          put the mkcert root CA certificate (not the key) in the docker volume `mkcert-ca`
    doctor      check that docker, mkcert and everything else needed is available
    install     create network, files, certificate, start containers, configure host DNS
    uninstall   stop containers and remove host DNS routing
    status      show network, containers and host DNS state
    gui         edit certs/domains.json in a window and apply the changes
    certs       only (re)issue the certificate from domains.json

OPTIONS:
    --dir <path>        install directory (default: ~/local-development)
    --subnet <cidr>     subnet used when the `traefik` docker network has to be created
                        (default: 172.30.0.0/24; an existing network is reused as is)
    --force-certs       re-issue the certificate even when it is still valid
    --screenshot <png>  gui: save a screenshot of the window to this file and quit (with --tab <domains|certificate|settings>, --show-log)
    --dark              gui: use the dark theme (default: follow the system setting)
    --domain <name>     domain Traefik and Dozzle are served on, e.g. test -> traefik.test (default: localhost; an installed stack keeps its own)
    --dozzle            add Dozzle (container log viewer, https://dozzle.<domain>) to the compose file (on for a new stack); --no-dozzle leaves it out
    --dozzle-running-only  Dozzle hides stopped containers (default: shows them); --no-dozzle-running-only shows them again
    --no-dns            do not touch the host DNS configuration
    --dry-run           print what would happen, change nothing
    -V, --version       show the version
    -h, --help          show this help
";

/// The compose file of a stack: `compose.yaml` (the current Docker standard), else a legacy `docker-compose.yml`.
/// Where neither exists yet, the path a new one is written to.
pub fn compose_file(dir: &std::path::Path) -> PathBuf {
    let new = dir.join("compose.yaml");
    let old = dir.join("docker-compose.yml");
    if !new.exists() && old.exists() { old } else { new }
}

/// Renames a legacy `docker-compose.yml` to `compose.yaml`, and warns about other compose files in the directory
/// (Docker Compose only reads the first one it finds, so a stray one can hide the installer's file).
fn migrate_compose(ctx: Ctx, dir: &std::path::Path) -> Result<()> {
    let new = dir.join("compose.yaml");
    let old = dir.join("docker-compose.yml");
    if !new.exists() && old.exists() {
        say("==> renaming docker-compose.yml to compose.yaml");
        if !ctx.dry {
            fs::rename(&old, &new)?;
        }
    }
    for other in ["compose.yml", "docker-compose.yaml", "docker-compose.yml"] {
        if dir.join(other).exists() && (ctx.dry || new.exists()) {
            say(&format!("==> warning: {} is also in {}; Docker Compose ignores it while compose.yaml exists, remove it to avoid confusion", other, dir.display()));
        }
    }
    Ok(())
}

pub const DEFAULT_DOMAIN: &str = "localhost";

/// The domain the stack's own services live under. A single label such as `test` is fine.
pub fn parse_domain(text: &str) -> Result<String> {
    let d = text.trim().trim_start_matches("*.").trim_matches('.').to_ascii_lowercase();
    let ok = d.len() <= 200
        && d.split('.').all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    if !ok {
        bail!("`{}` is not a usable domain (for example `localhost` or `test`)", text.trim());
    }
    Ok(d)
}

/// The service domain of an installed compose file (read from the Traefik dashboard route).
pub fn domain_of(compose: &str) -> Option<String> {
    let rest = compose.split("routers.traefik.rule=Host(`traefik.").nth(1)?;
    parse_domain(rest.split('`').next()?).ok()
}

/// The domain wanted: what was asked, else what is installed, else the default.
fn service_domain(o: &Opts) -> String {
    o.domain
        .clone()
        .or_else(|| fs::read_to_string(compose_file(&o.dir)).ok().and_then(|t| domain_of(&t)))
        .unwrap_or_else(|| DEFAULT_DOMAIN.into())
}

/// The list a new stack starts with. A wildcard directly under a one-label domain is rejected by browsers,
/// so it is only added for longer ones.
fn default_domains(domain: &str) -> Vec<String> {
    let mut v = if domain.contains('.') { vec![format!("*.{domain}")] } else { vec![] };
    v.extend([format!("traefik.{domain}"), format!("dozzle.{domain}")]);
    v
}

/// Adds the names of the stack's own services that are not listed yet. Returns true when it added any.
fn add_service_names(domains: &mut Vec<String>, f: &Features) -> bool {
    let before = domains.len();
    let mut services = vec!["traefik"];
    if f.dozzle {
        services.push("dozzle");
    }
    for s in services {
        let name = format!("{s}.{}", f.domain);
        if !domains.contains(&name) {
            domains.push(name);
        }
    }
    domains.len() != before
}

/// Adds the private hostnames that running containers ask Traefik for. Returns true when it added any.
fn add_container_names(domains: &mut Vec<String>) -> bool {
    let ids = capture("docker", &["ps", "-q", "--filter", "label=traefik.enable=true"]).unwrap_or_default();
    if ids.trim().is_empty() {
        return false;
    }
    let mut args = vec!["inspect", "--format", "{{range $k, $v := .Config.Labels}}{{$k}}={{$v}}\n{{end}}"];
    args.extend(ids.split_whitespace());
    let labels = capture("docker", &args).unwrap_or_default();
    let before = domains.len();
    for line in labels.lines().filter(|l| l.starts_with("traefik.http.routers.")) {
        let Some((_, rule)) = line.split_once(".rule=") else { continue };
        for host in net::private_hosts(rule) {
            if !domains.contains(&host) {
                say(&format!("==> adding {host} (a running container asks for it)"));
                domains.push(host);
            }
        }
    }
    domains.len() != before
}

/// A template line `{{..._ALIASES}}` becomes an `aliases:` list (or nothing when there are none).
fn expand_aliases(line: &str, aliases: &[String], out: &mut String) {
    if !aliases.is_empty() {
        let pad = &line[..line.len() - line.trim_start().len()];
        out.push_str(&format!("{pad}aliases:\n"));
        for a in aliases {
            out.push_str(&format!("{pad}    - {a}\n"));
        }
    }
}

/// The names other containers reach Traefik by: every plain hostname (docker aliases cannot be wildcards).
pub fn traefik_aliases(domains: &[String]) -> Vec<String> {
    let mut v: Vec<String> = domains.iter().filter(|d| !d.starts_with("*.")).cloned().collect();
    v.sort();
    v.dedup();
    v
}

/// The optional parts of the compose file.
#[derive(Clone, Debug, PartialEq)]
pub struct Features {
    /// Traefik and Dozzle are served on `traefik.<domain>` / `dozzle.<domain>`
    pub domain: String,
    pub dozzle: bool,
    /// Dozzle lists running containers only (stopped ones are hidden); only meaningful with `dozzle`
    pub dz_running: bool,
}

impl Features {
    pub fn none() -> Features {
        Features { domain: DEFAULT_DOMAIN.into(), dozzle: false, dz_running: false }
    }

    /// A new stack: everything on.
    pub fn all() -> Features {
        Features { domain: DEFAULT_DOMAIN.into(), dozzle: true, dz_running: false }
    }

    /// What an existing compose file has.
    pub fn of_compose(compose: &str) -> Features {
        Features { domain: domain_of(compose).unwrap_or_else(|| DEFAULT_DOMAIN.into()), dozzle: has_dozzle(compose), dz_running: compose.contains("DOZZLE_FILTER") }
    }
}

/// compose.yaml. The optional Dozzle service sits between `#@dozzle-begin` / `#@dozzle-end`; those marker lines
/// stay in the file (as comments).
pub fn render_compose(f: Features, t_ip: &str, aliases: &[String]) -> String {
    let (mut in_dozzle, mut in_dzf) = (false, false);
    let mut out = String::new();
    for line in include_str!("../templates/compose.yaml").lines() {
        let t = line.trim();
        let mut keep = false;
        if t == "#@dozzle-begin" || t == "#@dozzle-end" {
            in_dozzle = t == "#@dozzle-begin";
            keep = f.dozzle;
        } else if t == "#@dzfilter-begin" || t == "#@dzfilter-end" {
            in_dzf = t == "#@dzfilter-begin";
        } else {
            keep = (!in_dozzle || f.dozzle) && (!in_dzf || f.dz_running);
        }
        if t == "{{TRAEFIK_ALIASES}}" {
            expand_aliases(line, aliases, &mut out);
        } else if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    tidy(&out.replace("{{TRAEFIK_IP}}", t_ip).replace("{{DOMAIN}}", &f.domain))
}

/// At most one blank line in a row (switching blocks on and off must not pile up empty lines).
fn tidy(text: &str) -> String {
    let mut s = text.to_string();
    while s.contains("\n\n\n") {
        s = s.replace("\n\n\n", "\n\n");
    }
    s
}

/// Is the optional Dozzle service in this compose file?
pub fn has_dozzle(compose: &str) -> bool {
    compose.contains("#@dozzle-begin") || compose.contains("amir20/dozzle")
}

/// The compose features wanted: what was asked, otherwise what `existing` (an installed compose file) has, otherwise
/// the defaults (everything on).
fn features(o: &Opts, existing: &str) -> Features {
    let have = if existing.is_empty() { Features::all() } else { Features::of_compose(existing) };
    Features { domain: o.domain.clone().unwrap_or(have.domain), dozzle: o.dozzle.unwrap_or(have.dozzle), dz_running: o.dz_running.unwrap_or(have.dz_running) }
}

/// Brings the compose file of an installed stack up to the current template (Traefik command, Dozzle settings, ...),
/// keeping its pinned address and the Dozzle choice, with the aliases of the current domain list. The old file is saved as compose.yaml.bak.
/// Returns true when it changed; `docker compose up -d` then recreates exactly the services that differ.
fn sync_compose(ctx: Ctx, o: &Opts, domains: &[String], ips: &net::Subnet) -> Result<bool> {
    let path = compose_file(&o.dir);
    let Ok(old) = fs::read_to_string(&path) else { return Ok(false) };
    let new = render_compose(features(o, &old), &ips.traefik_ip.to_string(), &traefik_aliases(domains));
    if new == old {
        return Ok(false);
    }
    say("==> updating the compose file to the current template");
    if !ctx.dry {
        fs::copy(&path, o.dir.join("compose.yaml.bak"))?;
    }
    write_file(ctx, &path, &new)?;
    Ok(true)
}

pub struct Opts {
    /// service domain: None keeps what an installed stack has (localhost for a new stack)
    pub domain: Option<String>,
    cmd: String,
    pub dir: PathBuf,
    subnet: String,
    force_certs: bool,
    no_dns: bool,
    /// Dozzle (container log viewer) in the compose file: None keeps what an installed stack has
    pub dozzle: Option<bool>,
    /// Dozzle shows running containers only: None keeps what an installed stack has (off for a new stack)
    pub dz_running: Option<bool>,
    dry: bool,
    /// gui only: save a screenshot of the window to this file, then quit (for showing / checking the UI)
    pub screenshot: Option<PathBuf>,
    pub shot_tab: Option<String>,
    pub shot_log: bool,
    /// gui only: force the dark theme instead of following the system setting
    pub dark: bool,
}

/// Options for a given install directory with all other settings at their defaults.
#[cfg(feature = "gui")]
pub fn parse_args_for_dir(dir: PathBuf) -> Result<Opts> {
    let mut o = parse_defaults();
    o.dir = dir;
    Ok(o)
}

fn parse_defaults() -> Opts {
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into());
    Opts {
        cmd: String::new(),
        domain: None,
        dir: config::load_dir().unwrap_or_else(|| PathBuf::from(home).join("local-development")),
        subnet: "172.30.0.0/24".into(),
        force_certs: false,
        no_dns: false,
        dozzle: None,
        dz_running: None,
        screenshot: None,
        shot_tab: None,
        shot_log: false,
        dark: false,
        dry: false,
    }
}

pub fn parse_args() -> Result<Opts> {
    let mut o = parse_defaults();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("local-development {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--dir" => o.dir = args.next().context("--dir needs a value")?.into(),
            "--subnet" => o.subnet = args.next().context("--subnet needs a value")?,
            "--force-certs" => o.force_certs = true,
            "--no-dns" => o.no_dns = true,
            "--screenshot" => o.screenshot = Some(args.next().context("--screenshot needs a file path")?.into()),
            "--tab" => o.shot_tab = Some(args.next().context("--tab needs domains, certificate or settings")?),
            "--show-log" => o.shot_log = true,
            "--dark" => o.dark = true,
            "--domain" => o.domain = Some(parse_domain(&args.next().context("--domain needs a value")?)?),
            "--dozzle" => o.dozzle = Some(true),
            "--no-dozzle" => o.dozzle = Some(false),
            "--dozzle-running-only" => o.dz_running = Some(true),
            "--no-dozzle-running-only" => o.dz_running = Some(false),
            "--dry-run" => o.dry = true,
            c if !c.starts_with('-') && o.cmd.is_empty() => o.cmd = c.to_string(),
            other => bail!("unknown argument `{other}`\n\n{USAGE}"),
        }
    }
    if o.cmd.is_empty() {
        if cfg!(feature = "gui") && std::env::args().len() == 1 {
            o.cmd = "gui".into(); // double-clicked / started from a menu: open the window
        } else {
            bail!("missing command\n\n{USAGE}");
        }
    }
    Ok(o)
}

/// Windows GUI builds have no console. When started from a terminal with a command, print there.
#[cfg(windows)]
fn attach_parent_console() {
    use std::os::windows::io::IntoRawHandle;
    unsafe extern "system" {
        fn AttachConsole(pid: u32) -> i32;
        fn SetStdHandle(which: u32, handle: *mut core::ffi::c_void) -> i32;
    }
    // SAFETY: plain Win32 calls; the console handle stays open for the life of the process
    unsafe {
        if AttachConsole(0xFFFF_FFFF) != 0 {
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
                let h = f.into_raw_handle();
                SetStdHandle(0xFFFF_FFF5, h); // STD_OUTPUT_HANDLE
                SetStdHandle(0xFFFF_FFF4, h); // STD_ERROR_HANDLE
            }
        }
    }
}

/// An app started from Finder gets a bare PATH: add where Docker, Homebrew and friends put their programs.
#[cfg(target_os = "macos")]
fn extend_path() {
    let mut parts: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    for dir in [PathBuf::from("/usr/local/bin"), PathBuf::from("/opt/homebrew/bin"), home.join(".docker/bin")] {
        if !parts.contains(&dir) {
            parts.push(dir);
        }
    }
    if let Ok(joined) = std::env::join_paths(parts) {
        // SAFETY: first thing in main, before any thread exists
        unsafe { std::env::set_var("PATH", joined) };
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    extend_path();
    #[cfg(windows)]
    attach_parent_console();
    if let Err(e) = real_main() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<()> {
    let o = parse_args()?;
    let ctx = Ctx { dry: o.dry };
    match o.cmd.as_str() {
        "install" => install(ctx, &o),
        "uninstall" => uninstall(ctx, &o),
        "status" => status(&o),
        "doctor" => doctor(&o),
        "ca" => share_ca(ctx),
        "apply" => {
            // the same as "Save & apply" in the window: re-issue the certificate when the names changed, update the rest
            let zones = net::zones(&read_domains(&o)?);
            say(&apply(&o, &zones, o.dry)?);
            Ok(())
        }
        #[cfg(feature = "gui")]
        "gui" => gui::run(o),
        "certs" => {
            let d = read_domains(&o)?;
            certs::issue(ctx, &o.dir, &d, certs::MAX_DAYS, true)
        }
        other => bail!("unknown command `{other}`\n\n{USAGE}"),
    }
}

/// For the GUI: reads without validating, so a file with bad names can still be opened and fixed.
#[cfg(feature = "gui")]
pub fn read_domains_lenient(o: &Opts) -> Result<Vec<String>> {
    match fs::read_to_string(o.dir.join("certs").join("domains.json")) {
        Ok(t) => net::parse_domains_json_lenient(&t).context("certs/domains.json"),
        Err(_) => read_domains(o),
    }
}

pub fn read_domains(o: &Opts) -> Result<Vec<String>> {
    let certs = o.dir.join("certs");
    if let Ok(t) = fs::read_to_string(certs.join("domains.json")) {
        return net::parse_domains_json(&t).context("certs/domains.json");
    }
    if let Ok(t) = fs::read_to_string(certs.join("domains.txt")) {
        return net::parse_domains_txt(&t).context("certs/domains.txt"); // legacy; converted to domains.json on install
    }
    Ok(default_domains(&service_domain(o)))
}

/// True while anything of this tool is active: containers of the stack running, or host DNS routing.
pub fn is_installed(dir: &std::path::Path) -> bool {
    let running = compose_file(&dir).exists()
        && capture("docker", &["compose", "--project-directory", &dir.to_string_lossy(), "ps", "-q"]).is_some_and(|s| !s.trim().is_empty());
    running || dns::installed()
}

/// Subnet of the existing `traefik` network, if there is one.
pub fn existing_subnet() -> Option<String> {
    let json = capture("docker", &["network", "inspect", "traefik", "--format", "{{json .IPAM.Config}}"])?;
    let v: serde_json::Value = serde_json::from_str(&json).ok()?;
    v.as_array()?
        .iter()
        .filter_map(|c| c.get("Subnet")?.as_str())
        .find(|s| !s.contains(':'))
        .map(str::to_string)
}

fn preflight(ctx: Ctx) -> Result<()> {
    let mut missing = vec![];
    if !exists("docker") {
        missing.push("docker (https://docs.docker.com/get-docker/)");
    } else if capture("docker", &["compose", "version"]).is_none() {
        missing.push("docker compose v2 plugin");
    }
    if !missing.is_empty() {
        bail!("missing prerequisites:\n  - {}", missing.join("\n  - "));
    }
    if !exists("mkcert") {
        install_mkcert(ctx)?;
    }
    Ok(())
}

pub fn install_mkcert(ctx: Ctx) -> Result<()> {
    say("==> mkcert is not installed, installing it");
    if cfg!(target_os = "windows") {
        if exists("winget") {
            run(ctx, "winget", &["install", "-e", "--id", "FiloSottile.mkcert", "--accept-package-agreements", "--accept-source-agreements"])?;
        } else if exists("choco") {
            sys::run_elevated(ctx, "install mkcert", "choco install mkcert -y")?;
        } else {
            bail!("cannot install mkcert automatically: neither winget nor choco found (https://github.com/FiloSottile/mkcert)");
        }
        // a freshly installed program is not on this process's PATH yet
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let mut parts = vec![PathBuf::from(local).join("Microsoft").join("WinGet").join("Links")];
            parts.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
            if let Ok(joined) = std::env::join_paths(parts) {
                // SAFETY: only done before the install steps that spawn child processes
                unsafe { std::env::set_var("PATH", joined) };
            }
        }
    } else if cfg!(target_os = "macos") {
        if !exists("brew") {
            bail!("cannot install mkcert automatically: Homebrew not found (https://brew.sh), then run `brew install mkcert`");
        }
        run(ctx, "brew", &["install", "mkcert"])?;
    } else {
        let script = if exists("pacman") {
            "pacman -S --noconfirm --needed mkcert nss"
        } else if exists("apt-get") {
            "DEBIAN_FRONTEND=noninteractive apt-get install -y mkcert libnss3-tools"
        } else if exists("dnf") {
            "dnf install -y mkcert nss-tools"
        } else if exists("zypper") {
            "zypper --non-interactive install mkcert mozilla-nss-tools"
        } else {
            ""
        };
        if !script.is_empty() {
            sys::run_elevated(ctx, "install mkcert", script)?;
        } else if exists("brew") {
            run(ctx, "brew", &["install", "mkcert"])?;
        } else {
            bail!("cannot install mkcert automatically: no supported package manager found (https://github.com/FiloSottile/mkcert)");
        }
    }
    if !ctx.dry && !sys::queued() && !exists("mkcert") {
        bail!("mkcert was installed but is not on PATH yet; restart the app (or your terminal) and try again");
    }
    Ok(())
}

/// A container of the stack, as `docker compose ps` reports it.
#[derive(Clone, Debug)]
pub struct ContainerInfo {
    pub service: String,
    pub state: String,
    pub health: String,
    pub status: String,
}

/// Parses `docker compose ps --format json`: one JSON object per line (newer compose) or one array (older).
pub fn parse_compose_ps(out: &str) -> Vec<ContainerInfo> {
    let values: Vec<serde_json::Value> = serde_json::from_str::<Vec<serde_json::Value>>(out)
        .unwrap_or_else(|_| out.lines().filter_map(|l| serde_json::from_str(l.trim()).ok()).collect());
    let field = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    values
        .iter()
        .map(|v| ContainerInfo { service: field(v, "Service"), state: field(v, "State"), health: field(v, "Health"), status: field(v, "Status") })
        .collect()
}

/// The containers of the stack in `dir` (including stopped ones). Empty when there is no stack or docker is unreachable.
pub fn stack_containers(dir: &std::path::Path) -> Vec<ContainerInfo> {
    if !compose_file(&dir).exists() {
        return vec![];
    }
    capture("docker", &["compose", "--project-directory", &dir.to_string_lossy(), "ps", "-a", "--format", "json"])
        .map(|out| parse_compose_ps(&out))
        .unwrap_or_default()
}

/// The docker networks and volume the installer sets up, and whether each exists already.
pub fn docker_resources() -> Vec<(&'static str, &'static str, bool)> {
    let mut v = vec![("network", "traefik", capture("docker", &["network", "inspect", "traefik"]).is_some())];
    v.push(("volume", CA_VOLUME, capture("docker", &["volume", "inspect", CA_VOLUME]).is_some()));
    v
}

/// Image used to copy the CA into the volume (the same one the stack runs; it has `cp`).
const TRAEFIK_IMAGE: &str = "traefik:latest";
/// Docker volume holding the root CA certificate for containers that call other projects through Traefik.
const CA_VOLUME: &str = "mkcert-ca";

/// Puts the mkcert root CA *certificate* (never its key) into the `mkcert-ca` volume, so containers that call
/// other stacks through Traefik can trust the certificate: mount the volume and point their CA setting at rootCA.pem.
pub fn share_ca(ctx: Ctx) -> Result<()> {
    let caroot = capture("mkcert", &["-CAROOT"]).unwrap_or_else(|| "<mkcert CAROOT>".into());
    let mount = format!("{caroot}:/src:ro");
    run(ctx, "docker", &["volume", "create", CA_VOLUME])?;
    run(ctx, "docker", &["run", "--rm", "-v", &format!("{CA_VOLUME}:/ca"), "-v", &mount, "--entrypoint", "cp", TRAEFIK_IMAGE, "/src/rootCA.pem", "/ca/"])
}

fn share_ca_step(ctx: Ctx) {
    if let Err(e) = share_ca(ctx) {
        say(&format!("!! could not put the root CA in the `{CA_VOLUME}` volume: {e:#}"));
    }
}

fn remove_file(ctx: Ctx, path: &std::path::Path) {
    if path.exists() {
        ctx.step(&format!("remove {}", path.display()));
        if !ctx.dry {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn install(ctx: Ctx, o: &Opts) -> Result<()> {
    preflight(ctx)?;
    migrate_compose(ctx, &o.dir)?;
    let elevate = sys::batch(); // all administrator steps run together at the end: one prompt
    let mut domains = read_domains(o)?;
    let f = features(o, &fs::read_to_string(compose_file(&o.dir)).unwrap_or_default());
    let added = add_service_names(&mut domains, &f) | add_container_names(&mut domains);
    let zones = net::zones(&domains);

    // 1. docker network with a pinned address for traefik
    let (subnet, created) = match existing_subnet() {
        Some(s) => (net::pick_ips(&s)?, false),
        None => (net::pick_ips(&o.subnet)?, true),
    };
    if created {
        let gw = subnet.gateway.to_string();
        run(ctx, "docker", &["network", "create", "traefik", "--subnet", &subnet.cidr, "--gateway", &gw])?;
    } else {
        say(&format!("==> reusing docker network `traefik` ({})", subnet.cidr));
    }
    let t_ip = subnet.traefik_ip.to_string();

    // 2. files (an existing domains.json is never overwritten; an existing compose file is updated, with a backup)
    let domains_path = o.dir.join("certs").join("domains.json");
    if added || !domains_path.exists() {
        // default list, or the legacy domains.txt converted
        let json = serde_json::to_string_pretty(&serde_json::json!({ "domains": domains }))? + "\n";
        write_file(ctx, &domains_path, &json)?;
    }
    write_file(ctx, &o.dir.join("dynamic").join("tls.yml"), include_str!("../templates/tls.yml"))?;
    write_file(ctx, &o.dir.join("dynamic").join("redirect.yml"), include_str!("../templates/redirect.yml"))?;
    let confs_changed = write_dnsmasq_conf(ctx, o, &domains)?;
    let compose_path = compose_file(&o.dir);
    if compose_path.exists() {
        sync_compose(ctx, o, &domains, &subnet)?;
    } else {
        write_file(ctx, &compose_path, &render_compose(features(o, ""), &t_ip, &traefik_aliases(&domains)))?; // Dozzle is on by default
    }

    // 3. certificate
    certs::issue(ctx, &o.dir, &domains, certs::MAX_DAYS, o.force_certs)?;

    // 4. containers
    let dir = o.dir.to_string_lossy().to_string();
    run(ctx, "docker", &["compose", "--project-directory", &dir, "pull"])?;
    share_ca_step(ctx); // the root CA certificate, for containers that call other stacks through Traefik
    run(ctx, "docker", &["compose", "--project-directory", &dir, "up", "-d", "--remove-orphans"])?;
    if confs_changed {
        // dnsmasq reads its config only at start
        run(ctx, "docker", &["compose", "--project-directory", &dir, "restart", "dnsmasq"])?;
    }

    // 5. host name resolution
    if o.no_dns {
        say(&format!("==> skipping host DNS (--no-dns). Route these zones to 127.0.0.1 yourself: {}", zones.join(", ")));
    } else {
        route_host_dns(ctx, &zones)?;
    }

    elevate.commit(ctx).context(
        "the containers are running, but the host name resolution was NOT set up (the administrator step failed or was cancelled): run the install again",
    )?;
    say(&format!("\nDone. Dashboard: https://traefik.{}", f.domain));
    println!(
        "\nContainers of other stacks reach the hostnames in domains.json through Traefik by joining the `traefik` network:\n\n    services:\n      <service>:\n        networks: [default, traefik]\n    networks:\n      traefik:\n        external: true\n\nWildcards cannot be network aliases, so list every hostname a container calls. (Containers also need to trust the mkcert root CA: mount the docker volume `mkcert-ca` (external: true) and point their CA setting at rootCA.pem in it.)"
    );
    Ok(())
}

/// Containers of the compose project `local-development` that still exist (running or not).
fn leftover_containers() -> Vec<String> {
    capture("docker", &["ps", "-aq", "--filter", "label=com.docker.compose.project=local-development"])
        .map(|s| s.split_whitespace().map(String::from).collect())
        .unwrap_or_default()
}

/// `compose down` for the stack, then removes any container of the project that is still left
/// (e.g. when the compose file is gone or `down` failed half-way).
fn stack_down(ctx: Ctx, o: &Opts) {
    if compose_file(&o.dir).exists() {
        let dir = o.dir.to_string_lossy().to_string();
        if let Err(e) = run(ctx, "docker", &["compose", "--project-directory", &dir, "down"]) {
            say(&format!("!! could not stop the containers ({e:#}); trying again below"));
        }
    }
    if ctx.dry {
        return;
    }
    let left = leftover_containers();
    if !left.is_empty() {
        let mut args = vec!["rm", "-f"];
        args.extend(left.iter().map(String::as_str));
        if let Err(e) = run(ctx, "docker", &args) {
            say(&format!("!! could not remove the remaining containers ({e:#})"));
        }
    }
}

pub fn uninstall(ctx: Ctx, o: &Opts) -> Result<()> {
    let elevate = sys::batch();
    // 1. take the stack down BEFORE anything restarts Docker (containers with a restart policy come back with the daemon)
    stack_down(ctx, o);
    if !o.no_dns && dns::installed() {
        dns::uninstall(ctx, &[])?;
    }
    remove_file(ctx, &o.dir.join("dnsmasq.conf"));
    // 2. after the host cleanup: make sure nothing of the stack came back
    elevate.commit(ctx)?;
    stack_down(ctx, o);
    say(&format!("Containers and host name resolution removed. Files in {} and the mkcert CA were left in place.", o.dir.display()));
    Ok(())
}

fn doctor(o: &Opts) -> Result<()> {
    let items = prereq::check(&o.dir);
    for i in &items {
        let mark = match i.level {
            prereq::Level::Ok => "ok     ",
            prereq::Level::Warn => "warning",
            prereq::Level::Missing => "MISSING",
        };
        println!("[{mark}] {:<26} {}", i.name, i.detail);
        if !i.hint.is_empty() {
            println!("           -> {}", i.hint);
        }
    }
    let (missing, warn) = prereq::summary(&items);
    println!("\n{missing} missing, {warn} warnings");
    if missing > 0 {
        bail!("prerequisites missing");
    }
    Ok(())
}

fn status(o: &Opts) -> Result<()> {
    let zones = net::zones(&read_domains(o)?);
    println!("docker network traefik: {}", existing_subnet().as_deref().unwrap_or("missing"));
    if let Some(ps) = capture("docker", &["compose", "--project-directory", &o.dir.to_string_lossy(), "ps", "--format", "table {{.Service}}\t{{.State}}"]) {
        println!("{ps}");
    }
    let c = certs::status(&o.dir, &read_domains(o)?);
    println!(
        "local CA (mkcert): {}",
        match (&c.ca_dir, c.ca_trusted) {
            (None, _) => "no root CA yet",
            (Some(_), Some(true)) => "present and trusted by the system",
            (Some(_), Some(false)) => "present, NOT trusted by the system yet",
            (Some(_), None) => "present (trust state unknown)",
        }
    );
    match (c.exists, c.days_left) {
        (false, _) => println!("certificate: not issued"),
        (true, d) => println!(
            "certificate: expires {} ({} days left), issued by local CA: {}, {} names, missing: {}",
            c.expires.as_deref().unwrap_or("?"),
            d.unwrap_or(0),
            c.from_local_ca.map(|b| b.to_string()).unwrap_or_else(|| "?".into()),
            c.names.len(),
            if c.missing.is_empty() { "none".into() } else { c.missing.join(", ") }
        ),
    }
    println!("host DNS:");
    dns::check(&zones);
    Ok(())
}

/// Routes the zones to the local dnsmasq. `.localhost` names need none (the system resolves them itself), and an
/// empty rule must never be written: on Linux it would make dnsmasq the resolver for everything.
fn route_host_dns(ctx: Ctx, zones: &[String]) -> Result<()> {
    if !zones.is_empty() {
        dns::install(ctx, zones)
    } else if dns::installed() {
        dns::uninstall(ctx, &[])
    } else {
        Ok(())
    }
}

/// Writes dnsmasq.conf. Returns true when an existing config changed: dnsmasq only reads it at start,
/// so the running container must be restarted then.
fn write_dnsmasq_conf(ctx: Ctx, o: &Opts, domains: &[String]) -> Result<bool> {
    let content = net::dnsmasq_conf(&net::zones(domains), "127.0.0.1", "Host resolver: dev zones -> localhost");
    let path = o.dir.join("dnsmasq.conf");
    let changed = fs::read_to_string(&path).map(|old| old != content).unwrap_or(false);
    write_file(ctx, &path, &content)?;
    Ok(changed)
}

pub fn save_domains(o: &Opts, domains: &[String]) -> Result<()> {
    let json = serde_json::to_string_pretty(&serde_json::json!({ "domains": domains }))? + "\n";
    write_file(Ctx { dry: false }, &o.dir.join("certs").join("domains.json"), &json)
}

fn containers_note(cert_changed: bool, was_running: bool) -> &'static str {
    match (cert_changed, was_running) {
        (true, true) => "Certificate re-issued, containers restarted.",
        (true, false) => "Certificate re-issued, containers started.",
        (false, true) => "Certificate was already up to date.",
        (false, false) => "Certificate was already up to date, containers started.",
    }
}

/// Makes sure the stack's containers run (a plain `restart` does nothing for containers that do not exist or are
/// stopped), then restarts them when `restart` says the new certificate / configs must be picked up.
/// Returns true when containers were already running before (so "restarted" is the right word).
fn up_and_restart(ctx: Ctx, dir: &str, restart: bool) -> Result<bool> {
    let was_running = stack_containers(std::path::Path::new(dir)).iter().any(|c| c.state == "running");
    run(ctx, "docker", &["compose", "--project-directory", dir, "up", "-d", "--remove-orphans"])?;
    if restart && was_running {
        run(ctx, "docker", &["compose", "--project-directory", dir, "restart"])?;
    }
    Ok(was_running)
}

/// Re-applies domains.json to an installed stack: compose file, dnsmasq config, certificate, container restart.
/// Returns a human readable summary. Host DNS (needs admin rights) is only reported, not changed.
pub fn apply(o: &Opts, previous_zones: &[String], dry: bool) -> Result<String> {
    let ctx = Ctx { dry };
    let prefix = if dry { "[dry-run] " } else { "" };
    migrate_compose(ctx, &o.dir)?;
    let mut domains = read_domains(o)?;
    let f = features(o, &fs::read_to_string(compose_file(&o.dir)).unwrap_or_default());
    let added = add_service_names(&mut domains, &f) | add_container_names(&mut domains);
    let zones = net::zones(&domains);

    // No stack in this directory: run the full install. (Host changes make the system ask for admin rights.)
    let subnet = existing_subnet();
    if subnet.is_none() || !compose_file(&o.dir).exists() {
        let mut fresh = parse_defaults();
        fresh.dir = o.dir.clone();
        fresh.domain = o.domain.clone();
        fresh.dozzle = o.dozzle;
        fresh.dz_running = o.dz_running;
        install(ctx, &fresh)?;
        return Ok(format!("{prefix}Installed the stack in {} with host DNS routing for {} zones.", o.dir.display(), zones.len()));
    }
    let ips = net::pick_ips(&subnet.unwrap())?;
    let elevate = sys::batch();
    if added {
        let json = serde_json::to_string_pretty(&serde_json::json!({ "domains": domains }))? + "\n";
        write_file(ctx, &o.dir.join("certs").join("domains.json"), &json)?;
    }
    let old_dozzle = fs::read_to_string(compose_file(&o.dir)).map(|t| has_dozzle(&t)).unwrap_or(false);
    let compose_changed = sync_compose(ctx, o, &domains, &ips)?;
    let dz_note = match (compose_changed, o.dozzle) {
        (true, Some(true)) if !old_dozzle => format!(" Compose file updated, Dozzle added: https://dozzle.{}.", f.domain),
        (true, Some(false)) if old_dozzle => " Compose file updated, Dozzle removed.".to_string(),
        (true, _) => " Compose file updated, changed containers recreated.".to_string(),
        _ => String::new(),
    };
    let dir = o.dir.to_string_lossy().to_string();
    let cert_changed = certs::needs_issue(&o.dir, &domains);
    certs::issue(ctx, &o.dir, &domains, certs::MAX_DAYS, o.force_certs)?; // a no-op when the names did not change
    if cert_changed || capture("docker", &["volume", "inspect", CA_VOLUME]).is_none() {
        share_ca_step(ctx);
    }
    let admin_failed = "the containers were updated, but the administrator step failed or was cancelled: apply again";
    let confs_changed = write_dnsmasq_conf(ctx, o, &domains)?;
    let zones_changed = zones != previous_zones;
    let was_running = up_and_restart(ctx, &dir, cert_changed || zones_changed || confs_changed)?;
    let mut msg = format!(
        "{prefix}Applied {} names, {} DNS zones. {}{dz_note}",
        domains.len(),
        zones.len(),
        containers_note(cert_changed, was_running)
    );
    // `!installed`: an earlier apply may have stopped before it got to the host routing
    if zones_changed || confs_changed || (!zones.is_empty() && !dns::installed()) {
        // update the host routing too (the system asks for admin rights)
        route_host_dns(ctx, &zones)?;
        msg.push_str(" Host DNS routing updated.");
    }
    elevate.commit(ctx).context(admin_failed)?;
    Ok(msg)
}

#[cfg(test)]
mod ps_tests {
    use super::*;

    #[test]
    fn parses_both_compose_ps_formats() {
        let line = r#"{"Service":"traefik","State":"running","Health":"healthy","Status":"Up 2 minutes (healthy)"}"#;
        let lines = format!("{line}\n{{\"Service\":\"dnsmasq\",\"State\":\"exited\",\"Health\":\"\",\"Status\":\"Exited (1) 3 seconds ago\"}}\n");
        let v = parse_compose_ps(&lines);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].service.as_str(), v[0].state.as_str(), v[0].health.as_str()), ("traefik", "running", "healthy"));
        assert_eq!(v[1].state, "exited");
        let array = format!("[{line}]");
        assert_eq!(parse_compose_ps(&array).len(), 1);
        assert!(parse_compose_ps("").is_empty());
    }
}

#[cfg(all(test, feature = "gui"))]
mod apply_tests {
    use super::*;

    /// Save & apply on a directory without a stack must run the installer (dry-run here), not fail.
    #[test]
    fn apply_on_empty_dir_installs() {
        if !crate::sys::exists("docker") {
            return eprintln!("skipped: needs docker (not on the macOS CI runners)");
        }
        let dir = std::env::temp_dir().join(format!("ti-apply-{}", std::process::id()));
        let mut o = parse_defaults();
        o.dir = dir.clone();
        let msg = apply(&o, &[], true).expect("apply should fall back to install");
        assert!(msg.contains("Installed the stack"), "{msg}");
        assert!(!compose_file(&dir).exists(), "dry-run must not write files");
    }
}

#[cfg(test)]
mod mode_tests {
    use super::*;

    #[test]
    fn traefik_gets_the_plain_hostnames_as_aliases() {
        let d: Vec<String> = ["b.dev.nl", "*.dev.nl", "a.dev.nl", "b.dev.nl"].iter().map(|s| s.to_string()).collect();
        assert_eq!(traefik_aliases(&d), vec!["a.dev.nl", "b.dev.nl"]);
        let text = render_compose(Features::all(), "10.0.0.2", &traefik_aliases(&d));
        assert!(text.contains("ipv4_address: 10.0.0.2\n                aliases:\n                    - a.dev.nl\n                    - b.dev.nl\n"));
        assert!(!text.contains("dnsmasq-internal") && !text.contains("{{"));
        assert!(!render_compose(Features::none(), "10.0.0.2", &[]).contains("aliases:"));
    }

    fn r(f: Features) -> String {
        render_compose(f, "10.0.0.2", &[])
    }

    #[test]
    fn service_domain_option() {
        assert_eq!(parse_domain(" .Test ").unwrap(), "test");
        assert!(parse_domain("").is_err() && parse_domain("a b").is_err() && parse_domain("x`y").is_err());
        let text = r(Features { domain: "test".into(), ..Features::all() });
        assert!(text.contains("Host(`traefik.test`)") && text.contains("Host(`dozzle.test`)") && !text.contains("localhost`"));
        assert_eq!(domain_of(&text).as_deref(), Some("test"));
        assert_eq!(default_domains("test"), vec!["traefik.test", "dozzle.test"]);
        let mut d = vec!["traefik.test".to_string()];
        assert!(add_service_names(&mut d, &Features::of_compose(&text)));
        assert_eq!(d, vec!["traefik.test", "dozzle.test"]);
    }

    #[test]
    fn dozzle_option() {
        let off = r(Features::none());
        let on = r(Features { dozzle: true, ..Features::none() });
        assert!(!has_dozzle(&off) && has_dozzle(&on) && on.contains("dozzle.localhost"));
        // running containers only
        let only = r(Features { dozzle: true, dz_running: true, ..Features::none() });
        assert!(only.contains("DOZZLE_FILTER: \"status=running\"") && !on.contains("DOZZLE_FILTER") && !only.contains("dzfilter"));
        assert!(Features::of_compose(&only).dz_running && !Features::of_compose(&on).dz_running);
    }
}

#[cfg(test)]
mod artifact_dump {
    use super::*;

    /// Writes the generated compose files and dnsmasq configs into $TI_OUT so they can be checked with docker.
    /// Run: TI_OUT=/some/dir cargo test dump_artifacts -- --ignored
    #[test]
    #[ignore]
    fn dump_artifacts() {
        let out = PathBuf::from(std::env::var("TI_OUT").expect("set TI_OUT"));
        let mut o = parse_defaults();
        o.dir = out.clone();
        let domains = default_domains(DEFAULT_DOMAIN);
        let ctx = Ctx { dry: false };
        let _ = write_dnsmasq_conf(ctx, &o, &domains).unwrap();
        fs::write(out.join("compose.yaml"), render_compose(Features::all(), "172.18.255.252", &traefik_aliases(&domains))).unwrap();
    }
}
