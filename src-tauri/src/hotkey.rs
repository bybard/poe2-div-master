use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use tauri::AppHandle;

static APP: OnceLock<AppHandle> = OnceLock::new();
static E_HELD: AtomicBool = AtomicBool::new(false);

/// Install Alt+E so it still fires while Path of Exile 2 is focused.
/// RegisterHotKey often never arrives in that case, and the game still sees the key.
pub fn install(app: AppHandle) -> Result<(), String> {
    APP.set(app)
        .map_err(|_| "Alt+E hotkey is already installed.".to_string())?;

    #[cfg(windows)]
    {
        install_windows_hook()?;
    }

    Ok(())
}

fn trigger_capture() {
    if let Some(app) = APP.get() {
        let handle = app.clone();
        std::thread::spawn(move || crate::emit_capture(&handle));
    }
}

#[cfg(windows)]
fn install_windows_hook() -> Result<(), String> {
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowsHookExW, WH_KEYBOARD_LL};

    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| format!("Could not get module handle: {e}"))?;
        SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(hook_proc),
            Some(HINSTANCE(module.0)),
            0,
        )
        .map_err(|e| format!("Could not register Alt+E while the game is focused: {e}"))?;
    }
    Ok(())
}

#[cfg(windows)]
unsafe extern "system" fn hook_proc(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_E, VK_MENU};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_UP, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
        WM_SYSKEYUP,
    };

    if code >= 0 {
        let event = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if event.vkCode == VK_E.0 as u32 {
            let message = wparam.0 as u32;
            let key_up = event.flags.contains(LLKHF_UP) || message == WM_KEYUP || message == WM_SYSKEYUP;
            let key_down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
            let alt_down = event.flags.contains(LLKHF_ALTDOWN)
                || GetAsyncKeyState(VK_MENU.0 as i32) < 0;

            if key_down && alt_down {
                if !E_HELD.swap(true, Ordering::SeqCst) {
                    trigger_capture();
                }
                return LRESULT(1);
            }
            if key_up && E_HELD.swap(false, Ordering::SeqCst) {
                return LRESULT(1);
            }
        }
    }

    CallNextHookEx(None, code, wparam, lparam)
}
