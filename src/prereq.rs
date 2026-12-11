//! Prerequisites check: everything the installer needs on this machine, with a hint for what is missing.
use crate::sys::{capture, exists};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Ok,
    /// works, but something is off or optional
    Warn,
    /// the installer cannot work without it
    Missing,
}

/// A missing prerequisite the app can install itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fix {
    Mkcert,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: &'static str,
    pub level: Level,
    pub detail: String,
    pub hint: String,
    /// true for the one item the app can fix itself (mkcert)
    pub fix: Option<Fix>,
}

fn item(name: &'static str, level: Level, detail: impl Into<String>, hint: impl Into<String>) -> Item {
    Item { name, level, detail: detail.into(), hint: hint.into(), fix: None }
}

/// The install command for the distribution we run on (Ubuntu/Debian: apt, Arch: pacman, Fedora: dnf).
fn pkg(arch: &str, apt: &str, dnf: &str) -> String {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default().to_lowercase();
    let has = |names: &[&str]| names.iter().any(|n| release.lines().any(|l| (l.starts_with("id=") || l.starts_with("id_like=")) && l.contains(n)));
    if has(&["ubuntu", "debian", "mint", "pop"]) {
        apt.to_string()
    } else if has(&["arch", "cachyos", "manjaro", "endeavouros"]) {
        arch.to_string()
    } else if has(&["fedora", "rhel", "centos"]) {
        dnf.to_string()
    } else {
        format!("{arch}  |  {apt}  |  {dnf}")
    }
}

fn os_hint(linux: &str, mac: &str, windows: &str) -> String {
    if cfg!(target_os = "windows") {
        windows.into()
    } else if cfg!(target_os = "macos") {
        mac.into()
    } else {
        linux.into()
    }
}

/// What the application needs in order to work. Runtime state (ports, the docker network, the CA, certificates)
/// is not a prerequisite: the installer creates or fixes that itself.
pub fn check(_dir: &Path) -> Vec<Item> {
    let mut v = vec![];

    // Docker
    let docker = exists("docker");
    v.push(if docker {
        item("Docker CLI", Level::Ok, capture("docker", &["--version"]).unwrap_or_default(), "")
    } else {
        item(
            "Docker CLI",
            Level::Missing,
            "not found",
            os_hint(&format!("{} (https://docs.docker.com/engine/install/)", pkg("pacman -S docker", "sudo apt install docker.io", "sudo dnf install docker")), "Docker Desktop (https://docs.docker.com/desktop/setup/install/mac-install/)", "Docker Desktop (https://docs.docker.com/desktop/setup/install/windows-install/)"),
        )
    });
    if docker {
        v.push(match capture("docker", &["info", "--format", "{{.ServerVersion}}"]) {
            Some(ver) => {
                let desktop = capture("docker", &["info", "--format", "{{.OperatingSystem}}"]).is_some_and(|o| o.contains("Docker Desktop"));
                let kind = if desktop { "Docker Desktop (the engine runs in a VM)" } else { "native engine" };
                item("Docker engine", Level::Ok, format!("running, version {ver}, {kind}"), "")
            }
            None => item(
                "Docker engine",
                Level::Missing,
                "installed but not reachable",
                os_hint("start it: sudo systemctl enable --now docker, and add yourself to the docker group", "start Docker Desktop", "start Docker Desktop"),
            ),
        });
        v.push(match capture("docker", &["compose", "version", "--short"]) {
            Some(ver) => item("Docker Compose v2", Level::Ok, format!("version {ver}"), ""),
            None => item("Docker Compose v2", Level::Missing, "plugin not found", os_hint(&pkg("pacman -S docker-compose", "sudo apt install docker-compose-v2 (Ubuntu 24.04+; older: docker-compose-plugin from Docker's apt repository)", "sudo dnf install docker-compose-plugin"), "included in Docker Desktop", "included in Docker Desktop")),
        });
    }

    // mkcert (certificate authority + certificate)
    if exists("mkcert") {
        v.push(item("mkcert", Level::Ok, capture("mkcert", &["-version"]).unwrap_or_else(|| "installed".into()), ""));
    } else {
        let mut m = item(
            "mkcert",
            Level::Missing,
            "not installed",
            os_hint(&pkg("pacman -S mkcert nss", "sudo apt install mkcert libnss3-tools", "sudo dnf install mkcert nss-tools"), "brew install mkcert", "winget install FiloSottile.mkcert"),
        );
        m.fix = Some(Fix::Mkcert);
        v.push(m);
        // the package manager the automatic install uses
        if cfg!(target_os = "macos") && !exists("brew") {
            v.push(item("Homebrew", Level::Warn, "not found: needed to install mkcert from here", "https://brew.sh"));
        }
        if cfg!(target_os = "windows") && !exists("winget") && !exists("choco") {
            v.push(item("winget / Chocolatey", Level::Warn, "neither found: needed to install mkcert from here", "install App Installer (winget) from the Microsoft Store"));
        }
    }

    // administrator rights for the host DNS changes
    v.push(if cfg!(target_os = "windows") {
        if exists("powershell") { item("Admin prompt (UAC)", Level::Ok, "PowerShell available", "") } else { item("Admin prompt (UAC)", Level::Missing, "PowerShell not found", "") }
    } else if cfg!(target_os = "macos") {
        item("Admin prompt", Level::Ok, "the system password dialog (osascript)", "")
    } else if exists("pkexec") {
        item("Admin prompt (polkit)", Level::Ok, "pkexec available", "")
    } else if exists("sudo") {
        item("Admin prompt", Level::Warn, "only sudo found: it works from a terminal, but the window cannot ask for the password", &format!("install polkit: {}", pkg("pacman -S polkit", "sudo apt install policykit-1", "sudo dnf install polkit")))
    } else {
        item("Admin prompt", Level::Missing, "neither pkexec nor sudo found", "install polkit or sudo")
    });

    // ports the stack needs: Traefik 80/443, and 53 for dnsmasq. Traefik/dnsmasq themselves are fine, anything else must be shut down.
    let wanted: [(u16, &'static str); 3] = [(80, "Port 80 (http)"), (443, "Port 443 (https)"), (53, "Port 53 (dnsmasq)")];
    for (port, name) in wanted {
        let who = crate::ports::conflicts(port);
        v.push(if who.is_empty() {
            item(name, Level::Ok, if crate::ports::in_use(port) { "used by Traefik / dnsmasq of this stack (fine)" } else { "free" }, "")
        } else {
            item(
                name,
                // 80 / 443 are often only busy for a moment; without 53 the stack's dnsmasq cannot start at all
                if port == 53 { Level::Missing } else { Level::Warn },
                format!("in use by {}", who.join(", ")),
                format!("shut it down before you install: the stack needs port {port}"),
            )
        });
    }

    // per-domain routing of the host's DNS (Linux uses systemd-resolved for it)
    if cfg!(target_os = "linux") {
        v.push(if capture("systemctl", &["is-active", "systemd-resolved"]).as_deref() == Some("active") {
            item("systemd-resolved", Level::Ok, "active (needed for the host DNS routing)", "")
        } else {
            item("systemd-resolved", Level::Missing, "not active, needed for the host DNS routing", "enable it (sudo systemctl enable --now systemd-resolved)")
        });
    }
    v
}

/// Names of the items that stop the installer from working (only `Missing` ones; warnings do not block).
pub fn blocking(items: &[Item]) -> Vec<&'static str> {
    items.iter().filter(|i| i.level == Level::Missing).map(|i| i.name).collect()
}

pub fn summary(items: &[Item]) -> (usize, usize) {
    (items.iter().filter(|i| i.level == Level::Missing).count(), items.iter().filter(|i| i.level == Level::Warn).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_missing_items_block() {
        let items = vec![
            item("Docker engine", Level::Missing, "not reachable", ""),
            item("Admin prompt", Level::Warn, "sudo only", ""),
            item("mkcert", Level::Ok, "v1", ""),
            item("Docker CLI", Level::Missing, "not found", ""),
        ];
        assert_eq!(blocking(&items), vec!["Docker engine", "Docker CLI"]);
        assert!(blocking(&items[1..3]).is_empty(), "warnings and OK items must not block");
    }
}
