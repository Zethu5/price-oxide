use crate::{Result, settings};
use std::{
    ffi::OsString,
    mem::size_of,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    process::Command,
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::CREATE_NO_WINDOW},
    UI::{Shell::*, WindowsAndMessaging::*},
};

pub const MESSAGE: u32 = WM_APP + 1;
pub const SETTINGS_LOCK: &str = "settings.lock";
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

pub enum Action {
    Toggle,
    Refresh,
    Settings,
    Update,
    Exit,
}

pub struct Tray {
    data: NOTIFYICONDATAW,
}

impl Tray {
    pub fn new(hwnd: HWND) -> Self {
        const APP_ICON: windows_sys::core::PCWSTR = 1 as _;
        let icon = unsafe {
            LoadImageW(
                GetModuleHandleW(null()),
                APP_ICON,
                IMAGE_ICON,
                16,
                16,
                LR_SHARED,
            )
        };
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: MESSAGE,
            hIcon: if !icon.is_null() {
                icon
            } else {
                unsafe { LoadIconW(null_mut(), IDI_APPLICATION) }
            },
            ..Default::default()
        };
        for (slot, ch) in data.szTip.iter_mut().zip("Price Oxide".encode_utf16()) {
            *slot = ch;
        }
        Self { data }
    }

    pub fn add(&mut self) -> bool {
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &self.data) == 0 {
                return false;
            }
            self.data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            if Shell_NotifyIconW(NIM_SETVERSION, &self.data) == 0 {
                Shell_NotifyIconW(NIM_DELETE, &self.data);
                return false;
            }
        }
        true
    }

    pub fn action(
        &self,
        event: LPARAM,
        point: WPARAM,
        enabled: bool,
        update: Option<(&str, bool)>,
    ) -> Option<Action> {
        match (event & 0xffff) as u32 {
            WM_CONTEXTMENU => self.menu(point, enabled, update),
            NIN_SELECT | NIN_KEYSELECT => Some(Action::Settings),
            _ => None,
        }
    }

    fn menu(&self, point: WPARAM, enabled: bool, update: Option<(&str, bool)>) -> Option<Action> {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return None;
            }
            AppendMenuW(
                menu,
                MF_STRING | if enabled { MF_CHECKED } else { MF_UNCHECKED },
                1,
                windows_sys::w!("&Enable overlay"),
            );
            AppendMenuW(menu, MF_STRING, 2, windows_sys::w!("&Refresh prices"));
            AppendMenuW(menu, MF_STRING, 3, windows_sys::w!("&Settings..."));
            if let Some((tag, busy)) = update {
                let text = if busy {
                    "Preparing update…".to_owned()
                } else {
                    format!("&Update to {tag}")
                };
                let text: Vec<_> = text.encode_utf16().chain([0]).collect();
                AppendMenuW(
                    menu,
                    MF_STRING | if busy { MF_GRAYED } else { 0 },
                    5,
                    text.as_ptr(),
                );
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, 4, windows_sys::w!("E&xit"));
            let x = point as i16 as i32;
            let y = (point >> 16) as i16 as i32;
            SetForegroundWindow(self.data.hWnd);
            let command = TrackPopupMenuEx(
                menu,
                TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
                x,
                y,
                self.data.hWnd,
                null(),
            );
            DestroyMenu(menu);
            PostMessageW(self.data.hWnd, WM_NULL, 0, 0);
            Shell_NotifyIconW(NIM_SETFOCUS, &self.data);
            match command {
                1 => Some(Action::Toggle),
                2 => Some(Action::Refresh),
                3 => Some(Action::Settings),
                4 => Some(Action::Exit),
                5 => Some(Action::Update),
                _ => None,
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.data);
        }
    }
}

const OWNER_CLASS: windows_sys::core::PCWSTR = windows_sys::w!("STATIC");

fn owner_title(role: &str) -> Option<Vec<u16>> {
    let mut title = OsString::from(format!("Poe2PriceOxideOwner:{role}:"));
    title.push(settings::directory()?);
    Some(title.encode_wide().chain([0]).collect())
}

pub struct InstanceOwner(HWND);

impl InstanceOwner {
    pub fn register(role: &str) -> Result<Self> {
        let title = owner_title(role).ok_or("LOCALAPPDATA is not set")?;
        // This window identifies the process that holds the instance lock.
        let owner = unsafe {
            CreateWindowExW(
                0,
                OWNER_CLASS,
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                null(),
            )
        };
        if owner.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(owner))
    }

    pub fn pid(role: &str) -> Option<u32> {
        let title = owner_title(role)?;
        let owner = unsafe { FindWindowExW(HWND_MESSAGE, null_mut(), OWNER_CLASS, title.as_ptr()) };
        let mut pid = 0;
        if !owner.is_null() {
            unsafe { GetWindowThreadProcessId(owner, &mut pid) };
        }
        (pid != 0).then_some(pid)
    }
}

impl Drop for InstanceOwner {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

pub(crate) fn settings_window() -> Option<HWND> {
    let owner_pid = InstanceOwner::pid(SETTINGS_LOCK)?;
    let mut existing = null_mut();
    loop {
        existing =
            unsafe { FindWindowExW(null_mut(), existing, null(), windows_sys::w!("Price Oxide")) };
        if existing.is_null() {
            return None;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(existing, &mut pid) };
        if pid == owner_pid {
            return Some(existing);
        }
    }
}

fn focus_settings() -> bool {
    let Some(existing) = settings_window() else {
        return false;
    };
    unsafe {
        ShowWindowAsync(existing, SW_RESTORE);
        if SetForegroundWindow(existing) == 0 && GetForegroundWindow() != existing {
            FlashWindowEx(&FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd: existing,
                dwFlags: FLASHW_TRAY,
                uCount: 3,
                dwTimeout: 0,
            });
            log::debug!("Windows denied Settings focus. Requested a taskbar flash.");
        }
    }
    true
}

pub fn focus_settings_when_ready() {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !focus_settings() {
        if Instant::now() >= deadline {
            log::debug!("The Settings window was not ready for activation.");
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub fn open_settings() -> Result<()> {
    if !focus_settings() {
        Command::new(std::env::current_exe()?)
            .arg("--settings")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
    }
    Ok(())
}
