//! Release tooling for the update signing key and manifest (ADR 0017).
//!
//!   glyphdex-release keygen
//!       print a new private key and its public key
//!   glyphdex-release manifest --version V --notes-file F --out DIR
//!       --artifact PLATFORM=URL=FILE [--artifact ...]
//!       write DIR/latest.json and DIR/latest.json.sig. The private key comes
//!       from UPDATE_SIGNING_KEY; UPDATE_SIGNING_KEY_PREVIOUS (optional) signs
//!       the announcement of a new public key (rotation).
//!   glyphdex-release verify --manifest F --sig F --public-key B64 [--artifact PLATFORM=FILE]...
//!       check a manifest, its signature and artifacts the way the app does

use std::path::PathBuf;

use glyphdex_update::manifest::Manifest;
use glyphdex_update::release::{ArtifactInput, build_manifest};
use glyphdex_update::{download, sign};

fn main() {
    if let Err(message) = run(std::env::args().skip(1).collect()) {
        eprintln!("error: {message}");
        std::process::exit(1);
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn flags(args: &[String], name: &str) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == name)
        .map(|w| w[1].clone())
        .collect()
}

fn run(args: Vec<String>) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("keygen") => {
            let key = sign::generate_signing_key().map_err(|e| e.to_string())?;
            println!("PRIVATE_KEY={}", sign::private_key_b64(&key));
            println!("PUBLIC_KEY={}", sign::public_key_b64(&key));
            Ok(())
        }
        Some("manifest") => manifest(&args),
        Some("verify") => verify(&args),
        _ => Err("usage: glyphdex-release keygen | manifest ... | verify ...".into()),
    }
}

fn manifest(args: &[String]) -> Result<(), String> {
    let version = flag(args, "--version").ok_or("--version is required")?;
    let out = PathBuf::from(flag(args, "--out").ok_or("--out is required")?);
    let notes = match flag(args, "--notes-file") {
        Some(f) => std::fs::read_to_string(&f).map_err(|e| format!("{f}: {e}"))?,
        None => String::new(),
    };
    let secret =
        std::env::var("UPDATE_SIGNING_KEY").map_err(|_| "UPDATE_SIGNING_KEY is not set")?;
    let key = sign::parse_signing_key(&secret).map_err(|e| e.to_string())?;
    let previous = match std::env::var("UPDATE_SIGNING_KEY_PREVIOUS") {
        Ok(v) if !v.trim().is_empty() => {
            Some(sign::parse_signing_key(&v).map_err(|e| e.to_string())?)
        }
        _ => None,
    };
    let mut artifacts = Vec::new();
    for spec in flags(args, "--artifact") {
        let parts: Vec<&str> = spec.splitn(3, '=').collect();
        let [platform, url, file] = parts[..] else {
            return Err(format!("--artifact must be PLATFORM=URL=FILE, got {spec}"));
        };
        artifacts.push(ArtifactInput {
            platform: platform.into(),
            url: url.into(),
            path: file.into(),
        });
    }
    let pub_date = flag(args, "--pub-date").unwrap_or_else(now_utc);
    let (bytes, signature) = build_manifest(
        &version,
        notes.trim(),
        &pub_date,
        &artifacts,
        &key,
        previous.as_ref(),
    )
    .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    std::fs::write(out.join("latest.json"), bytes).map_err(|e| e.to_string())?;
    std::fs::write(out.join("latest.json.sig"), format!("{signature}\n"))
        .map_err(|e| e.to_string())?;
    println!("wrote {}/latest.json and latest.json.sig", out.display());
    Ok(())
}

fn verify(args: &[String]) -> Result<(), String> {
    let read = |name: &str| -> Result<Vec<u8>, String> {
        let f = flag(args, name).ok_or(format!("{name} is required"))?;
        std::fs::read(&f).map_err(|e| format!("{f}: {e}"))
    };
    let bytes = read("--manifest")?;
    let sig = String::from_utf8_lossy(&read("--sig")?).trim().to_string();
    let public = flag(args, "--public-key").ok_or("--public-key is required")?;
    let trusted = [sign::parse_public_key(&public).map_err(|e| e.to_string())?];
    let manifest = Manifest::parse(&bytes).map_err(|e| e.to_string())?;
    let key =
        sign::resolve_manifest_key(&trusted, &manifest, &bytes, &sig).map_err(|e| e.to_string())?;
    for spec in flags(args, "--artifact") {
        let (platform, file) = spec
            .split_once('=')
            .ok_or("--artifact must be PLATFORM=FILE")?;
        let entry = manifest.entry(platform).map_err(|e| e.to_string())?;
        download::verify_artifact(std::path::Path::new(file), &entry, &key)
            .map_err(|e| format!("{platform}: {e}"))?;
        println!("{platform}: artifact ok");
    }
    println!("manifest ok: version {}", manifest.version);
    Ok(())
}

fn now_utc() -> String {
    // `date` is always there on the runners; avoids a date crate for one string.
    std::process::Command::new("date")
        .args(["-u", "+%Y-%m-%dT%H:%M:%SZ"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}
