//! Which programs listen on the ports the stack needs (80, 443 and 53), so the app can warn
//! about them and say what to shut down. Traefik and dnsmasq themselves are fine: the installer (re)starts those.
use crate::sys::capture;
#[cfg(target_os = "linux")]
use crate::sys::exists;

#[derive(Clone, Debug, PartialEq)]
pub struct Listener {
    pub program: Option<String>,
    pub pid: Option<u32>,
}

/// Listening sockets on `port` that the stack would clash with (parsed from `ss -H -ltunp` output, Linux).
#[cfg(any(target_os = "linux", test))]
pub fn parse_ss(out: &str, port: u16) -> Vec<Listener> {
    let mut v = vec![];
    for line in out.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 5 {
            continue;
        }
        let local = f[4];
        let Some((addr, p)) = local.rsplit_once(':') else { continue };
        if p.parse::<u16>().ok() != Some(port) {
            continue;
        }
        // the stack publishes on 0.0.0.0 (80, 443) / 127.0.0.1 (53): the systemd-resolved stub on 127.0.0.53 does not clash
        let addr = addr.trim_matches(|c| c == '[' || c == ']');
        if addr.starts_with("127.0.0.53") || addr.starts_with("127.0.0.54") {
            continue;
        }
        let rest = f[5..].join(" ");
        let program = rest.split("((\"").nth(1).and_then(|s| s.split('"').next()).map(String::from);
        let pid = rest.split("pid=").nth(1).and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next()).and_then(|s| s.parse().ok());
        let l = Listener { program, pid };
        if !v.contains(&l) {
            v.push(l);
        }
    }
    v
}

#[cfg(target_os = "linux")]
fn listeners(port: u16) -> Vec<Listener> {
    if !exists("ss") {
        return vec![];
    }
    capture("ss", &["-H", "-ltunp"]).map(|o| parse_ss(&o, port)).unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn listeners(port: u16) -> Vec<Listener> {
    let mut v = vec![];
    for proto in ["TCP", "UDP"] {
        let arg = format!("-i{proto}:{port}");
        // +c 0: full program names (the default cuts `com.docker.backend` to `com.docke`)
        let mut args = vec!["+c", "0", "-nP", arg.as_str()];
        if proto == "TCP" {
            args.push("-sTCP:LISTEN");
        }
        if let Some(out) = capture("lsof", &args) {
            // an outgoing connection TO this port (`a:5000->b:443`) does not occupy it
            for line in out.lines().skip(1).filter(|l| !l.contains("->")) {
                let f: Vec<&str> = line.split_whitespace().collect();
                if f.len() > 1 {
                    let l = Listener { program: Some(f[0].to_string()), pid: f[1].parse().ok() };
                    if !v.contains(&l) {
                        v.push(l);
                    }
                }
            }
        }
    }
    // lsof only shows our own processes: a root-owned server (e.g. Homebrew's dnsmasq) is found by connecting to it
    if v.is_empty() && std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), std::time::Duration::from_millis(300)).is_ok() {
        v.push(Listener { program: None, pid: None });
    }
    v
}

#[cfg(target_os = "windows")]
fn listeners(port: u16) -> Vec<Listener> {
    let script = format!(
        "$c = @(Get-NetTCPConnection -LocalPort {port} -State Listen -ErrorAction SilentlyContinue) + @(Get-NetUDPEndpoint -LocalPort {port} -ErrorAction SilentlyContinue); \
         $c | ForEach-Object {{ $p = (Get-Process -Id $_.OwningProcess -ErrorAction SilentlyContinue).ProcessName; \"$($_.OwningProcess) $p\" }}"
    );
    capture("powershell", &["-NoProfile", "-Command", &script])
        .map(|o| {
            let mut v: Vec<Listener> = vec![];
            for line in o.lines() {
                let mut it = line.split_whitespace();
                let pid = it.next().and_then(|s| s.parse().ok());
                let l = Listener { program: it.next().map(String::from), pid };
                if !v.contains(&l) {
                    v.push(l);
                }
            }
            v
        })
        .unwrap_or_default()
}

/// Containers that publish `port` on the host, as "name (image)".
fn containers_on(port: u16) -> Vec<(String, String)> {
    capture("docker", &["ps", "--filter", &format!("publish={port}"), "--format", "{{.Names}}|{{.Image}}"])
        .map(|o| {
            o.lines()
                .filter_map(|l| l.split_once('|'))
                .map(|(n, i)| (n.to_string(), i.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// Is a dnsmasq installed with Homebrew running on this Mac? (`brew services` does not list one started as root
/// unless asked with sudo, but its process is visible to everyone.)
fn brew_dnsmasq() -> bool {
    cfg!(target_os = "macos") && capture("pgrep", &["-fl", "dnsmasq"]).is_some_and(|o| o.lines().any(is_brew_dnsmasq))
}

/// A `pgrep -fl` line of a dnsmasq from Homebrew (Apple Silicon or Intel prefix).
fn is_brew_dnsmasq(line: &str) -> bool {
    ["/opt/homebrew/", "/usr/local/opt/", "/usr/local/Cellar/"].iter().any(|p| line.contains(p)) && line.contains("/sbin/dnsmasq")
}

fn ours(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("traefik") || n.contains("dnsmasq")
}

/// Is anything at all listening on `port` (Traefik / dnsmasq included)?
pub fn in_use(port: u16) -> bool {
    !listeners(port).is_empty() || !containers_on(port).is_empty()
}

/// Who, besides Traefik and dnsmasq, is using `port`: human readable names (empty = the port is free for the stack).
pub fn conflicts(port: u16) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let containers = containers_on(port);
    // containers that publish the port: only those that are not Traefik / dnsmasq are a problem
    for (name, image) in &containers {
        if !ours(name) && !ours(image) {
            let s = format!("the container {name} ({image})");
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    for l in listeners(port) {
        let prog = l.program.clone().unwrap_or_default();
        if ours(&prog) || prog == "docker-proxy" || prog == "rootlesskit" || prog.starts_with("com.docker") || prog == "vpnkit" {
            continue; // Traefik / dnsmasq, or docker publishing a container port (named above)
        }
        if l.program.is_none() && !containers.is_empty() {
            continue; // a root-owned socket we cannot see into, and docker has containers on this port: those are it
        }
        let s = match (&l.program, l.pid) {
            (Some(p), Some(pid)) => format!("{p} (pid {pid})"),
            (Some(p), None) => p.clone(),
            (None, Some(pid)) => format!("a program with pid {pid}"),
            (None, None) if port == 53 && brew_dnsmasq() => "Homebrew dnsmasq (stop it: sudo brew services stop dnsmasq)".to_string(),
            (None, None) => "a system service (run `sudo lsof -nP -i :PORT` to see which)".replace("PORT", &port.to_string()),
        };
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real listener from another program must be reported by name (needs `ss` and python3).
    #[cfg(target_os = "linux")]
    #[test]
    fn reports_a_foreign_listener_by_name() {
        if !exists("ss") || !exists("python3") {
            return;
        }
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let mut child = std::process::Command::new("python3")
            .args(["-c", &format!("import socket,time; s=socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(('127.0.0.1',{port})); s.listen(); time.sleep(20)")])
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(600));
        let who = conflicts(port);
        let _ = child.kill();
        assert!(who.iter().any(|w| w.starts_with("python3") && w.contains("pid")), "{who:?}");
    }

    #[test]
    fn recognises_a_homebrew_dnsmasq() {
        assert!(is_brew_dnsmasq("612 /opt/homebrew/opt/dnsmasq/sbin/dnsmasq --keep-in-foreground -C /opt/homebrew/etc/dnsmasq.conf"));
        assert!(is_brew_dnsmasq("612 /usr/local/opt/dnsmasq/sbin/dnsmasq"));
        assert!(!is_brew_dnsmasq("900 /usr/sbin/dnsmasq -C /etc/dnsmasq.conf"));
    }

    #[test]
    fn parses_ss_output() {
        let out = "\
tcp   LISTEN 0 511  0.0.0.0:80     0.0.0.0:*  users:((\"nginx\",pid=812,fd=6),(\"nginx\",pid=811,fd=6))
tcp   LISTEN 0 4096 [::]:443       [::]:*     users:((\"docker-proxy\",pid=2000,fd=8))
udp   UNCONN 0 0    127.0.0.53%lo:53 0.0.0.0:* users:((\"systemd-resolve\",pid=600,fd=13))
udp   UNCONN 0 0    127.0.0.1:53   0.0.0.0:*  users:((\"dnsmasq\",pid=900,fd=4))
tcp   LISTEN 0 128  0.0.0.0:22     0.0.0.0:*
";
        let l80 = parse_ss(out, 80);
        assert_eq!(l80, vec![Listener { program: Some("nginx".into()), pid: Some(812) }]);
        assert_eq!(parse_ss(out, 443)[0].program.as_deref(), Some("docker-proxy"));
        let l53 = parse_ss(out, 53);
        assert_eq!(l53.len(), 1, "the systemd-resolved stub on 127.0.0.53 does not clash");
        assert_eq!(l53[0].program.as_deref(), Some("dnsmasq"));
        assert!(parse_ss(out, 8080).is_empty());
    }
}
