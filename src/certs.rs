//! Issues certs/local.pem for every name in domains.json, signed by the mkcert root CA.
//! Done in Rust (rcgen) so Windows does not need openssl, and so the lifetime is not capped.
use crate::sys::{Ctx, capture, run, say, write_file};
use anyhow::{Context, Result, bail};
use rcgen::{
    CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType,
};
use std::{fs, path::Path};
use time::{Duration, OffsetDateTime};

/// Trusts the mkcert root CA everywhere it is needed (creating the CA when missing).
/// On Linux the system-store step is queued in the caller's administrator batch, so the whole install asks for the
/// password once, instead of mkcert asking for sudo twice. Browsers (NSS) need no root and are done right away.
pub fn trust_ca(ctx: Ctx) -> Result<()> {
    #[cfg(target_os = "linux")]
    if trust_ca_linux(ctx)? {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    if crate::sys::CAPTURE.load(std::sync::atomic::Ordering::Relaxed) {
        return trust_ca_macos(ctx); // `mkcert -install` calls sudo, which cannot ask for a password without a terminal
    }
    run(ctx, "mkcert", &["-install"])
}

/// Issuing any certificate makes mkcert create the root CA, without trusting it (so without sudo).
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn create_ca(pem_path: &Path) -> Result<()> {
    if pem_path.exists() {
        return Ok(());
    }
    let tmp = std::env::temp_dir().join(format!("ti-mkcert-{}", std::process::id()));
    fs::create_dir_all(&tmp)?;
    let made = std::process::Command::new("mkcert").current_dir(&tmp).args(["-cert-file", "c.pem", "-key-file", "k.pem", "localhost"]).output();
    let _ = fs::remove_dir_all(&tmp);
    made.context("could not run mkcert")?;
    Ok(())
}

/// macOS window: trust the root CA in the user's login keychain. macOS shows its own password / Touch ID dialog.
#[cfg(target_os = "macos")]
fn trust_ca_macos(ctx: Ctx) -> Result<()> {
    let caroot = capture("mkcert", &["-CAROOT"]).context("`mkcert -CAROOT` failed")?;
    let pem = Path::new(&caroot).join("rootCA.pem");
    if !ctx.dry {
        create_ca(&pem)?;
    }
    let home = std::env::var("HOME").context("HOME is not set")?;
    let keychain = format!("{home}/Library/Keychains/login.keychain-db");
    run(ctx, "security", &["add-trusted-cert", "-r", "trustRoot", "-k", &keychain, &pem.to_string_lossy()])
}

#[cfg(target_os = "linux")]
fn trust_ca_linux(ctx: Ctx) -> Result<bool> {
    // where this distribution keeps extra root CAs, and how it rebuilds its bundle
    let layouts = [
        ("/etc/ca-certificates/trust-source/anchors", "crt", "trust extract-compat"),
        ("/usr/local/share/ca-certificates", "crt", "update-ca-certificates"),
        ("/etc/pki/ca-trust/source/anchors", "pem", "update-ca-trust extract"),
        ("/usr/share/pki/trust/anchors", "pem", "update-ca-certificates"),
    ];
    let Some((dir, ext, refresh)) = layouts.iter().find(|(d, _, _)| Path::new(d).is_dir()) else { return Ok(false) };
    if ctx.dry {
        ctx.step("trust the mkcert root CA in the system store and in the browsers");
        return Ok(true);
    }
    let caroot = capture("mkcert", &["-CAROOT"]).context("`mkcert -CAROOT` failed")?;
    let pem_path = Path::new(&caroot).join("rootCA.pem");
    create_ca(&pem_path)?;
    let pem = fs::read(&pem_path).context("rootCA.pem is missing")?;
    let (_, parsed) = x509_parser::pem::parse_x509_pem(&pem).map_err(|e| anyhow::anyhow!("cannot read rootCA.pem: {e}"))?;
    let serial = parsed.parse_x509().map_err(|e| anyhow::anyhow!("cannot read rootCA.pem: {e}"))?.serial.to_string();
    // the same file name mkcert would use, so mkcert and this app agree on what is installed
    let dest = format!("{dir}/mkcert_development_CA_{serial}.{ext}");
    if fs::read(&dest).is_ok_and(|have| have == pem) {
        say("==> the system store already trusts the local CA (no password needed)");
    } else {
        crate::sys::run_elevated(ctx, "trust the local root CA in the system store", &format!("cp '{}' '{dest}' && {refresh}", pem_path.display()))?;
    }
    // Firefox / Chrome (NSS) need no root
    let out = std::process::Command::new("mkcert").arg("-install").env("TRUST_STORES", "nss").stdin(std::process::Stdio::null()).output().context("could not run mkcert")?;
    for line in String::from_utf8_lossy(&out.stdout).lines().chain(String::from_utf8_lossy(&out.stderr).lines()) {
        if !line.trim().is_empty() {
            say(&format!("    {line}"));
        }
    }
    Ok(true)
}

/// Apple rejects server certificates that are valid for longer than this, even from a trusted local CA.
pub const MAX_DAYS: i64 = 825;

pub fn issue(ctx: Ctx, dir: &Path, domains: &[String], days: i64, force: bool) -> Result<()> {
    let certs = dir.join("certs");
    let stamp = certs.join(".issued-for");
    if domains.is_empty() {
        bail!("domains.json has no names");
    }
    let domains = &crate::net::cert_names(domains);
    let wanted = domains.join("\n");
    if !force
        && certs.join("local.pem").exists()
        && fs::read_to_string(&stamp).map(|s| s == wanted).unwrap_or(false)
    {
        say("==> certs/local.pem already covers all names (use --force-certs to regenerate)");
        return Ok(());
    }

    // Creates the root CA when missing and trusts it. Skipped when the CA already exists and the system
    // trusts it: no reinstall, no password prompt. (The "Install local CA" button still forces it.)
    let trusted = capture("mkcert", &["-CAROOT"])
        .and_then(|c| fs::read(Path::new(&c).join("rootCA.pem")).ok())
        .and_then(|pem| ca_trusted(&pem))
        == Some(true);
    if trusted {
        say("==> local CA already trusted by the system, not reinstalling it");
    } else {
        trust_ca(ctx)?;
    }
    if ctx.dry {
        ctx.step("issue certs/local.pem for the names in domains.json");
        return Ok(());
    }
    let caroot = capture("mkcert", &["-CAROOT"]).context("`mkcert -CAROOT` failed")?;
    let ca_pem = fs::read_to_string(Path::new(&caroot).join("rootCA.pem")).context("rootCA.pem missing")?;
    let ca_key_pem =
        fs::read_to_string(Path::new(&caroot).join("rootCA-key.pem")).context("rootCA-key.pem missing")?;
    let ca_key = KeyPair::from_pem(&ca_key_pem).context("cannot read the mkcert CA key")?;
    let ca = CertificateParams::from_ca_cert_pem(&ca_pem)?.self_signed(&ca_key)?;

    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::OrganizationName, "mkcert development certificate");
    params.distinguished_name = dn;
    params.is_ca = IsCa::ExplicitNoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature, KeyUsagePurpose::KeyEncipherment];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.not_before = OffsetDateTime::now_utc() - Duration::hours(1);
    params.not_after = OffsetDateTime::now_utc() + Duration::days(days);
    params.subject_alt_names = domains
        .iter()
        .map(|d| Ok(SanType::DnsName(d.as_str().try_into()?)))
        .collect::<Result<_, rcgen::Error>>()?;

    let key = KeyPair::generate()?;
    let cert = params.signed_by(&key, &ca, &ca_key)?;

    if certs.join("local.pem").exists() {
        let _ = fs::copy(certs.join("local.pem"), certs.join("local.pem.bak"));
        let _ = fs::copy(certs.join("local-key.pem"), certs.join("local-key.pem.bak"));
    }
    write_file(ctx, &certs.join("local.pem"), &cert.pem())?;
    write_private_key(ctx, &certs.join("local-key.pem"), &key.serialize_pem())?;
    write_file(ctx, &stamp, &wanted)?;
    say(&format!("==> issued certs/local.pem for {days} days ({} names)", domains.len()));
    Ok(())
}

/// Writes the private key readable by the owner only, from the first byte on (no world-readable moment).
fn write_private_key(ctx: Ctx, path: &Path, pem: &str) -> Result<()> {
    ctx.step(&format!("write {}", path.display()));
    if ctx.dry {
        return Ok(());
    }
    use std::io::Write;
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path).with_context(|| format!("writing {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(fs::Permissions::from_mode(0o600))?; // also when the file already existed
    }
    f.write_all(pem.as_bytes())?;
    Ok(())
}

/// Would `issue` create a new certificate for these names?
pub fn needs_issue(dir: &Path, domains: &[String]) -> bool {
    let domains = &crate::net::cert_names(domains);
    let certs = dir.join("certs");
    !(certs.join("local.pem").exists() && fs::read_to_string(certs.join(".issued-for")).map(|s| s == domains.join("\n")).unwrap_or(false))
}

#[derive(Default, Clone)]
pub struct CertStatus {
    pub mkcert_installed: bool,
    pub ca_dir: Option<String>,
    /// Some(true) when the system trust store already trusts that root CA (independent of any issued certificate)
    pub ca_trusted: Option<bool>,
    pub exists: bool,
    pub expires: Option<String>,
    pub days_left: Option<i64>,
    pub names: Vec<String>,
    /// names from domains.json that the certificate does not cover
    pub missing: Vec<String>,
    /// Some(true) when the certificate was issued by the local mkcert root CA
    pub from_local_ca: Option<bool>,
    pub error: Option<String>,
}

pub fn status(dir: &Path, domains: &[String]) -> CertStatus {
    use x509_parser::pem::parse_x509_pem;
    let mut st = CertStatus { mkcert_installed: crate::sys::exists("mkcert"), ..Default::default() };
    let caroot = capture("mkcert", &["-CAROOT"]);
    let ca_pem = caroot.as_ref().and_then(|c| fs::read(Path::new(c).join("rootCA.pem")).ok());
    st.ca_dir = caroot.filter(|_| ca_pem.is_some());
    st.ca_trusted = ca_pem.as_deref().and_then(ca_trusted);

    let Ok(pem) = fs::read(dir.join("certs").join("local.pem")) else { return st };
    st.exists = true;
    let parsed = parse_x509_pem(&pem).map_err(|e| e.to_string()).and_then(|(_, p)| {
        p.parse_x509().map(|c| c.into_owned_info()).map_err(|e| e.to_string())
    });
    match parsed {
        Err(e) => st.error = Some(format!("cannot read certificate: {e}")),
        Ok((not_after, issuer, sans)) => {
            st.days_left = Some((not_after - OffsetDateTime::now_utc().unix_timestamp()) / 86400);
            st.expires = OffsetDateTime::from_unix_timestamp(not_after).ok().map(|d| d.date().to_string());
            st.missing = domains.iter().filter(|d| !sans.contains(d) && !crate::net::wildcard_under_ending(d)).cloned().collect();
            st.names = sans;
            if let Some(Ok((_, ca))) = ca_pem.as_deref().map(parse_x509_pem) {
                st.from_local_ca = ca.parse_x509().ok().map(|c| c.subject().to_string() == issuer);
            }
        }
    }
    st
}

/// The NSS certificate databases of Chrome and of every Firefox profile (deb, snap and flatpak installs).
#[cfg(target_os = "linux")]
fn nss_dbs() -> Vec<std::path::PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else { return vec![] };
    let mut v = vec![home.join(".pki").join("nssdb")];
    for base in [".mozilla/firefox", "snap/firefox/common/.mozilla/firefox", ".var/app/org.mozilla.firefox/.mozilla/firefox"] {
        for e in fs::read_dir(home.join(base)).into_iter().flatten().flatten() {
            v.push(e.path());
        }
    }
    v.retain(|d| d.join("cert9.db").exists());
    v
}

/// Is this root CA already in the system trust store? The CA is machine-wide (shared by every mkcert
/// user on this computer), so it can be trusted before this tool ever issued a certificate.
fn ca_trusted(ca_pem: &[u8]) -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        let want = String::from_utf8_lossy(ca_pem).trim().to_string();
        let dirs = [
            "/usr/local/share/ca-certificates",
            "/etc/pki/ca-trust/source/anchors",
            "/usr/share/pki/trust/anchors",
            "/etc/ca-certificates/trust-source/anchors",
        ];
        let system = dirs.iter().any(|d| {
            fs::read_dir(d).into_iter().flatten().flatten().any(|e| {
                e.file_name().to_string_lossy().starts_with("mkcert_development_CA_")
                    && fs::read_to_string(e.path()).map(|t| t.trim() == want).unwrap_or(false)
            })
        });
        if !system {
            return Some(false);
        }
        // Firefox and Chrome use their own NSS databases: when we can look into them, each must hold the CA too
        if crate::sys::exists("certutil") {
            let missing = nss_dbs().iter().any(|db| !capture("certutil", &["-L", "-d", &format!("sql:{}", db.display())]).is_some_and(|l| l.contains("mkcert development CA")));
            if missing {
                return Some(false);
            }
        }
        return Some(true);
    }
    #[cfg(target_os = "macos")]
    {
        let tmp = std::env::temp_dir().join(format!("ti-rootca-{}.pem", std::process::id()));
        fs::write(&tmp, ca_pem).ok()?;
        let ok = capture("security", &["verify-cert", "-c", &tmp.to_string_lossy()]).is_some();
        let _ = fs::remove_file(&tmp);
        return Some(ok);
    }
    #[cfg(target_os = "windows")]
    {
        let (_, pem) = x509_parser::pem::parse_x509_pem(ca_pem).ok()?;
        let serial = pem.parse_x509().ok()?.raw_serial_as_string().replace(':', "");
        return Some(capture("certutil", &["-user", "-store", "Root", &serial]).is_some());
    }
    #[allow(unreachable_code)]
    None
}

trait OwnedInfo {
    fn into_owned_info(self) -> (i64, String, Vec<String>);
}

impl OwnedInfo for x509_parser::certificate::X509Certificate<'_> {
    fn into_owned_info(self) -> (i64, String, Vec<String>) {
        use x509_parser::extensions::GeneralName;
        let sans = self
            .subject_alternative_name()
            .ok()
            .flatten()
            .map(|e| {
                e.value
                    .general_names
                    .iter()
                    .filter_map(|g| if let GeneralName::DNSName(d) = g { Some(d.to_string()) } else { None })
                    .collect()
            })
            .unwrap_or_default();
        (self.validity().not_after.timestamp(), self.issuer().to_string(), sans)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_name_means_a_new_certificate() {
        let dir = std::env::temp_dir().join(format!("ti-needs-issue-{}", std::process::id()));
        let certs = dir.join("certs");
        fs::create_dir_all(&certs).unwrap();
        let a = vec!["a.localhost".to_string()];
        let ab = vec!["a.localhost".to_string(), "b.localhost".to_string()];
        assert!(needs_issue(&dir, &a), "no certificate yet");
        fs::write(certs.join("local.pem"), "x").unwrap();
        fs::write(certs.join(".issued-for"), crate::net::cert_names(&a).join("\n")).unwrap();
        assert!(!needs_issue(&dir, &a), "same names: nothing to do");
        assert!(needs_issue(&dir, &ab), "a name was added: issue again");
        let _ = fs::remove_dir_all(&dir);
    }
}
