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

fn send_copy_once() -> Result<(), String> {
    #[cfg(windows)]
    {
        use enigo::{Direction, Enigo, Key, Keyboard, Settings};
        let mut enigo = Enigo::new(&Settings::default())
            .map_err(|e| format!("Could not send Ctrl+C: {e}"))?;
        // The hotkey is Ctrl+D, so release those keys before the single copy chord.
        let _ = enigo.key(Key::Control, Direction::Release);
        let _ = enigo.key(Key::Unicode('d'), Direction::Release);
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
