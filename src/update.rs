use serde::Deserialize;

const REPO: &str = "Zethu5/price-oxide";
const EXE: &str = "price-oxide.exe";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
    size: u64,
    state: String,
}

pub struct Available {
    pub tag: String,
    url: String,
    sha256: String,
    size: u64,
}

fn version(text: &str) -> Option<[u32; 3]> {
    let parts: [&str; 3] = text.split('.').collect::<Vec<_>>().try_into().ok()?;
    let mut version = [0; 3];
    for (part, number) in parts.into_iter().zip(&mut version) {
        if (part.len() > 1 && part.starts_with('0')) || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    Some(version)
}

fn available(release: Release, current: &str) -> Option<Available> {
    if release.draft
        || release.prerelease
        || version(release.tag_name.strip_prefix('v')?)? <= version(current)?
    {
        return None;
    }
    let url = format!(
        "https://github.com/{REPO}/releases/download/{}/{EXE}",
        release.tag_name
    );
    let asset = release.assets.into_iter().find(|asset| {
        asset.name == EXE
            && asset.state == "uploaded"
            && asset.browser_download_url == url
            && (1..=256 * 1024 * 1024).contains(&asset.size)
    })?;
    let sha256 = asset.digest.as_deref()?.strip_prefix("sha256:")?;
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(Available {
        tag: release.tag_name,
        url,
        sha256: sha256.to_owned(),
        size: asset.size,
    })
}

#[cfg(windows)]
mod desktop {
    use super::*;
    use crate::Result;
    use std::{
        os::windows::process::CommandExt,
        process::{Child, Command},
        sync::mpsc,
        thread,
        time::Duration,
    };
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    pub struct Updates {
        requests: mpsc::Sender<()>,
        results: mpsc::Receiver<(bool, Result<Option<Available>>)>,
        checking: bool,
        status: Option<&'static str>,
        available: Option<Available>,
        helper: Option<Child>,
    }

    impl Updates {
        pub fn start() -> Option<Self> {
            Self::release_build().then(|| Self::new(true))
        }

        pub fn for_settings() -> Self {
            Self::new(Self::release_build())
        }

        fn release_build() -> bool {
            cfg!(feature = "desktop-launcher")
                && option_env!("PRICE_OXIDE_RELEASE_TAG")
                    == Some(concat!("v", env!("CARGO_PKG_VERSION")))
        }

        fn new(check_automatically: bool) -> Self {
            let (requests, receive) = mpsc::channel();
            let (send, results) = mpsc::channel();
            thread::spawn(move || {
                let agent: ureq::Agent = ureq::Agent::config_builder()
                    .timeout_global(Some(Duration::from_secs(15)))
                    .max_redirects(0)
                    .user_agent(concat!("price-oxide/", env!("CARGO_PKG_VERSION")))
                    .build()
                    .into();
                let mut delay = Duration::ZERO;
                loop {
                    let manual = if check_automatically {
                        match receive.recv_timeout(delay) {
                            Ok(()) => true,
                            Err(mpsc::RecvTimeoutError::Timeout) => false,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    } else if receive.recv().is_ok() {
                        true
                    } else {
                        break;
                    };
                    if send.send((manual, check(&agent))).is_err() {
                        break;
                    }
                    delay = Duration::from_secs(5 * 60);
                }
            });
            Self {
                requests,
                results,
                checking: false,
                status: None,
                available: None,
                helper: None,
            }
        }

        pub fn request_check(&mut self) {
            self.checking = self.requests.send(()).is_ok();
            self.status = Some(if self.checking {
                "Checking for updates…"
            } else {
                "Update check failed"
            });
        }

        pub fn checking(&self) -> bool {
            self.checking
        }

        pub fn status(&self) -> Option<&str> {
            self.status
        }

        pub fn can_install(&self) -> bool {
            self.install_candidate().is_some()
        }

        fn install_candidate(&self) -> Option<&Available> {
            if cfg!(feature = "desktop-launcher") && self.status.is_none() {
                self.available.as_ref()
            } else {
                None
            }
        }

        pub fn poll(&mut self) {
            while let Ok((manual, result)) = self.results.try_recv() {
                if manual {
                    self.checking = false;
                    self.status = match &result {
                        Ok(None) => Some("No update available"),
                        Ok(Some(_)) => None,
                        Err(_) => Some("Update check failed"),
                    };
                }
                match result {
                    Ok(release) => {
                        if !manual && !self.checking && release.is_some() {
                            self.status = None;
                        }
                        self.available = release;
                    }
                    Err(error) => log::debug!("Update check failed: {error}"),
                }
            }
            if let Some(helper) = &mut self.helper
                && !matches!(helper.try_wait(), Ok(None))
            {
                self.helper = None;
            }
        }

        pub fn tag(&self) -> Option<&str> {
            self.available.as_ref().map(|release| release.tag.as_str())
        }

        pub fn busy(&self) -> bool {
            self.helper.is_some()
        }

        pub fn install(&mut self) {
            if !self.busy()
                && let Some(release) = self.install_candidate()
            {
                match launch(release) {
                    Ok(helper) => self.helper = Some(helper),
                    Err(error) => {
                        log::warn!("Cannot start the updater: {error}");
                        let message: Vec<_> = format!("Cannot start the updater: {error}")
                            .encode_utf16()
                            .chain([0])
                            .collect();
                        thread::spawn(move || unsafe {
                            use windows_sys::Win32::UI::WindowsAndMessaging::{
                                MB_ICONERROR, MessageBoxW,
                            };
                            MessageBoxW(
                                std::ptr::null_mut(),
                                message.as_ptr(),
                                windows_sys::w!("Price Oxide Update"),
                                MB_ICONERROR,
                            );
                        });
                    }
                }
            }
        }
    }

    #[test]
    fn manual_check_reports_results_and_allows_retry() {
        let (requests, receive) = mpsc::channel();
        let (send, results) = mpsc::channel();
        let mut updates = Updates {
            requests,
            results,
            checking: false,
            status: None,
            available: None,
            helper: None,
        };
        updates.request_check();
        assert_eq!(receive.try_recv(), Ok(()));
        send.send((false, Ok(None))).unwrap();
        updates.poll();
        assert!(updates.checking());

        send.send((true, Err("offline".into()))).unwrap();
        updates.poll();
        assert!(!updates.checking());
        assert_eq!(updates.status(), Some("Update check failed"));

        updates.request_check();
        assert_eq!(receive.try_recv(), Ok(()));
        send.send((true, Ok(None))).unwrap();
        updates.poll();
        assert!(!updates.checking());
        assert_eq!(updates.status(), Some("No update available"));
        assert!(!updates.can_install());

        updates.request_check();
        send.send((
            true,
            Ok(Some(Available {
                tag: "v2.0.0".into(),
                url: String::new(),
                sha256: String::new(),
                size: 1,
            })),
        ))
        .unwrap();
        updates.poll();
        assert_eq!(updates.tag(), Some("v2.0.0"));
        assert_eq!(updates.can_install(), cfg!(feature = "desktop-launcher"));
    }

    fn check(agent: &ureq::Agent) -> Result<Option<Available>> {
        let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
        let release = agent
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .call()?
            .body_mut()
            .with_config()
            .limit(1024 * 1024)
            .read_json()?;
        Ok(available(release, env!("CARGO_PKG_VERSION")))
    }

    fn launch(release: &Available) -> Result<Child> {
        use std::path::PathBuf;
        let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or("SystemRoot is not set")?)
            .join("System32");
        let app = std::env::current_exe()?;
        let lock = crate::settings::directory()
            .ok_or("LOCALAPPDATA is not set")?
            .join("update.lock");
        Ok(
            Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"))
                .current_dir(&system)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    include_str!("update.ps1"),
                ])
                .env("PRICE_OXIDE_UPDATE_EXE", app)
                .env("PRICE_OXIDE_UPDATE_LOCK", lock)
                .env("PRICE_OXIDE_UPDATE_URL", &release.url)
                .env("PRICE_OXIDE_UPDATE_SHA256", &release.sha256)
                .env("PRICE_OXIDE_UPDATE_SIZE", release.size.to_string())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()?,
        )
    }
}

#[cfg(windows)]
pub use desktop::Updates;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release() -> serde_json::Value {
        json!({"tag_name":"v1.0.10", "draft":false, "prerelease":false, "assets":[{
            "name": EXE, "state":"uploaded", "size": 60_000_000, "digest":format!("sha256:{}", "a".repeat(64)),
            "browser_download_url":format!("https://github.com/{REPO}/releases/download/v1.0.10/{EXE}")
        }]})
    }

    #[test]
    fn offers_only_newer_stable_releases_with_a_verified_asset_location() {
        let find = |data, current| available(serde_json::from_value(data).unwrap(), current);
        let found = find(release(), "1.0.9").unwrap();
        assert_eq!(found.tag, "v1.0.10");
        assert!(found.url.ends_with(EXE));
        assert_eq!(found.sha256, "a".repeat(64));
        assert_eq!(found.size, 60_000_000);
        assert!(find(release(), "1.0.10").is_none());
        assert!(find(release(), "1.1.0").is_none());
        let mut candidate = release();
        candidate["prerelease"] = json!(true);
        assert!(find(candidate, "1.0.9").is_none());
        let mut candidate = release();
        candidate["assets"][0]["digest"] = json!(null);
        assert!(find(candidate, "1.0.9").is_none());
        let mut candidate = release();
        candidate["assets"][0]["browser_download_url"] =
            json!("https://example.com/price-oxide.exe");
        assert!(find(candidate, "1.0.9").is_none());
    }
}
