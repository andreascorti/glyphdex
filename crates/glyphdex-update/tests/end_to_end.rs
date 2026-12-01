//! The whole update path against a local static server: a fake `latest.json`
//! signed with a test key, a fake signed `.app.tar.gz`, the real curl fetcher,
//! then the swap on a scratch bundle in a temp folder. Nothing here touches the
//! network or an installed app.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use ed25519_dalek::SigningKey;
use flate2::{Compression, write::GzEncoder};
use glyphdex_update::check::{CheckOutcome, CheckParams, check};
use glyphdex_update::flow::{Dirs, download_and_stage};
use glyphdex_update::install::{Launcher, SwapPlan, swap};
use glyphdex_update::release::{ArtifactInput, build_manifest};
use glyphdex_update::{CurlFetcher, Error, sign};

/// Serves every file in `root` by its path. Returns the base URL.
fn serve(root: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = req
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .trim_start_matches('/')
                .to_string();
            let resp = match std::fs::read(root.join(&path)) {
                Ok(body) => {
                    let mut r = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .into_bytes();
                    r.extend(body);
                    r
                }
                Err(_) => {
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_vec()
                }
            };
            let _ = s.write_all(&resp);
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn make_archive(path: &Path, tag: &str) {
    let gz = GzEncoder::new(std::fs::File::create(path).unwrap(), Compression::fast());
    let mut b = tar::Builder::new(gz);
    for (name, data, mode) in [
        (
            "Glyphdex.app/Contents/Info.plist",
            b"<plist/>".as_slice(),
            0o644,
        ),
        (
            "Glyphdex.app/Contents/MacOS/glyphdex",
            tag.as_bytes(),
            0o755,
        ),
    ] {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(mode);
        h.set_entry_type(tar::EntryType::Regular);
        h.set_cksum();
        b.append_data(&mut h, name, data).unwrap();
    }
    b.into_inner().unwrap().finish().unwrap();
}

fn installed_app(dir: &Path, tag: &str) -> PathBuf {
    let app = dir.join("Glyphdex.app");
    std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
    std::fs::write(app.join("Contents/Info.plist"), "<plist/>").unwrap();
    let exe = app.join("Contents/MacOS/glyphdex");
    std::fs::write(&exe, tag).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    app
}

struct Starts(RefCell<Vec<String>>);
impl Launcher for Starts {
    fn launch(&self, app: &Path) -> std::io::Result<()> {
        let tag = std::fs::read_to_string(app.join("Contents/MacOS/glyphdex"))?;
        self.0.borrow_mut().push(tag);
        Ok(())
    }
    fn started(&self) -> bool {
        true
    }
}

/// Publishes version `version` (signed with `key`) into `www` and returns the base URL.
fn publish(www: &Path, base_of: impl Fn(u16) -> String, version: &str, key: &SigningKey) -> String {
    std::fs::create_dir_all(www).unwrap();
    let archive_name = format!("Glyphdex-{version}-macos-test.app.tar.gz");
    make_archive(&www.join(&archive_name), "new build");
    let base = serve(www.to_path_buf());
    let port: u16 = base.rsplit(':').next().unwrap().parse().unwrap();
    let url = format!("{}/{archive_name}", base_of(port));
    let platform = glyphdex_update::manifest::platform_key();
    let (manifest, sig) = build_manifest(
        version,
        "- feat: something new",
        "2026-12-01T00:00:00Z",
        &[ArtifactInput {
            platform,
            url,
            path: www.join(&archive_name),
        }],
        key,
        None,
    )
    .unwrap();
    std::fs::write(www.join("latest.json"), manifest).unwrap();
    std::fs::write(www.join("latest.json.sig"), sig).unwrap();
    base
}

#[test]
fn check_download_verify_stage_and_swap() {
    let t = tempfile::tempdir().unwrap();
    let key = SigningKey::from_bytes(&[42; 32]);
    let base = publish(
        &t.path().join("www"),
        |p| format!("http://127.0.0.1:{p}"),
        "0.9.0",
        &key,
    );
    let dirs = Dirs {
        support: t.path().join("support"),
        downloads: t.path().join("cache/updates"),
    };
    let fetcher = CurlFetcher::default();
    let trusted = [key.verifying_key()];
    let manifest_url = format!("{base}/latest.json");
    let platform = glyphdex_update::manifest::platform_key();
    let params = |current: &'static str, etag: Option<&'static str>| CheckParams {
        manifest_url: &manifest_url,
        current_version: current,
        platform: &platform,
        trusted: &trusted,
        etag,
    };

    // Same version: nothing to do.
    assert!(matches!(
        check(&fetcher, &params("0.9.0", None)).unwrap(),
        CheckOutcome::UpToDate { .. }
    ));

    // Older app: an update is offered.
    let CheckOutcome::Available { release, .. } = check(&fetcher, &params("0.1.0", None)).unwrap()
    else {
        panic!("expected an update");
    };
    assert_eq!(release.version, "0.9.0");

    let mut last = (0, 0);
    let staged = download_and_stage(&fetcher, &release, &dirs, &mut |d, t| last = (d, t)).unwrap();
    assert_eq!(last.0, last.1);
    assert!(staged.app.ends_with("staging/0.9.0/Glyphdex.app"));
    assert!(staged.archive.starts_with(&dirs.downloads));

    // Swap onto a scratch "installed" app.
    let apps = t.path().join("Applications");
    std::fs::create_dir_all(&apps).unwrap();
    let target = installed_app(&apps, "old build");
    let launcher = Starts(RefCell::new(vec![]));
    let mut log = vec![];
    swap(
        &SwapPlan {
            target: &target,
            new_app: &staged.app,
            version: "0.9.0",
            team_id: &|_: &Path| None,
        },
        &launcher,
        &mut |m| log.push(m.to_string()),
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(target.join("Contents/MacOS/glyphdex")).unwrap(),
        "new build"
    );
    assert_eq!(*launcher.0.borrow(), ["new build"]);
    assert!(!apps.join(".Glyphdex.app.glyphdex-backup").exists());
}

#[test]
fn a_manifest_signed_by_another_key_is_refused_end_to_end() {
    let t = tempfile::tempdir().unwrap();
    let attacker = SigningKey::from_bytes(&[66; 32]);
    let base = publish(
        &t.path().join("www"),
        |p| format!("http://127.0.0.1:{p}"),
        "0.9.0",
        &attacker,
    );
    let trusted = [SigningKey::from_bytes(&[42; 32]).verifying_key()];
    let platform = glyphdex_update::manifest::platform_key();
    let err = check(
        &CurlFetcher::default(),
        &CheckParams {
            manifest_url: &format!("{base}/latest.json"),
            current_version: "0.1.0",
            platform: &platform,
            trusted: &trusted,
            etag: None,
        },
    )
    .unwrap_err();
    assert!(matches!(err, Error::BadSignature(_)));
}

#[test]
fn a_tampered_archive_is_refused_after_the_download() {
    let t = tempfile::tempdir().unwrap();
    let key = SigningKey::from_bytes(&[42; 32]);
    let www = t.path().join("www");
    let base = publish(&www, |p| format!("http://127.0.0.1:{p}"), "0.9.0", &key);
    // Swap the archive for another file of the same length after signing.
    let name = "Glyphdex-0.9.0-macos-test.app.tar.gz";
    let mut bytes = std::fs::read(www.join(name)).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(www.join(name), bytes).unwrap();

    let trusted = [key.verifying_key()];
    let platform = glyphdex_update::manifest::platform_key();
    let fetcher = CurlFetcher::default();
    let CheckOutcome::Available { release, .. } = check(
        &fetcher,
        &CheckParams {
            manifest_url: &format!("{base}/latest.json"),
            current_version: "0.1.0",
            platform: &platform,
            trusted: &trusted,
            etag: None,
        },
    )
    .unwrap() else {
        panic!("expected an update");
    };
    let dirs = Dirs {
        support: t.path().join("support"),
        downloads: t.path().join("cache/updates"),
    };
    let err = download_and_stage(&fetcher, &release, &dirs, &mut |_, _| {}).unwrap_err();
    assert!(matches!(err, Error::Integrity(_)), "{err}");
    assert!(!dirs.staging().exists(), "nothing may be unpacked");
}

#[test]
fn an_unsigned_release_is_ignored() {
    let t = tempfile::tempdir().unwrap();
    let key = SigningKey::from_bytes(&[42; 32]);
    let www = t.path().join("www");
    let base = publish(&www, |p| format!("http://127.0.0.1:{p}"), "0.9.0", &key);
    std::fs::remove_file(www.join("latest.json.sig")).unwrap();
    let trusted = [key.verifying_key()];
    let platform = glyphdex_update::manifest::platform_key();
    let err = check(
        &CurlFetcher::default(),
        &CheckParams {
            manifest_url: &format!("{base}/latest.json"),
            current_version: "0.1.0",
            platform: &platform,
            trusted: &trusted,
            etag: None,
        },
    )
    .unwrap_err();
    assert!(err.is_unsigned());
    let _ = sign::TRUSTED_PUBLIC_KEYS;
}
