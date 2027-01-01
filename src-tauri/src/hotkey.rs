use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::AppHandle;

static APP: OnceLock<AppHandle> = OnceLock::new();
static ALT_HELD: AtomicBool = AtomicBool::new(false);
static E_HELD: AtomicBool = AtomicBool::new(false);
static E_HELD_AT_MS: AtomicU64 = AtomicU64::new(0);
static HOOK: AtomicIsize = AtomicIsize::new(0);

const HOLD_STALE_MS: u64 = 1500;
const HOOK_REINSTALL_MS: u64 = 2000;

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

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn trigger_capture() {
    if let Some(app) = APP.get() {
        let handle = app.clone();
        std::thread::spawn(move || crate::emit_capture(&handle));
    }
}

fn e_hold_is_stale() -> bool {
    let started = E_HELD_AT_MS.load(Ordering::SeqCst);
    started != 0 && now_ms().saturating_sub(started) >= HOLD_STALE_MS
}

#[cfg(windows)]
fn install_windows_hook() -> Result<(), String> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("alt-e-hook".into())
        .spawn(move || hook_thread_main(ready_tx))
        .map_err(|e| format!("Could not start Alt+E hook thread: {e}"))?;
    ready_rx
        .recv_timeout(Duration::from_secs(3))
        .map_err(|_| "Alt+E hook thread did not start.".to_string())?
}

#[cfg(windows)]
fn hook_thread_main(ready_tx: std::sync::mpsc::Sender<Result<(), String>>) {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };

    if let Err(error) = reinstall_hook() {
        let _ = ready_tx.send(Err(error));
        return;
    }
    let _ = ready_tx.send(Ok(()));

    let mut last_install = now_ms();
    loop {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // Windows can silently drop a low-level hook. Reinstall so a later Alt+E still works.
        if now_ms().saturating_sub(last_install) >= HOOK_REINSTALL_MS {
            let _ = reinstall_hook();
            last_install = now_ms();
        }

        if E_HELD.load(Ordering::SeqCst) && e_hold_is_stale() {
            E_HELD.store(false, Ordering::SeqCst);
        }

        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(windows)]
fn reinstall_hook() -> Result<(), String> {
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, WH_KEYBOARD_LL,
    };

    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| format!("Could not get module handle: {e}"))?;
        let hook = SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(hook_proc),
            Some(HINSTANCE(module.0)),
            0,
        )
        .map_err(|e| format!("Could not register Alt+E while the game is focused: {e}"))?;

        let previous = HOOK.swap(hook.0 as isize, Ordering::SeqCst);
        if previous != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(previous as *mut _));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn is_alt_key(vk: u32) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LMENU, VK_MENU, VK_RMENU};
    vk == VK_MENU.0 as u32 || vk == VK_LMENU.0 as u32 || vk == VK_RMENU.0 as u32
}

#[cfg(windows)]
unsafe extern "system" fn hook_proc(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_E;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_INJECTED, LLKHF_UP, WM_KEYDOWN,
        WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    if code >= 0 {
        let event = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if event.flags.contains(LLKHF_INJECTED) {
            return CallNextHookEx(None, code, wparam, lparam);
        }

        let message = wparam.0 as u32;
        let key_up = event.flags.contains(LLKHF_UP) || message == WM_KEYUP || message == WM_SYSKEYUP;
        let key_down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;

        if is_alt_key(event.vkCode) {
            if key_down {
                ALT_HELD.store(true, Ordering::SeqCst);
            } else if key_up {
                ALT_HELD.store(false, Ordering::SeqCst);
                E_HELD.store(false, Ordering::SeqCst);
            }
        }

        if event.vkCode == VK_E.0 as u32 {
            let alt_down = ALT_HELD.load(Ordering::SeqCst) || event.flags.contains(LLKHF_ALTDOWN);

            if key_down && alt_down {
                if E_HELD.load(Ordering::SeqCst) && e_hold_is_stale() {
                    E_HELD.store(false, Ordering::SeqCst);
                }
                if !E_HELD.swap(true, Ordering::SeqCst) {
                    E_HELD_AT_MS.store(now_ms(), Ordering::SeqCst);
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
