//! Keep-awake (M5): a power request for system + display, held while on. Never persisted: off at start.

use std::sync::{Mutex, OnceLock};
use tauri::menu::CheckMenuItem;
use tauri::{AppHandle, Emitter, Manager, Wry};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Power::{PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetRequest};
use windows::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};

#[derive(Default)]
pub struct Awake {
    /// Power request handle (raw) while on, 0 while off.
    req: Mutex<isize>,
    /// The tray menu's "Keep awake" check item, kept in sync with the state.
    pub item: OnceLock<CheckMenuItem<Wry>>,
}

fn create_request() -> windows::core::Result<HANDLE> {
    // Shown by `powercfg /requests`; must stay valid for the call only.
    let mut reason: Vec<u16> = "Toolbelt: keep awake\0".encode_utf16().collect();
    let ctx = REASON_CONTEXT {
        Version: 0, // POWER_REQUEST_CONTEXT_VERSION
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(reason.as_mut_ptr()) },
    };
    unsafe {
        let h = PowerCreateRequest(&ctx)?;
        if let Err(e) = PowerSetRequest(h, PowerRequestSystemRequired).and_then(|_| PowerSetRequest(h, PowerRequestDisplayRequired)) {
            let _ = CloseHandle(h);
            return Err(e);
        }
        Ok(h)
    }
}

pub fn get(app: &AppHandle) -> bool {
    *app.state::<Awake>().req.lock().unwrap() != 0
}

pub fn set(app: &AppHandle, on: bool) -> Result<(), String> {
    let st = app.state::<Awake>();
    {
        let mut req = st.req.lock().unwrap();
        if on && *req == 0 {
            *req = create_request().map_err(|e| e.to_string())?.0 as isize;
        } else if !on && *req != 0 {
            // Closing the handle releases both requests.
            let _ = unsafe { CloseHandle(HANDLE(*req as *mut _)) };
            *req = 0;
        }
    }
    if let Some(item) = st.item.get() {
        let _ = item.set_checked(on);
    }
    crate::set_status(app, "awake", on.then_some(crate::Level::Amber), if on { "keeping awake" } else { "" });
    let _ = app.emit("awake-changed", on);
    Ok(())
}

#[tauri::command]
pub fn awake_get(app: AppHandle) -> bool {
    get(&app)
}

#[tauri::command]
pub fn awake_set(app: AppHandle, on: bool) -> Result<(), String> {
    set(&app, on)
}
