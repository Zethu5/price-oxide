#![cfg_attr(
    all(windows, feature = "desktop-launcher"),
    windows_subsystem = "windows"
)]

mod anchor;
mod logging;
mod market;
#[cfg(windows)]
mod ocr;
mod profiles;
#[cfg(windows)]
mod remnant;
mod ritual;
#[cfg(windows)]
mod rumours;
mod settings;
#[cfg(any(windows, test))]
mod stash;
mod trade;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod windows;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[cfg(any(windows, test))]
fn log_session(mut args: impl Iterator<Item = impl AsRef<std::ffi::OsStr>>) -> logging::Session {
    use logging::Session;
    let Some(flag) = args.next() else {
        return Session::Start;
    };
    match (flag.as_ref().to_str(), args.next(), args.next()) {
        (Some("--settings"), None, None) => Session::Start,
        (Some("--overlay"), None, None) if cfg!(feature = "desktop-launcher") => Session::Join,
        (Some("--league"), Some(league), None)
            if league.as_ref().to_str().is_some_and(valid_league) =>
        {
            Session::Start
        }
        _ => Session::None,
    }
}

fn valid_league(league: &str) -> bool {
    !league.starts_with('-') && !league.trim().is_empty()
}

fn main() {
    #[cfg(windows)]
    let launch = log_session(std::env::args_os().skip(1));
    #[cfg(windows)]
    let session = match launch {
        logging::Session::Start if windows::overlay_running() => logging::Session::Join,
        session => session,
    };
    #[cfg(not(windows))]
    let session = logging::Session::None;
    let log_shutdown = logging::init(session);
    log::info!("Price Oxide {} started.", env!("CARGO_PKG_VERSION"));
    if let Err(error) = run() {
        #[cfg(windows)]
        if launch == logging::Session::Join {
            windows::acknowledge_overlay_start();
        }
        log::error!(
            "Price Oxide stopped after an error. Check the error message in the console or dialog."
        );
        if let Some(code) = error
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::raw_os_error)
        {
            log::error!("Startup failure: OS error {code}.");
        }
        drop(log_shutdown);
        eprintln!("Error: {error}");
        #[cfg(all(windows, feature = "desktop-launcher"))]
        windows::show_startup_error(&error, launch == logging::Session::Join);
        std::process::exit(1);
    }
    log::info!("Price Oxide exited.");
}

#[test]
fn only_app_launches_participate_in_the_log_session() {
    use logging::Session;
    assert_eq!(log_session(std::iter::empty::<&str>()), Session::Start);
    assert_eq!(log_session(["--settings"].into_iter()), Session::Start);
    #[cfg(feature = "desktop-launcher")]
    assert_eq!(log_session(["--overlay"].into_iter()), Session::Join);
    assert_eq!(
        log_session(["--league", "Standard"].into_iter()),
        Session::Start
    );
    for args in [
        &["--settings", "--help"][..],
        &["--settings", "--invalid"],
        &["--league"],
        &["--league", " "],
        &["--league", "--help"],
        &["--league", "Standard", "--prices"],
        &[
            "--league",
            "Standard",
            "--trade-query",
            "examples/waystone.json",
        ],
    ] {
        assert_eq!(log_session(args.iter()), Session::None);
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    let (mut league, mut prices_only, mut profile, mut online_stashes) = (None, false, None, false);
    let desktop_launch = cfg!(all(windows, feature = "desktop-launcher")) && args.peek().is_none();
    let mut settings_ui = desktop_launch;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--league" if league.is_none() => {
                league = Some(
                    args.next()
                        .filter(|s| valid_league(s))
                        .ok_or("Supply a league name after --league")?,
                )
            }
            "--prices" => prices_only = true,
            "--settings" => settings_ui = true,
            #[cfg(all(windows, feature = "desktop-launcher"))]
            "--overlay" if std::env::args_os().len() == 2 => {}
            "--trade-query" | "--trade-price" if profile.is_none() => {
                let file = args
                    .next()
                    .filter(|s| !s.starts_with('-') && !s.trim().is_empty())
                    .ok_or("Supply a profile JSON path")?;
                profile = Some((file, arg == "--trade-price"));
            }
            "--include-online" => online_stashes = true,
            "--help" | "-h" => {
                println!(
                    "Usage: price-oxide [--league NAME] [--settings | --prices | --trade-query FILE | --trade-price FILE]\n  --prices          Check the market feed\n  --trade-query     Print the query for a profile without sending it\n  --trade-price     Get one trade estimate for a profile\n  --include-online  Include online premium-stash offers in the trade query"
                );
                return Ok(());
            }
            _ => return Err(format!("Unknown argument: {arg}. Use --help.").into()),
        }
    }
    if (prices_only && profile.is_some())
        || (online_stashes && profile.is_none())
        || (settings_ui && (prices_only || profile.is_some() || league.is_some()))
    {
        return Err(
            "Select one price mode. Use --include-online only with a trade profile.".into(),
        );
    }
    let adjacent = std::env::current_exe()?.with_file_name("assets");
    let assets = if adjacent.is_dir() {
        adjacent
    } else {
        "assets".into()
    };
    if settings_ui {
        #[cfg(windows)]
        {
            let instance = windows::claim_instance(tray::SETTINGS_LOCK)?;
            if instance.is_none() {
                tray::focus_settings_when_ready();
            }
            if desktop_launch && let Err(error) = windows::start_overlay() {
                log::error!("Cannot start the overlay: {error}");
            }
            let Some(_instance) = instance else {
                return Ok(());
            };
            let _owner = tray::InstanceOwner::register(tray::SETTINGS_LOCK)?;
            log::info!("Opening the settings window.");
            return ui::run(assets);
        }
        #[cfg(not(windows))]
        return Err("The settings window requires Windows.".into());
    }
    #[cfg(windows)]
    let _overlay = if profile.is_none() && !prices_only {
        let Some(instance) = windows::claim_instance(windows::OVERLAY_LOCK)? else {
            log::info!("The overlay is already running.");
            return Ok(());
        };
        #[cfg(feature = "desktop-launcher")]
        if std::env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "--overlay")
        {
            windows::acknowledge_overlay_start();
        }
        Some(instance)
    } else {
        None
    };
    let settings = settings::Settings::read()?;
    let market_league = league.as_deref().or(settings.league.as_deref());
    if let Some((file, live)) = profile {
        log::info!("Processing a trade profile (live lookup: {live}).");
        let profile = profiles::Profile::read(std::path::Path::new(&file))
            .map_err(|error| format!("Cannot read {file}: {error}"))?;
        let query = profile.query(&assets, online_stashes)?;
        if live {
            let book = market::Prices::load(market_league)?;
            let answer = trade::price(&query, &book)?;
            let name = profile.name.as_deref().unwrap_or(&file);
            match answer.divine {
                Some(value) => println!(
                    "{name} ({}): {} ({} matching listings)",
                    book.league,
                    book.label(value, &settings.price_unit),
                    answer.total
                ),
                None => println!(
                    "{name} ({}): No priced listings ({} matches)",
                    book.league, answer.total
                ),
            }
            if answer.unpriced > 0 {
                eprintln!("{} listings had no usable currency rate.", answer.unpriced);
            }
        } else {
            println!("{}", serde_json::to_string_pretty(&query)?);
        }
        return Ok(());
    }
    if prices_only {
        log::info!("Checking the market feed.");
        let book = market::Prices::load(market_league)?;
        println!("{}: {} prices loaded", book.league, book.by_name.len());
        for name in ["An Audience with the King", "Divine Orb", "Exalted Orb"] {
            if let Some(&value) = book.by_name.get(name) {
                println!("{name}: {}", book.label(value, &settings.price_unit));
            }
        }
        return Ok(());
    }
    #[cfg(windows)]
    {
        log::info!("Loading overlay readers.");
        let reader = ritual::Reader::load(&assets).map_err(|error| {
            log::error!("Cannot load the Ritual reader assets.");
            format!("Cannot load {}: {error}", assets.display())
        })?;
        let stash = stash::Reader::load(&assets.join("ui")).map_err(|error| {
            log::error!("Cannot load the Stash reader assets.");
            format!("Cannot load stash templates: {error}")
        })?;
        let remnant = remnant::Reader::load(&assets.join("ui"))
            .map_err(|error| {
                log::warn!("Expedition reader unavailable. Check the Windows English (United States) OCR language pack and reader assets.");
                eprintln!("Expedition prices unavailable. Check that Windows English (United States) text recognition is installed: {error}");
            })
            .ok();
        let rumours = rumours::Reader::load(&assets.join("ui"))
            .map_err(|error| {
                log::warn!("Island Rumours reader unavailable. Check the reader assets and Windows OCR language pack.");
                eprintln!("Island Rumours unavailable: {error}");
            })
            .ok();
        let tooltip = profiles::TooltipReader::load(&assets)
            .map_err(|error| {
                log::warn!("Tooltip lookup reader unavailable. Check the reader assets and Windows OCR language pack.");
                eprintln!("Tooltip price lookup unavailable: {error}");
            })
            .ok();
        windows::run(
            reader,
            stash,
            remnant,
            rumours,
            tooltip,
            settings,
            league.as_deref(),
        )
    }
    #[cfg(not(windows))]
    Err("The overlay requires Windows. Use --prices to check the price feed.".into())
}
