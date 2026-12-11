<p align="center">
  <img src="packaging/icons/icon-256.png" alt="local-development logo" width="128">
</p>

# local-development

A single app that sets up local HTTPS development on Linux, macOS and Windows: Traefik as the entry point, a trusted [mkcert](https://github.com/FiloSottile/mkcert) certificate, and dnsmasq for your development domains. Use it as a window or from the command line.

## Requirements
- Docker with Compose v2
- mkcert (`install` installs it with your package manager when it is missing)
- Free ports 80, 443 and 53 (`doctor` tells you what is using them)

## Quick start
1. Open the app (or run `local-development gui`).
2. On **Settings**, pick the install directory and the service domain (`localhost` by default, or for example `test`).
3. Press **Save & apply**.
4. Open `https://traefik.<domain>`.

## Connect a project
Join the `traefik` network and add these labels. Use the `https` entrypoint with TLS: plain `http` is redirected to `https`, so a route that only listens on `http` returns 404.

```yaml
services:
  app:
    networks: [default, traefik]
    labels:
      - traefik.enable=true
      - traefik.docker.network=traefik
      - traefik.http.routers.app.rule=Host(`app.test`)
      - traefik.http.routers.app.entrypoints=https
      - traefik.http.routers.app.tls=true
      - traefik.http.services.app.loadbalancer.server.port=80
networks:
  traefik:
    external: true
```

Then press **Save & apply** (see [Automatic names](#automatic-names)).

If the app builds absolute URLs, set them to `https://`. Behind Traefik it must trust the proxy headers, and a dev server's hot-reload socket (Vite, Nuxt) must use `wss` on port 443.

## Names and DNS

`certs/domains.json` lists the hostnames for the certificate and DNS:
```json
{ "domains": ["traefik.test", "dozzle.test", "*.dev.example.nl"] }
```
JSON has no comments. A legacy `domains.txt` is read when no `domains.json` exists and converted on `install`.

### DNS zones
dnsmasq answers `127.0.0.1` for each zone, and your system sends only those zones to it. A zone covers itself and everything under it. The **Domains** tab shows a `*.name` zone once a name has two or more subdomains: purple is DNS only, green is also covered by the certificate.

| You list | Zone |
|---|---|
| a name ending in `.test`, `.internal`, `.localdomain` or `.home.arpa` | the whole ending, e.g. `test` |
| `*.dev.example.nl` | `dev.example.nl` |
| `app.example.nl` | `app.example.nl` |
| a `.localhost` name | none: your system and browser resolve these themselves |

Public endings are never taken over as a whole. `.local` belongs to mDNS and gets no special treatment.

### Service domain
Traefik and Dozzle are served on `traefik.<domain>` and `dozzle.<domain>`. Set it in **Settings** or with `--domain test`. Both names are added to `domains.json`.

### Automatic names
On **Save & apply** (and `install`), names in the `Host(...)` rules of running containers are added to `domains.json` when they end in `.localhost` or one of the private endings above. Public names are only added by hand. A name you remove comes back while its container still runs.

### Certificate
The certificate covers every listed name, plus `*.<name>` for each name with two or more subdomains, so new subdomains there work over HTTPS right away. Browsers reject a wildcard directly under an ending (`*.test`). It is valid for 825 days, the longest Apple accepts.

### Container to container
Traefik gets a network alias for every plain hostname, so containers on the `traefik` network can call other stacks by name. Aliases cannot be wildcards, so list each name a container calls. Some tools (such as curl) always treat `.localhost` as the container itself: use `.test` for these calls.

A container also needs to trust the certificate: mount the docker volume `mkcert-ca` (external: true) and point its CA setting at `rootCA.pem`, e.g. `NODE_EXTRA_CA_CERTS` for Node.

## Window
- **Domains**: add, edit and remove names, search them, and see the DNS zones. **Save** only writes the file.
- **Certificate**: status, expiry, names covered, and buttons to trust the local CA and re-issue.
- **Settings**: install directory, service domain, Dozzle, dry run, prerequisites, containers and uninstall.
- **Save & apply**: writes the compose file and dnsmasq config, issues the certificate, restarts containers and updates host DNS. You are asked for your password when host DNS changes.

## Command line
```
local-development install            # network, files, certificate, containers, host DNS
local-development apply              # same as "Save & apply"
local-development status
local-development doctor             # check the requirements and ports
local-development certs              # re-issue the certificate
local-development ca                 # copy the root CA certificate into the mkcert-ca volume
local-development uninstall          # containers and host DNS routing (files and CA stay)
```

| Option | What |
|---|---|
| `--dir <path>` | install directory (default `~/local-development`) |
| `--domain <name>` | service domain (default `localhost`) |
| `--dry-run` | only show what would happen |
| `--no-dozzle` | leave out Dozzle, the container log viewer (`--dozzle` adds it) |
| `--dozzle-running-only` | hide stopped containers in Dozzle |
| `--no-dns` | do not touch the host DNS configuration |
| `--subnet <cidr>` | subnet for a new `traefik` network |
| `--force-certs` | re-issue even when the certificate is still valid |

## What it changes on your machine

| What | Details |
|---|---|
| Docker network `traefik` | created when missing, with a pinned address for Traefik; an existing one is reused |
| Docker volume `mkcert-ca` | the root CA *certificate*, never the key |
| Containers | `traefik`, `dnsmasq`, optionally `dozzle` |
| Install directory | `compose.yaml`, `dnsmasq.conf`, `certs/`, `dynamic/` |
| Host DNS, Linux | `/etc/systemd/resolved.conf.d/traefik-dev.conf` (needs systemd-resolved) |
| Host DNS, macOS | `/etc/resolver/<zone>` |
| Host DNS, Windows | NRPT rules (run from an elevated terminal) |
| Trust store | the mkcert root CA |

An existing `domains.json` is never overwritten. The compose file is rewritten to match your settings, with the old one kept as `compose.yaml.bak`. `uninstall` leaves the network and volume alone.

An existing `/etc/resolver/<zone>` file is overwritten, and `uninstall` removes it.

## macOS
- In the window, certificate trust is added to your login keychain through the macOS password or Touch ID dialog. From a terminal, `mkcert -install` is used. Firefox keeps its own certificate store and may need `mkcert -install`.
- The app adds `/usr/local/bin`, `/opt/homebrew/bin` and `~/.docker/bin` to its `PATH`, so it finds your tools when started from Finder.
- The app is signed locally, not notarised. On another Mac, allow it under **System Settings → Privacy & Security → Open Anyway**.

## Troubleshooting
| Problem | Fix |
|---|---|
| Port 53 in use by Homebrew dnsmasq | `sudo brew services stop dnsmasq`. Its other names stop resolving unless you list them here. |
| A project shows 404 | Give its router `entrypoints=https` and `tls=true`. |
| `dig` or `nslookup` cannot find a name on macOS | They ignore `/etc/resolver`. Test with a browser or `curl`. |
| A new container's name does not resolve | Press **Save & apply**. |
| Something failed in the window | Open **Log** at the bottom. |

## Build
```
cargo build --release                         # target/release/local-development
cargo build --release --no-default-features   # without the window
cargo test
scripts/build-macos.sh                        # dist/: the .app and a .dmg (this Mac's architecture)
scripts/package.sh                            # Linux, macOS and Windows packages (needs docker and makepkg)
scripts/make_icons.py                         # redraw the app icons
```
