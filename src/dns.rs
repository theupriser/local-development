//! Per-domain host DNS: only the dev zones are routed to the local dnsmasq (127.0.0.1),
//! the machine's normal DNS stays untouched.
use crate::sys::{Ctx, capture};
use anyhow::Result;

const MARK: &str = "local-development";
/// What earlier versions called the app: their files and rules are still recognised
const OLD_MARK: &str = "traefik-installer";

#[cfg(target_os = "linux")]
pub fn install(ctx: Ctx, zones: &[String]) -> Result<()> {
    use crate::sys::{run_elevated, sh_write};
    if capture("systemctl", &["is-active", "systemd-resolved"]).as_deref() != Some("active") {
        crate::sys::say(&format!(
            "!! systemd-resolved is not active. Point these zones at 127.0.0.1 in your resolver \
             (NetworkManager dnsmasq plugin, /etc/resolv.conf, ...): {}",
            zones.join(", ")
        ));
        return Ok(());
    }
    let routes: Vec<String> = zones.iter().map(|z| format!("~{z}")).collect();
    let conf = format!(
        "# {MARK}: send the dev zones to the local dnsmasq container\n[Resolve]\nDNS=127.0.0.1\nDomains={}\n",
        routes.join(" ")
    );
    let script = format!("{}\nsystemctl restart systemd-resolved", sh_write("/etc/systemd/resolved.conf.d/traefik-dev.conf", &conf));
    run_elevated(ctx, "route the dev zones to the local dnsmasq (systemd-resolved)", &script)
}

#[cfg(target_os = "linux")]
pub fn uninstall(ctx: Ctx, _zones: &[String]) -> Result<()> {
    let script = "rm -f /etc/systemd/resolved.conf.d/traefik-dev.conf && systemctl restart systemd-resolved || true";
    crate::sys::run_elevated(ctx, "remove the dev zone routing", script)
}

#[cfg(target_os = "macos")]
pub fn install(ctx: Ctx, zones: &[String]) -> Result<()> {
    use crate::sys::{run_elevated, sh_write};
    let body = format!("# {MARK}\nnameserver 127.0.0.1\n");
    let mut steps: Vec<String> = zones.iter().map(|z| sh_write(&format!("/etc/resolver/{z}"), &body)).collect();
    // files of zones we no longer route (e.g. `app.test` once all of `test` is routed)
    let keep: Vec<String> = zones.iter().map(|z| format!("/etc/resolver/{z}")).collect();
    steps.extend(marked_resolver_files().iter().filter(|f| !keep.contains(f)).map(|f| format!("rm -f '{f}'")));
    let script = steps.join("\n");
    run_elevated(ctx, "route the dev zones to the local dnsmasq (/etc/resolver)", &script)
}

/// Resolver files we wrote (they carry our marker), whatever the zone list was at the time.
#[cfg(target_os = "macos")]
fn marked_resolver_files() -> Vec<String> {
    std::fs::read_dir("/etc/resolver")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| std::fs::read_to_string(e.path()).map(|t| t.contains(MARK) || t.contains(OLD_MARK)).unwrap_or(false))
        .map(|e| e.path().display().to_string())
        .collect()
}

#[cfg(target_os = "macos")]
pub fn uninstall(ctx: Ctx, _zones: &[String]) -> Result<()> {
    let files: Vec<String> = marked_resolver_files().iter().map(|f| format!("'{f}'")).collect();
    if files.is_empty() {
        return Ok(());
    }
    crate::sys::run_elevated(ctx, "remove the dev zone routing", &format!("rm -f {}", files.join(" ")))
}

#[cfg(target_os = "windows")]
fn remove_rules_script() -> String {
    format!("Get-DnsClientNrptRule | Where-Object {{ $_.Comment -in '{MARK}','{OLD_MARK}' }} | Remove-DnsClientNrptRule -Force")
}

#[cfg(target_os = "windows")]
pub fn install(ctx: Ctx, zones: &[String]) -> Result<()> {
    // one rule for all zones keeps the script (and the elevated command line) small
    let mut script = remove_rules_script();
    if !zones.is_empty() {
        // '.z' is the suffix rule (subdomains), 'z' the exact name (a plain host is its own zone)
        let ns: Vec<String> = zones.iter().flat_map(|z| [format!("'.{z}'"), format!("'{z}'")]).collect();
        script.push_str(&format!("; Add-DnsClientNrptRule -Namespace @({}) -NameServers '127.0.0.1' -Comment '{MARK}'", ns.join(",")));
    }
    script.push_str("; Clear-DnsClientCache");
    crate::sys::run_elevated(ctx, "route the dev zones to the local dnsmasq (NRPT rules)", &script)
}

#[cfg(target_os = "windows")]
pub fn uninstall(ctx: Ctx, _zones: &[String]) -> Result<()> {
    crate::sys::run_elevated(ctx, "remove the dev zone routing", &remove_rules_script())
}

/// True when per-zone host DNS routing is in place.
pub fn installed() -> bool {
    #[cfg(target_os = "linux")]
    return std::path::Path::new("/etc/systemd/resolved.conf.d/traefik-dev.conf").exists();
    #[cfg(target_os = "macos")]
    return !marked_resolver_files().is_empty();
    #[cfg(target_os = "windows")]
    return capture(
        "powershell",
        &["-NoProfile", "-Command", &format!("@(Get-DnsClientNrptRule | Where-Object {{ $_.Comment -in '{MARK}','{OLD_MARK}' }}).Count")],
    )
    .map(|c| c.trim() != "0")
    .unwrap_or(false);
}

pub fn check(zones: &[String]) {
    // Resolve through the OS resolver, which is what browsers use.
    for z in zones {
        let host = format!("probe.{z}");
        let ok = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), 443))
            .map(|mut a| a.any(|s| s.ip().is_loopback()))
            .unwrap_or(false);
        println!("  {host:<40} {}", if ok { "-> 127.0.0.1" } else { "NOT resolving to 127.0.0.1" });
    }
    let _ = capture; // (capture is only used by some platforms' cfg branches)
}
