use std::thread;
use std::time::Duration;

pub fn read_clipboard_once() -> Result<String, String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| format!("Clipboard unavailable: {e}"))?;
    clipboard
        .get_text()
        .map_err(|e| format!("Could not read clipboard: {e}"))
}

pub fn capture_hovered_item() -> Result<String, String> {
    send_copy_once()?;
    thread::sleep(Duration::from_millis(80));
    read_clipboard_once()
}

#[cfg(windows)]
fn wait_for_alt_release() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_MENU};
    for _ in 0..75 {
        let alt_down = unsafe { GetAsyncKeyState(VK_MENU.0 as i32) < 0 };
        if !alt_down {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn send_copy_once() -> Result<(), String> {
    #[cfg(windows)]
    {
        use enigo::{Direction, Enigo, Key, Keyboard, Settings};
        // Wait until Alt is up so Ctrl+C is not sent as Ctrl+Alt+C.
        // Do not inject Alt/E releases: that can hide the real key-up from the hotkey hook.
        wait_for_alt_release();
        let mut enigo = Enigo::new(&Settings::default())
            .map_err(|e| format!("Could not send Ctrl+C: {e}"))?;
        thread::sleep(Duration::from_millis(30));
        enigo
            .key(Key::Control, Direction::Press)
            .map_err(|e| format!("Could not send Ctrl+C: {e}"))?;
        enigo
            .key(Key::Unicode('c'), Direction::Click)
            .map_err(|e| format!("Could not send Ctrl+C: {e}"))?;
        enigo
            .key(Key::Control, Direction::Release)
            .map_err(|e| format!("Could not send Ctrl+C: {e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        // Linux/macOS builds can still parse a clipboard the user copied.
        // The Windows overlay sends the one Ctrl+C.
        Ok(())
    }
}
