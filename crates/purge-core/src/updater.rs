//! In-app updates from GitHub releases. Each release carries a .deb and a
//! detached ed25519 signature made with a key that lives only on the
//! maintainer's machine; Purge refuses any download whose signature doesn't
//! match the public key built into it. The root helper checks the signature
//! again before it installs anything.

use std::path::{Path, PathBuf};

/// `owner/repo` of the releases, set at build time.
pub const REPO: Option<&str> = option_env!("PURGE_UPDATE_REPO");
/// Hex ed25519 public key, set at build time.
pub const PUBLIC_KEY: Option<&str> = option_env!("PURGE_UPDATE_PUBKEY");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub page: String,
    pub deb_url: Option<String>,
    pub sig_url: Option<String>,
}

pub fn configured() -> bool {
    REPO.is_some() && PUBLIC_KEY.is_some()
}

fn parts(v: &str) -> Vec<u64> {
    v.trim_start_matches('v')
        .split(['.', '-'])
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    parts(candidate) > parts(current)
}

fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "amd64",
    }
}

/// Ask GitHub for the latest release. `None` when there is no newer one.
pub fn check() -> Result<Option<Release>, String> {
    let repo = REPO.ok_or("Update checks are off in this build.")?;
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let out = crate::process::run(
        &[
            "curl".into(),
            "-fsSL".into(),
            "--max-time".into(),
            "20".into(),
            "-H".into(),
            "Accept: application/vnd.github+json".into(),
            "-A".into(),
            "purge-linux-updater".into(),
            url,
        ],
        std::time::Duration::from_secs(30),
    )
    .map_err(|e| e.to_string())?;
    if out.status != 0 {
        return Err("Couldn't reach the update server.".into());
    }
    let v: serde_json::Value = serde_json::from_str(&out.stdout).map_err(|e| e.to_string())?;
    let tag = v
        .get("tag_name")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    if tag.is_empty() || !is_newer(&tag, VERSION) {
        return Ok(None);
    }
    let assets = v
        .get("assets")
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();
    let find = |suffix: &str| {
        assets.iter().find_map(|a| {
            let name = a.get("name")?.as_str()?;
            name.ends_with(suffix)
                .then(|| a.get("browser_download_url")?.as_str().map(String::from))?
        })
    };
    Ok(Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        notes: v
            .get("body")
            .and_then(|b| b.as_str())
            .unwrap_or("")
            .to_string(),
        page: v
            .get("html_url")
            .and_then(|b| b.as_str())
            .unwrap_or("")
            .to_string(),
        deb_url: find(&format!("_{}.deb", arch())),
        sig_url: find(&format!("_{}.deb.sig", arch())),
    }))
}

/// Verify `file` against a hex ed25519 signature with the built-in key.
pub fn verify(file: &Path, sig_hex: &str, key_hex: &str) -> Result<(), String> {
    let data = std::fs::read(file).map_err(|e| e.to_string())?;
    verify_bytes(&data, sig_hex, key_hex)
}

/// Verify bytes already in memory. The admin helper uses this so the bytes it
/// checks are the bytes it installs.
pub fn verify_bytes(data: &[u8], sig_hex: &str, key_hex: &str) -> Result<(), String> {
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    let key: [u8; 32] = hex::decode(key_hex.trim())
        .map_err(|e| e.to_string())?
        .try_into()
        .map_err(|_| "bad key")?;
    let sig: [u8; 64] = hex::decode(sig_hex.trim())
        .map_err(|e| e.to_string())?
        .try_into()
        .map_err(|_| "bad signature")?;
    let vk = VerifyingKey::from_bytes(&key).map_err(|e| e.to_string())?;
    vk.verify(data, &Signature::from_bytes(&sig))
        .map_err(|_| "The download's signature doesn't match. Purge refused it.".to_string())
}

/// Download the release's .deb and signature into `dir` and verify them.
pub fn download(r: &Release, dir: &Path) -> Result<PathBuf, String> {
    let key = PUBLIC_KEY.ok_or("Update checks are off in this build.")?;
    let (Some(deb), Some(sig)) = (&r.deb_url, &r.sig_url) else {
        return Err("This release has no package for this computer.".into());
    };
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let deb_path = dir.join(format!("purge_{}_{}.deb", r.version, arch()));
    let sig_path = deb_path.with_extension("deb.sig");
    for (url, path) in [(deb, &deb_path), (sig, &sig_path)] {
        let out = crate::process::run(
            &[
                "curl".into(),
                "-fsSL".into(),
                "--max-time".into(),
                "600".into(),
                "-o".into(),
                path.to_string_lossy().into_owned(),
                url.clone(),
            ],
            std::time::Duration::from_secs(620),
        )
        .map_err(|e| e.to_string())?;
        if out.status != 0 {
            return Err("The download failed.".into());
        }
    }
    let sig_hex = std::fs::read_to_string(&sig_path).map_err(|e| e.to_string())?;
    verify(&deb_path, &sig_hex, key)?;
    Ok(deb_path)
}

/// Install a verified .deb through the admin helper, which verifies it again.
pub fn install(deb: &Path) -> Result<(), String> {
    crate::delete::run_helper("install-update", &deb.to_string_lossy()).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_signatures() {
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        use ed25519_dalek::{Signer, SigningKey};
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("x.deb");
        std::fs::write(&f, b"package").unwrap();
        let sig = hex::encode(sk.sign(b"package").to_bytes());
        let key = hex::encode(sk.verifying_key().to_bytes());
        assert!(verify(&f, &sig, &key).is_ok());
        std::fs::write(&f, b"tampered").unwrap();
        assert!(verify(&f, &sig, &key).is_err());
        assert!(verify_bytes(b"package", &sig, &key).is_ok());
        assert!(verify_bytes(b"package!", &sig, &key).is_err());
        assert!(verify_bytes(b"package", "zz", &key).is_err());
    }
}
