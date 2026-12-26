use crate::{
    Result, essence,
    market::{Prices, REFRESH_INTERVAL},
    ocr::Ocr,
    profiles::TooltipReader,
    remnant,
    ritual::{PricePosition, PricePosition::*, Reader, Rect},
    rumours, sekhemas,
    settings::{self, Settings},
    stash, trade, tray,
};
use image::{RgbImage, imageops};
use std::{
    cell::{Cell, RefCell},
    fs::{self, OpenOptions},
    io::{self, Read, Seek, Write},
    mem::size_of,
    os::windows::io::AsRawHandle,
    ptr::{null, null_mut},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{
        HiDpi::*,
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

thread_local! {
    static LABELS: RefCell<Vec<Label>> = const { RefCell::new(Vec::new()) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static RESTORE_TRAY: Cell<bool> = const { Cell::new(false) };
    static HANDLING_TRAY: Cell<bool> = const { Cell::new(false) };
}

struct Label {
    x: i32,
    y: i32,
    position: PricePosition,
    text: Vec<u16>,
    item_width: Option<i32>,
    color: COLORREF,
    badge: Option<Badge>,
    inventory_log: Option<String>,
}

enum Badge {
    Runeshape(RuneshapeBadge),
    Essence { width: i32 },
}

struct RuneshapeBadge {
    row: RECT,
    scale: f32,
    best: bool,
    estimate: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PricePanel {
    Ritual,
    UniqueVendor,
    Corpse,
    WarSpoils,
    Stash,
    Gems,
    Expedition,
    Inventory,
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    u32::from_le_bytes([r, g, b, 0])
}

const OVERLAY_WINDOW: windows_sys::core::PCWSTR = windows_sys::w!("Poe2PriceOxideOverlay");
pub const OVERLAY_LOCK: &str = "overlay.lock";
const OVERLAY_START_LOCK: &str = "overlay-start.lock";
const RELOAD_SETTINGS: u32 = WM_APP + 2;
const RATE_TEXT_LIMIT: usize = 32768;

fn overlay_window() -> HWND {
    unsafe { FindWindowW(OVERLAY_WINDOW, null()) }
}

pub fn overlay_running() -> bool {
    !overlay_window().is_null()
}

unsafe extern "system" fn settings_title_bar(
    hwnd: HWND,
    message: u32,
    hit: WPARAM,
    param: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    let mouse_menu = message == WM_SYSCOMMAND && hit & 0xfff0 == SC_MOUSEMENU as WPARAM;
    if (mouse_menu
        || matches!(
            message,
            WM_NCLBUTTONDBLCLK | WM_NCRBUTTONUP | WM_CONTEXTMENU
        ))
        && unsafe { DefSubclassProc(hwnd, WM_NCHITTEST, 0, param) } == HTSYSMENU as LRESULT
    {
        return 0;
    }
    unsafe {
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(settings_title_bar), id);
        }
        DefSubclassProc(hwnd, message, hit, param)
    }
}

pub(crate) fn configure_settings_window() {
    let Some(hwnd) = tray::settings_window() else {
        log::warn!("Cannot find the Settings window.");
        return;
    };
    if unsafe { SetWindowSubclass(hwnd, Some(settings_title_bar), 0, 0) } == 0 {
        log::warn!("Cannot disable the Settings title-bar icon menu.");
    }
    let mut frame = RECT::default();
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetWindowRect(hwnd, &mut frame) == 0
            || GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ) == 0
        {
            log::warn!("Cannot read the Settings frame or monitor work area.");
            return;
        }
        if let Some([x, y, width, height]) = fit_window_frame(frame, monitor.rcWork)
            && SetWindowPos(
                hwnd,
                null_mut(),
                x,
                y,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ) == 0
        {
            log::warn!("Cannot fit the Settings window to the display.");
        }
    }
}

fn fit_window_frame(frame: RECT, work: RECT) -> Option<[i32; 4]> {
    let width = (frame.right - frame.left).min(work.right - work.left);
    let height = (frame.bottom - frame.top).min(work.bottom - work.top);
    let x = frame.left.clamp(work.left, work.right - width);
    let y = frame.top.clamp(work.top, work.bottom - height);
    (x != frame.left || y != frame.top || x + width != frame.right || y + height != frame.bottom)
        .then_some([x, y, width, height])
}

#[test]
fn settings_frame_fits_the_work_area_at_125_percent() {
    // 900 × 936 at 125%, with 16 × 40 pixels of window chrome.
    let frame = RECT {
        left: 100,
        top: 100,
        right: 1241,
        bottom: 1310,
    };
    let work = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1032,
    };
    assert_eq!(fit_window_frame(frame, work), Some([100, 0, 1141, 1032]));
    assert_eq!(
        fit_window_frame(
            frame,
            RECT {
                bottom: 1392,
                ..work
            }
        ),
        None
    );
}

pub fn claim_instance(name: &str) -> Result<Option<fs::File>> {
    let directory = settings::directory().ok_or("LOCALAPPDATA is not set")?;
    fs::create_dir_all(&directory)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(directory.join(name))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn process_start_time(process: HANDLE) -> io::Result<u64> {
    let mut times = [FILETIME::default(); 4];
    let [start, exit, kernel, user] = &mut times;
    if unsafe { GetProcessTimes(process, start, exit, kernel, user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime))
}

fn pending_overlay(record: &[u8]) -> bool {
    let Some((pid, started)) = std::str::from_utf8(record)
        .ok()
        .and_then(|s| s.split_once(' '))
    else {
        return false;
    };
    let (Ok(pid), Ok(started)) = (pid.parse::<u32>(), started.parse::<u64>()) else {
        return false;
    };
    let process = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    };
    if process.is_null() {
        return false;
    }
    let pending = process_start_time(process).ok() == Some(started)
        && unsafe { WaitForSingleObject(process, 0) } == WAIT_TIMEOUT;
    unsafe { CloseHandle(process) };
    pending
}

#[test]
fn startup_record_requires_the_same_live_process() {
    let pid = std::process::id();
    let started = process_start_time(unsafe { GetCurrentProcess() }).unwrap();
    assert!(pending_overlay(format!("{pid} {started}").as_bytes()));
    assert!(!pending_overlay(format!("{pid} 0").as_bytes()));
    assert!(!pending_overlay(b"invalid"));
}

pub fn start_overlay() -> Result<()> {
    let Some(mut startup) = claim_instance(OVERLAY_START_LOCK)? else {
        return Ok(());
    };
    let mut record = [0; 64];
    let len = startup.read(&mut record)?;
    if overlay_running()
        || pending_overlay(&record[..len])
        || claim_instance(OVERLAY_LOCK)?.is_none()
    {
        return Ok(());
    }
    let child = std::process::Command::new(std::env::current_exe()?)
        .arg("--overlay")
        .spawn()?;
    log::info!("Started the overlay process ({}).", child.id());
    // Preserve the reservation after the launcher exits. The start time detects PID reuse.
    let started = process_start_time(child.as_raw_handle())?;
    startup.set_len(0)?;
    startup.rewind()?;
    write!(startup, "{} {started}", child.id())?;
    Ok(())
}

pub fn acknowledge_overlay_start() {
    fn clear() -> Result<()> {
        let directory = settings::directory().ok_or("LOCALAPPDATA is not set")?;
        let mut startup = match OpenOptions::new()
            .read(true)
            .write(true)
            .open(directory.join(OVERLAY_START_LOCK))
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        // Wait for the launcher to publish this child's identity before checking it.
        startup.lock()?;
        let started = process_start_time(unsafe { GetCurrentProcess() })?;
        let identity = format!("{} {started}", std::process::id());
        let mut record = [0; 64];
        let len = startup.read(&mut record)?;
        if &record[..len] == identity.as_bytes() {
            startup.set_len(0)?;
        }
        Ok(())
    }

    if let Err(error) = clear() {
        log::warn!("Cannot clear the overlay startup reservation: {error}");
    }
}

#[cfg(feature = "desktop-launcher")]
const OVERLAY_ERROR_DIALOG: &str = "overlay-error";
#[cfg(feature = "desktop-launcher")]
const OVERLAY_READY: &str = "overlay-ready";

#[cfg(feature = "desktop-launcher")]
pub fn show_startup_error(error: &dyn std::fmt::Display, overlay_child: bool) {
    let dialog = unsafe {
        SetLastError(ERROR_SUCCESS);
        CreateMutexW(
            null(),
            0,
            windows_sys::w!("Local\\Poe2PriceOxideStartupError"),
        )
    };
    let already_open = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if dialog.is_null() {
        return;
    }
    if !already_open {
        let _owner = if overlay_child {
            tray::InstanceOwner::register(OVERLAY_ERROR_DIALOG).ok()
        } else {
            None
        };
        if !overlay_child || tray::InstanceOwner::pid(OVERLAY_READY).is_none() {
            let message: Vec<_> = error.to_string().encode_utf16().chain([0]).collect();
            unsafe {
                MessageBoxW(
                    null_mut(),
                    message.as_ptr(),
                    windows_sys::w!("Price Oxide"),
                    MB_ICONERROR,
                );
            }
        }
    }
    unsafe { CloseHandle(dialog) };
}

#[cfg(feature = "desktop-launcher")]
fn close_overlay_error_dialog(owner: u32) -> bool {
    let mut dialog = null_mut();
    loop {
        dialog = unsafe {
            FindWindowExW(
                null_mut(),
                dialog,
                windows_sys::w!("#32770"),
                windows_sys::w!("Price Oxide"),
            )
        };
        if dialog.is_null() {
            return false;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(dialog, &mut pid) };
        if pid == owner {
            return unsafe { PostMessageW(dialog, WM_CLOSE, 0, 0) } != 0;
        }
    }
}

#[cfg(feature = "desktop-launcher")]
fn dismiss_overlay_startup_error() {
    let Some(owner) = tray::InstanceOwner::pid(OVERLAY_ERROR_DIALOG) else {
        return;
    };
    if !close_overlay_error_dialog(owner) {
        thread::spawn(move || {
            while tray::InstanceOwner::pid(OVERLAY_ERROR_DIALOG) == Some(owner)
                && !close_overlay_error_dialog(owner)
            {
                thread::sleep(Duration::from_millis(50));
            }
        });
    }
}

pub struct OverlayRates {
    pub book: Option<Prices>,
    pub league_override: Option<String>,
}

// The captionless window shares the active rates without a request to the overlay thread.
fn publish_currency(
    hwnd: HWND,
    league: Option<&str>,
    book: Option<&Prices>,
    league_override: Option<&str>,
) -> Result<()> {
    let text = serde_json::to_string(&(league, book, league_override))?;
    let text: Vec<_> = text.encode_utf16().chain([0]).collect();
    if text.len() > RATE_TEXT_LIMIT {
        return Err("Overlay rate snapshot is too large".into());
    }
    if unsafe { SetWindowTextW(hwnd, text.as_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

pub fn active_currency(league: Option<&str>) -> Option<Result<Option<OverlayRates>>> {
    let hwnd = overlay_window();
    if hwnd.is_null() {
        return None;
    }
    Some(read_currency(hwnd, league))
}

fn read_currency(hwnd: HWND, league: Option<&str>) -> Result<Option<OverlayRates>> {
    let mut text = vec![0; RATE_TEXT_LIMIT];
    let len = unsafe { GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32) } as usize;
    if len == 0 {
        return Ok(None);
    }
    let (saved, book, league_override): (Option<String>, Option<Prices>, Option<String>) =
        serde_json::from_str(&String::from_utf16(&text[..len])?)?;
    Ok((saved.as_deref() == league).then_some(OverlayRates {
        book,
        league_override,
    }))
}

#[cfg(test)]
#[test]
fn settings_reads_the_active_snapshot_when_a_rate_disappears_and_returns() {
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            windows_sys::w!("STATIC"),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    assert!(!hwnd.is_null());
    let settings = Settings {
        price_floor: Some(10.),
        floor_divine: 0.25,
        ..Settings::default()
    };
    for (rate, label, floor) in [
        (40., "20 ex", 0.25),
        (0., "0.5 div", 0.25),
        (20., "10 ex", 0.5),
    ] {
        let active: Prices = serde_json::from_value(serde_json::json!({
            "league": "Standard", "ex_per_div": rate, "currency": {}
        }))
        .unwrap();
        publish_currency(hwnd, Some("Standard"), Some(&active), None).unwrap();
        let displayed = read_currency(hwnd, Some("Standard"))
            .unwrap()
            .unwrap()
            .book
            .unwrap();
        assert!(read_currency(hwnd, Some("Hardcore")).unwrap().is_none());
        assert_eq!(
            displayed.divine_per_unit(&settings.price_unit),
            active.divine_per_unit(&settings.price_unit)
        );
        for book in [&active, &displayed] {
            assert_eq!(book.label(0.5), label);
            assert_eq!(book.floor_divine(&settings), floor);
        }
    }
    let active: Prices =
        serde_json::from_str(r#"{"league":"Standard","ex_per_div":40,"currency":{}}"#).unwrap();
    publish_currency(hwnd, Some("Hardcore"), Some(&active), Some("Standard")).unwrap();
    let overridden = read_currency(hwnd, Some("Hardcore")).unwrap().unwrap();
    assert_eq!(overridden.league_override.as_deref(), Some("Standard"));
    assert_eq!(overridden.book.unwrap().league, "Standard");
    publish_currency(hwnd, Some("Hardcore"), None, Some("Standard")).unwrap();
    let pending = read_currency(hwnd, Some("Hardcore")).unwrap().unwrap();
    assert_eq!(pending.league_override.as_deref(), Some("Standard"));
    assert!(pending.book.is_none());
    unsafe { DestroyWindow(hwnd) };
}

pub fn request_settings_reload() -> Result<bool> {
    let hwnd = overlay_window();
    if hwnd.is_null() {
        return Ok(false);
    }
    if unsafe { PostMessageW(hwnd, RELOAD_SETTINGS, 0, 0) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(true)
}

pub fn run(
    reader: Reader,
    stash: stash::Reader,
    remnant: Option<remnant::Reader>,
    rumours: Option<rumours::Reader>,
    tooltip: Option<TooltipReader>,
    mut settings: Settings,
    league_override: Option<&str>,
) -> Result<()> {
    log::info!("Starting overlay window and hotkeys.");
    // Capture and overlay coordinates must both use physical pixels on every monitor.
    if unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let name = OVERLAY_WINDOW;
    let instance = unsafe { GetModuleHandleW(null()) };
    let class = WNDCLASSW {
        lpfnWndProc: Some(paint),
        hInstance: instance,
        lpszClassName: name,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            name,
            windows_sys::w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    };
    if hwnd.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    if let Err(error) = publish_currency(hwnd, settings.league.as_deref(), None, league_override) {
        log::warn!("Cannot publish the initial overlay league.");
        eprintln!("Cannot share the overlay league: {error}");
    }
    if unsafe { SetLayeredWindowAttributes(hwnd, 0, 0, LWA_COLORKEY) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    unsafe {
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    }
    if unsafe { RegisterHotKey(hwnd, 1, MOD_ALT | MOD_NOREPEAT, u32::from(b'F')) } == 0 {
        return Err(format!(
            "Cannot register Alt+F. Close the original app or any app that uses this key: {}",
            std::io::Error::last_os_error()
        )
        .into());
    }

    if tooltip.is_some() {
        if unsafe {
            RegisterHotKey(
                hwnd,
                3,
                MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                u32::from(VK_F10),
            )
        } == 0
        {
            log::warn!("Cannot register the tooltip lookup hotkey.");
            eprintln!("Cannot register Ctrl+Shift+F10. Tooltip price lookup is unavailable.");
        } else {
            println!("Ctrl+Shift+F10 prices the hovered waystone or tablet.");
        }
    }
    let mut lookup = Lookup::new();
    let mut request = None;
    let taskbar_created = unsafe { RegisterWindowMessageW(windows_sys::w!("TaskbarCreated")) };
    TASKBAR_CREATED.set(taskbar_created);
    let mut tray = tray::Tray::new(hwnd);
    if tray.add() {
        log::info!("Tray icon ready.");
        println!("Tray icon ready.");
    } else {
        log::warn!("Cannot add the tray icon.");
        eprintln!("Cannot add tray icon. Use Alt+F or Ctrl+C in the console.");
    }

    let mut prices = None;
    let (refresh, refresh_requested) = mpsc::sync_channel(1);
    let (update, refreshed) = mpsc::channel();
    let price_league = Arc::new(Mutex::new(
        league_override
            .or(settings.league.as_deref())
            .map(str::to_owned),
    ));
    let target_league = price_league.clone();
    thread::spawn(move || {
        let cache = settings::directory().map(|root| root.join("market-cache.json"));
        let mut delay = Duration::ZERO;
        if let Some(path) = &cache {
            let league = target_league.lock().unwrap().clone();
            match Prices::read_cache(path, league.as_deref(), SystemTime::now()) {
                Ok(Some((book, remaining))) => {
                    log::info!("Using cached market prices for {}.", book.league);
                    if update.send((league, book)).is_err() {
                        return;
                    }
                    delay = remaining;
                }
                Ok(None) => {}
                Err(error) => log::warn!("Cannot read the market price cache: {error}"),
            }
        }
        while !matches!(
            refresh_requested.recv_timeout(delay),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ) {
            let league = target_league.lock().unwrap().clone();
            delay = match Prices::load(league.as_deref()) {
                Ok(book) => {
                    if let Some(path) = &cache
                        && let Err(error) =
                            book.save_cache(path, league.as_deref(), SystemTime::now())
                    {
                        log::warn!("Cannot save the market price cache: {error}");
                    }
                    let target = target_league.lock().unwrap();
                    if *target == league && update.send((league, book)).is_err() {
                        break;
                    }
                    REFRESH_INTERVAL
                }
                Err(error) => {
                    log::warn!(
                        "Market refresh failed. Retrying in 60 seconds with existing prices unchanged."
                    );
                    eprintln!("{error}. Retrying in 60 seconds. Existing prices remain available.");
                    Duration::from_secs(60)
                }
            };
        }
    });

    let (send, receive) = mpsc::channel();
    let mut community = None;
    let mut ratings = rumours::Ratings::with_personal(None, &settings.rumour_ratings);
    let mut rumour_sender = Some(send);
    println!("Loading prices. Alt+F toggles the overlay. Ctrl+C exits.");
    let mut enabled = settings.auto_scan;
    let cache_ocr = Ocr::english()
        .inspect_err(|error| log::warn!("Sekhemas cache hints need Windows English OCR: {error}"))
        .ok();
    let mut active_panel = None;
    #[cfg(feature = "desktop-launcher")]
    let _ready = tray::InstanceOwner::register(OVERLAY_READY).ok();
    #[cfg(feature = "desktop-launcher")]
    dismiss_overlay_startup_error();
    log::info!("Overlay ready (automatic scanning: {enabled}).");
    let mut updates = crate::update::Updates::start();
    let mut last = std::time::Instant::now();
    loop {
        if settings.rumours
            && rumours.is_some()
            && let Some(send) = rumour_sender.take()
        {
            thread::spawn(move || match rumours::Ratings::community() {
                Ok(ratings) => {
                    let _ = send.send(ratings);
                }
                Err(error) => {
                    log::warn!("Cannot load community Island Rumour ratings.");
                    eprintln!("Cannot load Island Rumour ratings: {error}");
                }
            });
        }
        if let Ok(rows) = receive.try_recv() {
            community = Some(rows);
            ratings = rumours::Ratings::with_personal(community.as_ref(), &settings.rumour_ratings);
        }
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT
                    || (message.hwnd == hwnd && message.message == WM_CLOSE)
                {
                    return Ok(());
                }
                if message.message == WM_HOTKEY {
                    match message.wParam {
                        1 if enabled || foreground_game().is_some() => {
                            enabled = !enabled;
                            log::info!("Overlay scanning changed by hotkey (enabled: {enabled}).");
                            println!("Overlay {}.", if enabled { "on" } else { "off" });
                            last = std::time::Instant::now() - Duration::from_secs(1);
                        }
                        3 => {
                            request = foreground_game().zip(current_cursor());
                            log::debug!(
                                "Tooltip lookup hotkey (request queued: {}).",
                                request.is_some()
                            );
                        }
                        _ => {}
                    }
                } else if message.message == tray::MESSAGE {
                    let tag = updates.as_mut().and_then(|updates| {
                        updates.poll();
                        updates.tag().map(|tag| (tag, updates.busy()))
                    });
                    HANDLING_TRAY.set(true);
                    let action = tray.action(message.lParam, message.wParam, enabled, tag);
                    HANDLING_TRAY.set(false);
                    match action {
                        Some(tray::Action::Toggle) => {
                            enabled = !enabled;
                            log::info!(
                                "Overlay scanning changed from the tray (enabled: {enabled})."
                            );
                            last = std::time::Instant::now() - Duration::from_secs(1);
                        }
                        Some(tray::Action::Refresh) => {
                            log::info!("Market refresh requested from the tray.");
                            let _ = refresh.try_send(());
                        }
                        Some(tray::Action::Settings) => {
                            log::info!("Settings requested from the tray.");
                            if let Err(error) = tray::open_settings() {
                                log::warn!("Cannot open settings from the tray.");
                                eprintln!("Cannot open settings: {error}");
                            }
                        }
                        Some(tray::Action::Update) => {
                            if let Some(updates) = &mut updates {
                                updates.install();
                            }
                        }
                        Some(tray::Action::Exit) => {
                            log::info!("Overlay exit requested from the tray.");
                            if let Some(hwnd) = tray::settings_window()
                                && PostMessageW(hwnd, WM_CLOSE, 0, 0) == 0
                            {
                                log::warn!("Cannot request that the Settings window close.");
                            }
                            return Ok(());
                        }
                        None => {}
                    }
                } else if message.message == RELOAD_SETTINGS {
                    match Settings::read() {
                        Ok(next) => {
                            if next.league != settings.league {
                                if league_override.is_none() {
                                    let mut league = price_league.lock().unwrap();
                                    league.clone_from(&next.league);
                                    prices = None;
                                    let _ = refresh.try_send(());
                                }
                                if let Err(error) = publish_currency(
                                    hwnd,
                                    next.league.as_deref(),
                                    prices.as_ref(),
                                    league_override,
                                ) {
                                    log::warn!("Cannot publish the updated overlay rate snapshot.");
                                    eprintln!("Cannot update the overlay rate snapshot: {error}");
                                }
                            }
                            if next.auto_scan != settings.auto_scan {
                                enabled = next.auto_scan;
                            }
                            ratings = rumours::Ratings::with_personal(
                                community.as_ref(),
                                &next.rumour_ratings,
                            );
                            settings = next;
                            lookup.held = None;
                            request = None;
                            set_active_panel(&mut active_panel, None);
                            ShowWindow(hwnd, SW_HIDE);
                            last = Instant::now() - Duration::from_secs(1);
                            log::info!("Overlay settings reloaded.");
                            println!("Overlay settings reloaded.");
                        }
                        Err(error) => {
                            log::warn!(
                                "Cannot reload overlay settings. Keeping the previous settings."
                            );
                            eprintln!("Cannot reload overlay settings: {error}");
                        }
                    }
                } else {
                    DispatchMessageW(&message);
                }
            }
        }
        if RESTORE_TRAY.replace(false) && !tray.add() {
            log::warn!("Cannot restore the tray icon after a taskbar restart.");
        }
        while let Ok((league, book)) = refreshed.try_recv() {
            if league.as_deref() == league_override.or(settings.league.as_deref()) {
                if let Err(error) = publish_currency(
                    hwnd,
                    settings.league.as_deref(),
                    Some(&book),
                    league_override,
                ) {
                    log::warn!("Cannot publish the refreshed overlay rate snapshot.");
                    eprintln!("Cannot share the overlay rate snapshot: {error}");
                    let _ =
                        publish_currency(hwnd, settings.league.as_deref(), None, league_override);
                }
                println!(
                    "{}: {} prices loaded. Press Alt+F in Path of Exile 2.",
                    book.league,
                    book.by_name.len()
                );
                lookup.held = None;
                prices = Some(book);
                last = Instant::now() - Duration::from_secs(1);
            }
        }
        // Modifier keys can change the tooltip. Wait for the standard tooltip before capture.
        if request.is_some()
            && [VK_CONTROL, VK_SHIFT, VK_F10]
                .into_iter()
                .all(|key| unsafe { GetAsyncKeyState(i32::from(key)) >= 0 })
            && let Some((reader, (game, cursor))) = tooltip.as_ref().zip(request.take())
        {
            if same_point(cursor, current_cursor()) && foreground_game() == Some(game) {
                if let Err(error) = lookup.start(game, reader, prices.as_ref(), &settings) {
                    log::warn!(
                        "Cannot start tooltip pricing. Check market rates and the hovered item."
                    );
                    eprintln!("Cannot price tooltip: {error}");
                }
                last = Instant::now() - Duration::from_secs(1);
            } else {
                log::debug!("Tooltip lookup cancelled because the game or pointer moved.");
            }
        }
        lookup.poll();
        if lookup.visible() {
            if last.elapsed() >= Duration::from_millis(250) {
                last = Instant::now();
                set_active_panel(&mut active_panel, None);
                if !lookup.draw(hwnd) {
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                }
            }
        } else if let Some(game) = enabled.then(foreground_game).flatten() {
            if last.elapsed() >= Duration::from_millis(750) {
                last = std::time::Instant::now();
                let shown = scan(
                    hwnd,
                    game,
                    (&reader, &stash),
                    (remnant.as_ref(), cache_ocr.as_ref()),
                    rumours
                        .as_ref()
                        .zip(ratings.as_ref())
                        .filter(|_| settings.rumours),
                    prices.as_ref(),
                    &settings,
                );
                set_active_panel(&mut active_panel, shown);
                if shown.is_none() {
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                }
            }
        } else {
            set_active_panel(&mut active_panel, None);
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
        thread::sleep(Duration::from_millis(80));
    }
}

fn set_active_panel(current: &mut Option<&'static str>, next: Option<&'static str>) {
    if *current != next {
        match next {
            Some(panel) => log::info!("Showing {panel} overlay labels."),
            None => log::debug!("Scan overlay labels hidden."),
        }
        *current = next;
    }
}

fn foreground_game() -> Option<HWND> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut id = 0;
        GetWindowThreadProcessId(hwnd, &mut id);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return None;
        }
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&path[..len as usize]);
        path.rsplit('\\')
            .next()?
            .to_ascii_lowercase()
            .starts_with("pathofexile")
            .then_some(hwnd)
    }
}

fn capture_game(game: HWND) -> Option<(RgbImage, POINT)> {
    let mut rect = RECT::default();
    let mut origin = POINT::default();
    if unsafe { GetClientRect(game, &mut rect) == 0 || ClientToScreen(game, &mut origin) == 0 } {
        return None;
    }
    let (w, h) = (rect.right, rect.bottom);
    if !(320..=16_384).contains(&w) || !(480..=4096).contains(&h) {
        return None;
    }
    let shown = w.min((h as f64 * 2.4).round() as i32);
    origin.x += (w - shown) / 2;
    let frame = capture(origin, shown, h)?;
    (unsafe { GetForegroundWindow() } == game).then_some((frame, origin))
}

fn normalized_game(game: HWND) -> Option<(RgbImage, POINT, f64)> {
    let (frame, origin) = capture_game(game)?;
    let (w, h) = frame.dimensions();
    let scale = f64::from(h) / 1440.;
    let frame = if h == 1440 {
        frame
    } else {
        imageops::resize(
            &frame,
            (f64::from(w) / scale).round() as u32,
            1440,
            imageops::FilterType::Triangle,
        )
    };
    Some((frame, origin, scale))
}

struct HeldTooltip {
    game: HWND,
    cursor: POINT,
    origin: POINT,
    scale: f64,
    body: Rect,
    signature: [u8; 240],
    label: String,
}

struct Lookup {
    held: Option<HeldTooltip>,
    reply: Option<mpsc::Receiver<Result<String>>>,
    next: Instant,
}

impl Lookup {
    fn new() -> Self {
        Self {
            held: None,
            reply: None,
            next: Instant::now(),
        }
    }

    fn start(
        &mut self,
        game: HWND,
        reader: &TooltipReader,
        prices: Option<&Prices>,
        settings: &Settings,
    ) -> Result<()> {
        if self.reply.is_some() {
            return Err("Wait for the current lookup".into());
        }
        if let Some(wait) = self.next.checked_duration_since(Instant::now()) {
            return Err(format!("Try again in {} seconds", wait.as_secs() + 1).into());
        }
        let prices = prices
            .cloned()
            .ok_or("Wait for the poe.ninja currency rates")?;
        let cursor = current_cursor().ok_or("Cannot read mouse position")?;
        let (frame, origin, scale) = normalized_game(game).ok_or("No visible game frame")?;
        let (x, y) = (cursor.x - origin.x, cursor.y - origin.y);
        if x < 0 || y < 0 {
            return Err("Move the pointer to an item in the game".into());
        }
        let at = ((f64::from(x) / scale) as u32, (f64::from(y) / scale) as u32);
        if at.0 >= frame.width() || at.1 >= frame.height() {
            return Err("Move the pointer to an item in the game".into());
        }
        let (body, query) = reader
            .query(&frame, at, settings.trade_online)?
            .ok_or("No readable waystone or tablet tooltip")?;
        if !same_point(cursor, current_cursor()) || unsafe { GetForegroundWindow() } != game {
            return Err("Keep the pointer over the item while the tooltip is read".into());
        }
        let signature = tooltip_signature(&frame, body);
        self.held = Some(HeldTooltip {
            game,
            cursor,
            origin,
            scale,
            body,
            signature,
            label: "…".into(),
        });
        let (send, reply) = mpsc::channel();
        self.reply = Some(reply);
        thread::spawn(move || {
            let result = trade::price(&query, &prices).map(|quote| {
                quote.divine.map_or_else(
                    || "–".into(),
                    |divine| {
                        let price = prices.label(divine);
                        if quote.unpriced == 0 {
                            price
                        } else {
                            format!("~{price}")
                        }
                    },
                )
            });
            let _ = send.send(result);
        });
        Ok(())
    }

    fn poll(&mut self) {
        let Some(reply) = &self.reply else {
            return;
        };
        let result = match reply.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("Trade lookup stopped".into()),
        };
        self.reply = None;
        let (label, pause) = match result {
            Ok(label) => (label, 12),
            Err(error) => {
                log::warn!("Tooltip trade lookup failed. Applying a retry delay.");
                eprintln!("Cannot price tooltip: {error}");
                (
                    "!".into(),
                    if error.to_string().starts_with("Trade rate limit") {
                        3600
                    } else {
                        60
                    },
                )
            }
        };
        self.next = Instant::now() + Duration::from_secs(pause);
        if let Some(held) = &mut self.held {
            held.label = label;
        }
    }

    fn visible(&mut self) -> bool {
        if self.held.as_ref().is_some_and(|held| unsafe { GetForegroundWindow() } != held.game || !same_point(held.cursor, current_cursor())) {
            self.held = None;
        }
        self.held.is_some()
    }

    fn draw(&mut self, hwnd: HWND) -> bool {
        let Some(held) = &self.held else {
            return false;
        };
        let Some((frame, origin, scale)) = normalized_game(held.game) else {
            self.held = None;
            return false;
        };
        let r = held.body;
        if origin.x != held.origin.x
            || origin.y != held.origin.y
            || scale != held.scale
            || r.x + r.w > frame.width()
            || r.y + r.h > frame.height()
            || !same_signature(&held.signature, &tooltip_signature(&frame, r))
        {
            self.held = None;
            return false;
        }
        let px = |n| (f64::from(n) * scale).round() as i32;
        let right = origin.x + px(r.x + r.w - 48);
        let top = origin.y + px(r.y + 5);
        let screen = RECT {
            left: right - px(160),
            right,
            top,
            bottom: top + px(35),
        };
        render(
            hwnd,
            held.game,
            screen,
            vec![Label {
                x: px(160) - 3,
                y: px(35) - 3,
                position: BottomRight,
                text: held.label.encode_utf16().collect(),
                item_width: None,
                color: rgb(255, 230, 145),
                badge: None,
                inventory_log: None,
            }],
        )
    }
}

fn current_cursor() -> Option<POINT> {
    let mut point = POINT::default();
    (unsafe { GetCursorPos(&mut point) } != 0).then_some(point)
}

fn same_point(before: POINT, now: Option<POINT>) -> bool {
    now.is_some_and(|point| point.x == before.x && point.y == before.y)
}

fn tooltip_signature(frame: &RgbImage, r: Rect) -> [u8; 240] {
    std::array::from_fn(|i| {
        let x = r.x + r.w * (i % 24 * 2 + 1) as u32 / 48;
        let y = r.y + r.h.min(280) * (i / 24 * 2 + 1) as u32 / 20;
        *frame[(x, y)].0.iter().max().unwrap()
    })
}

fn same_signature(a: &[u8; 240], b: &[u8; 240]) -> bool {
    a.iter()
        .zip(b)
        .map(|(a, b)| u32::from(a.abs_diff(*b)))
        .sum::<u32>()
        <= 240 * 12
}

fn scan(
    hwnd: HWND,
    game: HWND,
    (reader, stash): (&Reader, &stash::Reader),
    (remnant, cache_ocr): (Option<&remnant::Reader>, Option<&Ocr>),
    rumours: Option<(&rumours::Reader, &rumours::Ratings)>,
    prices: Option<&Prices>,
    settings: &Settings,
) -> Option<&'static str> {
    let cursor = current_cursor();
    let (frame, origin, scale) = normalized_game(game)?;
    let cursor = cursor.filter(|&point| same_point(point, current_cursor()));
    let px = |n| (f64::from(n) * scale).round() as i32;
    let place = |bounds: crate::ritual::Rect| RECT {
        left: origin.x + px(bounds.x),
        top: origin.y + px(bounds.y),
        right: origin.x + px(bounds.x + bounds.w),
        bottom: origin.y + px(bounds.y + bounds.h),
    };
    if let Some(ocr) = cache_ocr
        && let Ok(Some(encounter)) = essence::scan(ocr, &frame, reader.essence_names())
    {
        let screen = place(Rect {
            x: 0,
            y: 0,
            w: frame.width(),
            h: frame.height(),
        });
        let labels = essence_labels(
            encounter,
            px,
            px(frame.width()),
            label_font_height(game),
            prices,
        );
        if render(hwnd, game, screen, labels) {
            return Some("Essence encounter");
        }
    }
    let grid_item = |rect, name, ambiguous: bool| {
        (
            rect,
            (!ambiguous).then_some(name),
            1,
            reader.price_position(name),
        )
    };
    let mut inventory = (settings.stash && prices.is_some())
        .then(|| {
            let grid = reader.locate_inventory(&frame)?;
            let items: Vec<_> = reader
                .scan(&frame, grid)
                .into_iter()
                .map(|m| grid_item(m.rect, m.name, m.ambiguous))
                .collect();
            (!items.is_empty()).then_some((grid.bounds(), items, PricePanel::Inventory))
        })
        .flatten();
    let rewards;
    let (mut bounds, matches, panel) =
        if let Some(grid) = settings.ritual.then(|| reader.locate(&frame)).flatten() {
            let mut items = reader.scan(&frame, grid);
            let mut matches = Vec::new();
            let pointer = cursor
                .filter(|point| point.x >= origin.x && point.y >= origin.y)
                .map(|point| Rect {
                    x: ((point.x - origin.x) as f64 / scale) as u32,
                    y: ((point.y - origin.y) as f64 / scale) as u32,
                    w: 1,
                    h: 1,
                });
            if let Some((pointer, ocr)) = pointer.zip(cache_ocr)
                && !items
                    .iter()
                    .any(|m| !m.ambiguous && m.rect.overlaps(pointer))
                && let Some((rect, name)) = reader.hovered_reward(&frame, grid, pointer, ocr)
            {
                items.retain(|m| !m.rect.overlaps(rect));
                matches.push(grid_item(rect, name, false));
            }
            matches.extend(
                items
                    .into_iter()
                    .map(|m| grid_item(m.rect, m.name, m.ambiguous)),
            );
            (grid.bounds(), matches, PricePanel::Ritual)
        } else if let Some((bounds, items)) = (settings.stash && prices.is_some())
            .then(|| reader.scan_corpse(&frame))
            .flatten()
            .filter(|(_, items)| !items.is_empty())
        {
            (
                bounds,
                items
                    .into_iter()
                    .map(|(rect, name)| {
                        (
                            rect,
                            name,
                            1,
                            name.map_or(BottomRight, |name| reader.price_position(name)),
                        )
                    })
                    .collect(),
                PricePanel::Corpse,
            )
        } else if let Some((reading, panel)) = (settings.stash && prices.is_some())
            .then(|| {
                stash
                    .scan_gems(&frame, reader)
                    .map(|reading| (reading, PricePanel::Gems))
                    .or_else(|| {
                        stash
                            .scan_tablets(&frame, reader)
                            .map(|reading| (reading, PricePanel::Stash))
                    })
                    .or_else(|| {
                        stash
                            .locate(&frame)?
                            .scan(&frame, reader)
                            .map(|reading| (reading, PricePanel::Stash))
                    })
            })
            .flatten()
        {
            (
                reading.bounds,
                reading
                    .items
                    .into_iter()
                    .map(|(rect, name)| grid_item(rect, name, false))
                    .collect(),
                panel,
            )
        } else if let Some(reading) = (settings.stash && prices.is_some())
            .then(|| {
                let (grid, panel) = reader
                    .locate_stash_grid(&frame)
                    .map(|grid| (grid, PricePanel::Stash))
                    .or_else(|| {
                        reader
                            .locate_war_spoils(&frame)
                            .map(|grid| (grid, PricePanel::WarSpoils))
                    })?;
                let items: Vec<_> = reader
                    .scan(&frame, grid)
                    .into_iter()
                    .map(|m| grid_item(m.rect, m.name, m.ambiguous))
                    .collect();
                (!items.is_empty()).then_some((grid.bounds(), items, panel))
            })
            .flatten()
        {
            reading
        } else if let Some((remnant, panel)) = remnant
            .filter(|_| settings.expedition)
            .and_then(|r| r.locate(&frame).map(|panel| (r, panel)))
        {
            rewards = remnant.scan(&frame, panel).ok()?;
            (
                panel.badge_bounds(frame.height()),
                rewards
                    .iter()
                    .map(|row| (row.rect, Some(row.name.as_str()), row.count, BottomRight))
                    .collect(),
                PricePanel::Expedition,
            )
        } else if let Some((reader, ratings, panel)) =
            rumours.and_then(|(r, ratings)| r.locate(&frame).map(|panel| (r, ratings, panel)))
        {
            let bounds = panel.bounds();
            let labels = reader
                .scan(&frame, &panel, ratings)
                .ok()?
                .into_iter()
                .map(|line| Label {
                    x: px(bounds.w) - 3,
                    y: px(line.bottom - bounds.y),
                    position: BottomRight,
                    text: line.text.encode_utf16().collect(),
                    item_width: None,
                    color: rgb(255, 255, 255),
                    badge: None,
                    inventory_log: None,
                })
                .collect();
            return render(hwnd, game, place(bounds), labels).then_some("Island Rumours");
        } else if let Some((bounds, items)) = (settings.stash && prices.is_some())
            .then(|| {
                let grid = reader.locate_unique_vendor(&frame)?;
                let items: Vec<_> = reader
                    .scan(&frame, grid)
                    .into_iter()
                    .map(|m| grid_item(m.rect, m.name, m.ambiguous))
                    .collect();
                (!items.is_empty()).then_some((grid.bounds(), items))
            })
            .flatten()
        {
            (bounds, items, PricePanel::UniqueVendor)
        } else if let Some(inventory) = inventory.take() {
            inventory
        } else {
            let hints = sekhemas::scan(cache_ocr?, &frame).ok()?;
            let width = px(frame.width());
            let height = label_font_height(game);
            let labels = hints
                .into_iter()
                .filter_map(|hint| {
                    let y = px(hint.above) - height - 4;
                    let margin = (hint.text.chars().count() as i32 * height / 3).min(width / 2);
                    (y >= 0).then(|| Label {
                        x: px(hint.x).clamp(margin, width - margin),
                        y,
                        position: Top,
                        text: hint.text.encode_utf16().collect(),
                        item_width: None,
                        color: rgb(240, 239, 235),
                        badge: None,
                        inventory_log: None,
                    })
                })
                .collect();
            let screen = place(Rect {
                x: 0,
                y: 0,
                w: frame.width(),
                h: frame.height(),
            });
            return render(hwnd, game, screen, labels).then_some("Sekhemas cache");
        };
    let prices = prices?;
    if unsafe { GetForegroundWindow() } != game {
        return None;
    }
    if let Some((bag, _, _)) = &inventory {
        let right = (bounds.x + bounds.w).max(bag.x + bag.w);
        let bottom = (bounds.y + bounds.h).max(bag.y + bag.h);
        bounds.x = bounds.x.min(bag.x);
        bounds.y = bounds.y.min(bag.y);
        bounds.w = right - bounds.x;
        bounds.h = bottom - bounds.y;
    }
    let mut labels = price_labels(matches, bounds, px, panel, prices, settings);
    if let Some((_, items, panel)) = inventory {
        labels.extend(price_labels(items, bounds, px, panel, prices, settings));
    }
    let name = match panel {
        PricePanel::Ritual => "Ritual",
        PricePanel::UniqueVendor => "Unique Vendor",
        PricePanel::Corpse => "Corpse",
        PricePanel::WarSpoils => "War Spoils",
        PricePanel::Stash => "Stash",
        PricePanel::Gems => "Gem Stash",
        PricePanel::Expedition => "Expedition",
        PricePanel::Inventory => "Inventory",
    };
    render(hwnd, game, place(bounds), labels).then_some(name)
}

fn essence_labels(
    encounter: essence::Encounter<'_>,
    px: impl Fn(u32) -> i32,
    screen_width: i32,
    font: i32,
    prices: Option<&Prices>,
) -> Vec<Label> {
    let rows: Vec<_> = encounter
        .rows
        .into_iter()
        .map(|(y, name)| (y, essence::price_text(prices, name)))
        .collect();
    let width =
        rows.iter().map(|(_, text)| text.len()).max().unwrap_or(0) as i32 * font * 2 / 3 + font;
    let gap = font;
    let right = px(encounter.right) + gap;
    let left = px(encounter.left) - gap - width;
    let x = if right + width + gap <= screen_width {
        right
    } else if left >= gap {
        left
    } else {
        // shortcut: Skip badges if neither side fits. Add another position when a capture shows this case.
        return Vec::new();
    };
    rows.into_iter()
        .map(|(y, text)| Label {
            x,
            y: px(y),
            position: Middle,
            color: if text == "No price" {
                rgb(176, 179, 186)
            } else {
                rgb(255, 220, 151)
            },
            text: text.encode_utf16().collect(),
            item_width: None,
            badge: Some(Badge::Essence { width }),
            inventory_log: None,
        })
        .collect()
}

#[cfg(test)]
#[test]
fn essence_labels_stay_next_to_the_tooltip() {
    let mut prices = Prices::default();
    prices
        .by_name
        .insert("Perfect Essence of Sorcery".into(), 1.25);
    let labels = |left, right| {
        essence_labels(
            essence::Encounter {
                left,
                right,
                rows: vec![
                    (280, "Perfect Essence of Sorcery"),
                    (320, "Greater Essence of Abrasion"),
                ],
            },
            |n| n as i32,
            1032,
            16,
            Some(&prices),
        )
    };
    let right = labels(275, 837);
    assert_eq!(
        right.iter().map(|row| (row.x, row.y)).collect::<Vec<_>>(),
        [(853, 280), (853, 320)]
    );
    assert_eq!(String::from_utf16_lossy(&right[0].text), "1.25 div");
    assert_eq!(String::from_utf16_lossy(&right[1].text), "No price");
    let left = labels(400, 990);
    let Some(Badge::Essence { width }) = left[0].badge else {
        panic!("Missing badge")
    };
    assert_eq!(left[0].x + width, 384);
    assert!(labels(20, 1000).is_empty());
}

fn price_labels(
    matches: Vec<(Rect, Option<&str>, u16, PricePosition)>,
    bounds: Rect,
    px: impl Fn(u32) -> i32,
    panel: PricePanel,
    book: &Prices,
    settings: &Settings,
) -> Vec<Label> {
    let floor = book.floor_divine(settings);
    let expedition = panel == PricePanel::Expedition;
    let priced: Vec<_> = matches
        .into_iter()
        .filter_map(|(rect, name, count, position)| {
            if expedition && let Some(candidates) = name.and_then(remnant::unique_candidates) {
                let price = candidates
                    .filter_map(|name| book.by_name.get(name).copied())
                    .max_by(f64::total_cmp);
                return Some((rect, name, price, true, position));
            }
            let reward = name
                .filter(|_| expedition)
                .and_then(remnant::reward_market_name);
            let price = name
                .and_then(|name| {
                    if expedition {
                        book.match_text(reward.unwrap_or(name))
                    } else {
                        book.by_name.get(name).copied()
                    }
                })
                .map(|value| value * f64::from(count));
            if expedition && price.map_or(reward.is_none(), |value| value < floor) {
                return None;
            }
            Some((rect, name, price, false, position))
        })
        .collect();
    let top = priced
        .iter()
        .filter(|(_, _, _, estimate, _)| !estimate)
        .filter_map(|(_, _, price, _, _)| price.filter(|value| *value >= floor))
        .max_by(f64::total_cmp);
    priced
        .into_iter()
        .map(|(rect, name, price, estimate, mut position)| {
            if expedition {
                let row = RECT {
                    left: px(rect.x - bounds.x),
                    right: px(rect.x + rect.w - bounds.x),
                    top: px(rect.y + rect.h - bounds.y) - px(rect.h),
                    bottom: px(rect.y + rect.h - bounds.y),
                };
                return Label {
                    x: row.right,
                    y: (row.top + row.bottom) / 2,
                    position: BottomRight,
                    text: match price {
                        Some(value) if estimate => {
                            format!("Up to {}", book.label(value))
                        }
                        Some(value) => book.label(value),
                        None if estimate => "No estimate".into(),
                        None => "No price".into(),
                    }
                    .encode_utf16()
                    .collect(),
                    color: 0,
                    item_width: None,
                    badge: Some(Badge::Runeshape(RuneshapeBadge {
                        row,
                        scale: px(100) as f32 / 100.,
                        best: !estimate && price.is_some() && price == top,
                        estimate,
                    })),
                    inventory_log: None,
                };
            }
            let color = match price {
                Some(value) if panel == PricePanel::Ritual && Some(value) == top => {
                    rgb(102, 255, 121)
                }
                Some(value) if value >= 1. => rgb(255, 162, 77),
                Some(value) if value >= 0.2 => rgb(255, 220, 100),
                Some(value) if value < 0.02 || value < floor => rgb(200, 200, 200),
                _ => rgb(255, 255, 255),
            };
            if panel == PricePanel::Gems && position == BottomRight {
                position = Top;
            }
            let center_x = px(rect.x + rect.w / 2 - bounds.x);
            let (x, y) = match position {
                Middle => (center_x, px(rect.y + rect.h / 2 - bounds.y)),
                Top => (center_x, px(rect.y - bounds.y) + 3),
                BottomRight => (
                    px(rect.x + rect.w - bounds.x) - 3,
                    px(rect.y + rect.h - bounds.y) - 3,
                ),
            };
            let text = match price {
                Some(value) if value < floor => "<".into(),
                Some(value) => book.label(value),
                None => "?".into(),
            };
            Label {
                x,
                y,
                position,
                text: text.encode_utf16().collect(),
                item_width: Some(match position {
                    Middle | Top => {
                        let left = px(rect.x - bounds.x);
                        let right = px(rect.x + rect.w - bounds.x);
                        2 * (center_x - left).min(right - center_x)
                    }
                    BottomRight => x - px(rect.x - bounds.x),
                }),
                color,
                badge: None,
                inventory_log: (panel == PricePanel::Inventory).then(|| {
                    let name = name.unwrap_or("ambiguous match");
                    format!(
                        "Inventory label at game frame ({}, {}): {name} -> {text} (league: {}).",
                        rect.x, rect.y, book.league
                    )
                }),
            }
        })
        .collect()
}

#[cfg(test)]
#[test]
fn overlay_prices_leave_item_counters_visible() {
    let reader = Reader::load().unwrap();
    let rect = Rect {
        x: 12,
        y: 20,
        w: 70,
        h: 70,
    };
    let candidates = [
        ("Uncut Support Gem (Level 5)", Middle, true),
        ("Uncut Skill Gem (Level 20)", Middle, false),
        ("Uncut Spirit Gem (Level 20)", Middle, false),
        ("Waystone (Tier 15)", Middle, false),
        ("Thaumaturgic Flux (Level 10)", Middle, false),
        ("The Grand Project", Top, false),
        ("Tabula Rasa", BottomRight, false),
        ("Quill Rain", BottomRight, false),
        ("Divine Orb", Middle, false),
        ("Exalted Orb", Middle, false),
        ("Greater Exalted Orb", Middle, false),
        ("Perfect Exalted Orb", Middle, false),
        ("Perfect Chaos Orb", Middle, true),
    ];
    let mut book = Prices::default();
    for (i, (name, position, _)) in candidates.into_iter().enumerate() {
        assert_eq!(reader.price_position(name), position, "{name}");
        book.by_name.insert(name.into(), (i + 2) as f64);
    }
    for panel in [PricePanel::Inventory, PricePanel::Stash, PricePanel::Ritual] {
        let labels = price_labels(
            candidates
                .iter()
                .map(|&(name, _, ambiguous)| {
                    (
                        rect,
                        (!ambiguous).then_some(name),
                        1,
                        reader.price_position(name),
                    )
                })
                .collect(),
            rect,
            |n| n as i32,
            panel,
            &book,
            &Settings {
                price_unit: "div".into(),
                ..Settings::default()
            },
        );
        assert_eq!(labels.len(), candidates.len());
        for (label, (name, position, ambiguous)) in labels.iter().zip(candidates) {
            let expected = match position {
                Middle => (35, 35, Middle),
                Top => (35, 3, Top),
                BottomRight => (67, 67, BottomRight),
            };
            assert_eq!((label.x, label.y, label.position), expected, "{name}");
            assert_eq!(
                label.item_width,
                Some(if position == BottomRight { 67 } else { 70 }),
                "{name}"
            );
            assert_eq!(
                String::from_utf16(&label.text).unwrap(),
                if ambiguous {
                    "?".into()
                } else {
                    book.label(book.by_name[name])
                },
                "{name}"
            );
        }
    }
}

#[cfg(test)]
#[test]
fn overlay_labels_apply_the_cutoff_in_the_selected_currency() {
    let mut book: Prices = serde_json::from_str(
        r#"{"league":"Hardcore","ex_per_div":40,"currency":{"Orb of Alchemy":0.125}}"#,
    )
    .unwrap();
    book.by_name.extend([
        ("Below".into(), 0.25),
        ("At".into(), 0.5),
        ("Above".into(), 0.75),
    ]);
    let prefs =
        Settings::parse(r#"{"league":"Hardcore","priceUnit":"Orb of Alchemy","priceFloor":4}"#)
            .unwrap();
    let rect = Rect {
        x: 0,
        y: 0,
        w: 80,
        h: 80,
    };
    let labels = |panel| {
        price_labels(
            vec![
                (rect, Some("Below"), 1, BottomRight),
                (rect, Some("At"), 1, BottomRight),
                (rect, Some("Above"), 1, BottomRight),
                (rect, None, 1, BottomRight),
            ],
            rect,
            |n| n as i32,
            panel,
            &book,
            &prefs,
        )
        .into_iter()
        .enumerate()
        .map(|(index, label)| {
            if panel == PricePanel::Inventory {
                let expected = [
                    "Below -> <",
                    "At -> 20 ex",
                    "Above -> 30 ex",
                    "ambiguous match -> ?",
                ];
                assert_eq!(
                    label.inventory_log.as_deref(),
                    Some(
                        format!(
                            "Inventory label at game frame (0, 0): {} (league: Hardcore).",
                            expected[index]
                        )
                        .as_str()
                    )
                );
            } else {
                assert!(label.inventory_log.is_none());
            }
            let expected = if panel == PricePanel::Gems {
                (40, 3, Top)
            } else {
                (77, 77, BottomRight)
            };
            assert_eq!((label.x, label.y, label.position), expected);
            String::from_utf16(&label.text).unwrap()
        })
        .collect::<Vec<_>>()
    };
    for panel in [
        PricePanel::Stash,
        PricePanel::Gems,
        PricePanel::Ritual,
        PricePanel::Inventory,
        PricePanel::Corpse,
    ] {
        assert_eq!(labels(panel), ["<", "20 ex", "30 ex", "?"]);
    }
    let badges = price_labels(
        vec![
            (rect, Some("Below"), 1, BottomRight),
            (rect, Some("At"), 2, BottomRight),
            (rect, Some("Above"), 1, BottomRight),
            (rect, Some("Below"), 4, BottomRight),
            (rect, None, 1, BottomRight),
        ],
        rect,
        |n| n as i32 * 2,
        PricePanel::Expedition,
        &book,
        &prefs,
    );
    assert_eq!(badges.len(), 3);
    for (label, (text, best)) in
        badges
            .iter()
            .zip([("1 div", true), ("30 ex", false), ("1 div", true)])
    {
        let Some(Badge::Runeshape(badge)) = &label.badge else {
            panic!("Missing Runeshape badge");
        };
        assert_eq!(String::from_utf16(&label.text).unwrap(), text);
        assert_eq!(
            (label.x, label.y, badge.scale, badge.best),
            (160, 80, 2., best)
        );
        assert_eq!((badge.row.left, badge.row.right), (0, 160));
    }
}

#[cfg(test)]
#[test]
fn runeshape_badges_show_known_rewards_without_prices_and_preserve_level() {
    let mut book = Prices::default();
    book.by_name.extend([
        ("Scouring Flame".into(), 2.),
        ("Grim Pillars".into(), 3.),
        ("Fireball".into(), 4.),
        ("Uncut Spirit Gem (Level 20)".into(), 5.),
        ("Uncut Support Gem".into(), 1.),
        ("Orb of Augmentation".into(), 0.001),
    ]);
    let rect = Rect {
        x: 0,
        y: 0,
        w: 80,
        h: 54,
    };
    let labels = price_labels(
        [
            "Support: Scouring Flame",
            "Skill: Grim Pillars (Level 20)",
            "Skill: Verisium Manifestations",
            "Uncut Spirit Gem",
            "Uncut Skill Gem",
            "Uncut Support Gem",
            "Skill: Fireball",
            "Support: Grim Pillars",
            "Verisium Pile",
            "Random Currency",
            "Medved's Boon",
            "Orb of Augmentation",
            "Not a reward",
        ]
        .into_iter()
        .map(|name| (rect, Some(name), 1, BottomRight))
        .collect(),
        rect,
        |n| n as i32,
        PricePanel::Expedition,
        &book,
        &Settings {
            price_unit: "div".into(),
            floor_divine: 0.01,
            ..Settings::default()
        },
    );
    let actual: Vec<_> = labels
        .iter()
        .map(|label| {
            let Some(Badge::Runeshape(badge)) = &label.badge else {
                panic!("Missing Runeshape badge");
            };
            (String::from_utf16(&label.text).unwrap(), badge.best)
        })
        .collect();
    assert_eq!(
        actual,
        [
            ("2 div".into(), true),
            ("No price".into(), false),
            ("No price".into(), false),
            ("No price".into(), false),
            ("No price".into(), false),
            ("1 div".into(), false),
            ("No price".into(), false),
            ("No price".into(), false),
            ("No price".into(), false),
        ]
    );
}

#[cfg(test)]
#[test]
fn runeshape_unique_estimates_do_not_compete_with_regular_prices() {
    let mut book = Prices::default();
    book.by_name.extend([
        ("Doomgate".into(), 2.),
        ("Prism Guardian".into(), 4.),
        ("Svalinn".into(), 90.),
        ("Guiding Palm of the Mind".into(), 10.),
        ("Rathpith Globe".into(), 20.),
        ("Alpha's Howl".into(), 8.),
        ("Essentia Sanguis".into(), 3.),
        ("Seven-League Step".into(), 2.),
        ("Tabula Rasa".into(), 5.),
        ("Temporalis".into(), 99.),
        ("Quill Rain".into(), 3.),
        ("Astramentis".into(), 6.),
        ("Dream Fragments".into(), 7.),
        ("Headhunter".into(), 40.),
        ("Mjölner".into(), 9.),
        ("The Hammer of Faith".into(), 12.),
        ("Celestial Alloy".into(), 1.),
    ]);
    let rect = Rect {
        x: 0,
        y: 0,
        w: 80,
        h: 54,
    };
    let labels = price_labels(
        [
            "Unique Shield",
            "Unique Sceptre",
            "Unique Quiver",
            "Unique Focus",
            "Unique Helmet",
            "Unique Gloves",
            "Unique Boots",
            "Unique Body Armour",
            "Unique Bow",
            "Unique Jewellery",
            "Unique Belt",
            "Unique One Hand Mace",
            "Unique Two Hand Mace",
            "Rare Unique Item",
            "Very Rare Unique Item",
            "Celestial Alloy",
        ]
        .into_iter()
        .map(|name| (rect, Some(name), 1, BottomRight))
        .collect(),
        rect,
        |n| n as i32,
        PricePanel::Expedition,
        &book,
        &Settings {
            price_unit: "div".into(),
            ..Settings::default()
        },
    );
    let actual: Vec<_> = labels
        .iter()
        .map(|label| {
            let Some(Badge::Runeshape(badge)) = &label.badge else {
                panic!("Missing Runeshape badge");
            };
            (
                String::from_utf16(&label.text).unwrap(),
                badge.estimate,
                badge.best,
            )
        })
        .collect();
    assert_eq!(
        actual,
        [
            ("Up to 4 div".into(), true, false),
            ("Up to 10 div".into(), true, false),
            ("No estimate".into(), true, false),
            ("Up to 20 div".into(), true, false),
            ("Up to 8 div".into(), true, false),
            ("Up to 3 div".into(), true, false),
            ("Up to 2 div".into(), true, false),
            ("Up to 5 div".into(), true, false),
            ("Up to 3 div".into(), true, false),
            ("Up to 7 div".into(), true, false),
            ("Up to 40 div".into(), true, false),
            ("Up to 9 div".into(), true, false),
            ("Up to 12 div".into(), true, false),
            ("No estimate".into(), true, false),
            ("No estimate".into(), true, false),
            ("1 div".into(), false, true),
        ]
    );
}

fn render(hwnd: HWND, game: HWND, screen: RECT, labels: Vec<Label>) -> bool {
    if labels.is_empty() || unsafe { GetForegroundWindow() } != game {
        return false;
    }
    let was_visible = unsafe { IsWindowVisible(hwnd) } != 0;
    let previous = LABELS.with(|current| current.replace(labels));
    unsafe {
        if SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            screen.left,
            screen.top,
            screen.right - screen.left,
            screen.bottom - screen.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ) == 0
        {
            return false;
        }
        InvalidateRect(hwnd, null(), 0);
    }
    LABELS.with(|current| {
        for entry in current
            .borrow()
            .iter()
            .filter_map(|label| label.inventory_log.as_ref())
        {
            if !was_visible
                || !previous
                    .iter()
                    .any(|label| label.inventory_log.as_ref() == Some(entry))
            {
                log::debug!("{entry}");
            }
        }
    });
    true
}

fn capture(origin: POINT, w: i32, h: i32) -> Option<RgbImage> {
    unsafe {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(screen);
        let result = if dc.is_null() {
            None
        } else {
            let mut bits = null_mut();
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dib = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let result = if dib.is_null() || bits.is_null() {
                None
            } else {
                let old = SelectObject(dc, dib);
                // Do not use CAPTUREBLT. Layered overlay windows must not enter the frame.
                let result = if !old.is_null()
                    && BitBlt(dc, 0, 0, w, h, screen, origin.x, origin.y, SRCCOPY) != 0
                {
                    GdiFlush();
                    let raw =
                        std::slice::from_raw_parts(bits.cast::<u8>(), w as usize * h as usize * 4);
                    let rgb = raw
                        .chunks_exact(4)
                        .flat_map(|bgr| [bgr[2], bgr[1], bgr[0]])
                        .collect();
                    RgbImage::from_raw(w as u32, h as u32, rgb)
                } else {
                    None
                };
                if !old.is_null() {
                    SelectObject(dc, old);
                }
                result
            };
            if !dib.is_null() {
                DeleteObject(dib);
            }
            DeleteDC(dc);
            result
        };
        ReleaseDC(null_mut(), screen);
        result
    }
}

fn paint_runeshape_badge(dc: HDC, label: &Label, badge: &RuneshapeBadge, limit: i32) {
    let px = |n: f32| (n * badge.scale).round() as i32;
    let left = label.x + px(if badge.best { 0. } else { 6. });
    let right = (label.x + px(149.)).min(limit - 1);
    if right - left < px(48.) {
        return;
    }
    let y = label.y;
    let half = px(if badge.best { 25. } else { 22. });
    let (edge, bevel, fill, ink) = if badge.best {
        (
            rgb(255, 210, 108),
            rgb(173, 102, 39),
            rgb(41, 26, 15),
            rgb(255, 226, 151),
        )
    } else if badge.estimate {
        (
            rgb(188, 157, 235),
            rgb(103, 75, 149),
            rgb(37, 27, 55),
            rgb(234, 220, 255),
        )
    } else {
        (
            rgb(176, 141, 99),
            rgb(104, 78, 52),
            rgb(30, 25, 21),
            rgb(240, 220, 185),
        )
    };
    let point = |x, y| POINT { x, y };
    let outline = |inset: i32, dy: i32| {
        let (l, r, y) = (left + inset, right - inset, y + dy);
        let h = half - inset;
        let cut = px(7.);
        let shoulder = l + px(23.);
        [
            point(r - cut, y - h),
            point(shoulder, y - h),
            point(shoulder - cut, y - h + px(4.)),
            point(l + px(9.), y - px(5.)),
            point(l, y),
            point(l + px(9.), y + px(5.)),
            point(shoulder - cut, y + h - px(4.)),
            point(shoulder, y + h),
            point(r - cut, y + h),
            point(r, y + h - cut),
            point(r, y - h + cut),
        ]
    };
    unsafe {
        let old_pen = SelectObject(dc, GetStockObject(DC_PEN));
        let old_brush = SelectObject(dc, GetStockObject(DC_BRUSH));
        if badge.best {
            let RECT {
                left,
                top,
                right,
                bottom,
            } = badge.row;
            SelectObject(dc, GetStockObject(NULL_BRUSH));
            SetDCPenColor(dc, bevel);
            Rectangle(dc, left, top, right + 1, bottom);
            SetDCPenColor(dc, edge);
            Rectangle(dc, left + 1, top + 1, right, bottom - 1);
            SelectObject(dc, GetStockObject(DC_BRUSH));
        }
        let shadow = outline(0, px(2.));
        SetDCPenColor(dc, rgb(19, 14, 10));
        SetDCBrushColor(dc, rgb(19, 14, 10));
        Polygon(dc, shadow.as_ptr(), shadow.len() as i32);
        let rim = outline(0, 0);
        SetDCPenColor(dc, edge);
        SetDCBrushColor(dc, bevel);
        Polygon(dc, rim.as_ptr(), rim.len() as i32);
        let face = outline(px(3.).max(2), 0);
        SetDCPenColor(dc, bevel);
        SetDCBrushColor(dc, fill);
        Polygon(dc, face.as_ptr(), face.len() as i32);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);

        let mut area = RECT {
            left: left + px(23.),
            right: right - px(8.),
            top: y - half,
            bottom: y + half,
        };
        let old_mode = SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, ink);
        SetTextAlign(dc, TA_LEFT | TA_TOP);
        let len = label.text.len() as i32;
        for size in [23., 17., 14.] {
            let font = CreateFontW(
                -px(size).max(10),
                0,
                0,
                0,
                FW_SEMIBOLD as i32,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                windows_sys::w!("Cambria"),
            );
            let old = if font.is_null() {
                null_mut()
            } else {
                SelectObject(dc, font)
            };
            let mut extent = SIZE::default();
            GetTextExtentPoint32W(dc, label.text.as_ptr(), len, &mut extent);
            let fits = extent.cx <= area.right - area.left || size == 14.;
            if fits {
                DrawTextW(
                    dc,
                    label.text.as_ptr(),
                    len,
                    &mut area,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
            if !old.is_null() {
                SelectObject(dc, old);
            }
            if !font.is_null() {
                DeleteObject(font);
            }
            if fits {
                break;
            }
        }
        SetBkMode(dc, old_mode);
    }
}

fn label_font_height(hwnd: HWND) -> i32 {
    (unsafe { GetDpiForWindow(hwnd) }.max(96) as i32 * 16 / 96).clamp(12, 24)
}

fn label_font(height: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            FW_BOLD as i32,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            windows_sys::w!("Segoe UI"),
        )
    }
}

fn text_width(dc: HDC, text: &[u16]) -> Option<i32> {
    let mut extent = SIZE::default();
    (unsafe { GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut extent) } != 0)
        .then_some(extent.cx)
}

fn select_fitting_price_font(
    dc: HDC,
    text: &[u16],
    width: i32,
    height: i32,
) -> Option<(HFONT, HGDIOBJ)> {
    if width <= 0 || text_width(dc, text)? <= width {
        return None;
    }
    unsafe {
        for height in (1..height).rev() {
            let font = label_font(height);
            if font.is_null() {
                continue;
            }
            let previous = SelectObject(dc, font);
            if !previous.is_null() {
                if text_width(dc, text).is_some_and(|measured| measured <= width) {
                    return Some((font, previous));
                }
                SelectObject(dc, previous);
            }
            DeleteObject(font);
        }
    }
    None
}

#[test]
fn shrinks_prices_only_when_they_exceed_the_item_width() {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        let font = label_font(24);
        assert!(!font.is_null());
        let original = SelectObject(dc, font);
        assert!(!original.is_null());
        let text: Vec<_> = "12.34 chaos".encode_utf16().collect();
        let width = text_width(dc, &text).unwrap();
        assert!(select_fitting_price_font(dc, &text, width, 24).is_none());
        let available = width / 2;
        let (smaller, previous) = select_fitting_price_font(dc, &text, available, 24).unwrap();
        assert!(text_width(dc, &text).unwrap() <= available);
        assert_eq!(previous, font);
        SelectObject(dc, original);
        DeleteObject(smaller);
        DeleteObject(font);
        DeleteDC(dc);
    }
}

unsafe extern "system" fn paint(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            tray::MESSAGE => {
                // The menu dispatches messages. Do not post tray events back to its message loop.
                if !HANDLING_TRAY.get() {
                    PostMessageW(hwnd, msg, w, l);
                }
                0
            }
            message if message != 0 && message == TASKBAR_CREATED.get() => {
                RESTORE_TRAY.set(true);
                0
            }
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut rect = RECT::default();
                GetClientRect(hwnd, &mut rect);
                FillRect(dc, &rect, GetStockObject(BLACK_BRUSH));
                let height = label_font_height(hwnd);
                let font = label_font(height);
                let old = SelectObject(
                    dc,
                    if font.is_null() {
                        GetStockObject(DEFAULT_GUI_FONT)
                    } else {
                        font
                    },
                );
                let mut metrics = TEXTMETRICW::default();
                let line_height = if GetTextMetricsW(dc, &mut metrics) != 0 {
                    metrics.tmHeight
                } else {
                    height
                };
                SetBkMode(dc, OPAQUE as i32);
                SetBkColor(dc, rgb(16, 16, 16));
                LABELS.with(|labels| {
                    for label in labels.borrow().iter() {
                        match &label.badge {
                            Some(Badge::Runeshape(badge)) => {
                                paint_runeshape_badge(dc, label, badge, rect.right);
                                continue;
                            }
                            Some(Badge::Essence { width }) => {
                                let mut area = RECT {
                                    left: label.x,
                                    right: label.x + width,
                                    top: label.y - line_height / 2 - 3,
                                    bottom: label.y + (line_height + 1) / 2 + 3,
                                };
                                let brush = GetStockObject(DC_BRUSH);
                                let previous = SelectObject(dc, brush);
                                SetDCBrushColor(dc, rgb(30, 25, 21));
                                FillRect(dc, &area, brush);
                                SetDCBrushColor(dc, rgb(176, 141, 99));
                                FrameRect(dc, &area, brush);
                                SelectObject(dc, previous);
                                SetTextAlign(dc, TA_LEFT | TA_TOP);
                                SetTextColor(dc, label.color);
                                SetBkMode(dc, TRANSPARENT as i32);
                                DrawTextW(
                                    dc,
                                    label.text.as_ptr(),
                                    label.text.len() as i32,
                                    &mut area,
                                    DT_CENTER
                                        | DT_VCENTER
                                        | DT_SINGLELINE
                                        | DT_END_ELLIPSIS
                                        | DT_NOPREFIX,
                                );
                                SetBkMode(dc, OPAQUE as i32);
                                continue;
                            }
                            None => {}
                        }
                        let smaller_font = label.item_width.and_then(|width| {
                            select_fitting_price_font(dc, &label.text, width, height)
                        });
                        let (align, y) = match label.position {
                            Middle => {
                                let mut metrics = TEXTMETRICW::default();
                                let height = if smaller_font.is_some()
                                    && GetTextMetricsW(dc, &mut metrics) != 0
                                {
                                    metrics.tmHeight
                                } else {
                                    line_height
                                };
                                (TA_CENTER | TA_TOP, label.y - height / 2)
                            }
                            Top => (TA_CENTER | TA_TOP, label.y),
                            BottomRight => (TA_RIGHT | TA_BOTTOM, label.y),
                        };
                        SetTextAlign(dc, align);
                        SetTextColor(dc, label.color);
                        TextOutW(dc, label.x, y, label.text.as_ptr(), label.text.len() as i32);
                        if let Some((font, previous)) = smaller_font {
                            SelectObject(dc, previous);
                            DeleteObject(font);
                        }
                    }
                });
                if !old.is_null() {
                    SelectObject(dc, old);
                }
                if !font.is_null() {
                    DeleteObject(font);
                }
                EndPaint(hwnd, &ps);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
