//! Manual test for the on-screen keyboard (pointer mode).
//!
//! Run: `cargo run -p sofa-osk --example osk_demo`
//!
//! 1. Open Notepad.
//! 2. Start the demo, then click into Notepad within 5 seconds so it is the foreground window.
//! 3. The keyboard appears at the bottom centre of Notepad's monitor, about 60% of its width,
//!    slightly translucent, above all windows.
//! 4. Click keys with the mouse and check that:
//!    - the characters appear in Notepad and Notepad keeps focus (its caret keeps blinking,
//!      its title bar stays active);
//!    - the key under the mouse is highlighted, and a clicked key flashes;
//!    - Shift once types one capital, Shift twice turns on caps lock (bar under the key),
//!      a third press turns it off;
//!    - `&123` switches to symbols and `ABC` back; Backspace, Enter and the arrows work;
//!    - the close key hides the keyboard (the console prints `visible = false`).
//! 5. On a mixed-DPI setup, repeat with Notepad on the other monitor: size and text scale.
//!
//! The keyboard hides and the demo exits after 60 seconds.

use std::thread;
use std::time::Duration;

fn main() -> Result<(), sofa_osk::OskError> {
    let osk = sofa_osk::spawn(|visible| println!("visible = {visible}"))?;
    println!("Click into Notepad now; the keyboard appears in 5 seconds.");
    thread::sleep(Duration::from_secs(5));
    osk.toggle();
    thread::sleep(Duration::from_secs(60));
    osk.toggle();
    // Let the UI thread process the hide (and print) before the process exits.
    thread::sleep(Duration::from_millis(200));
    Ok(())
}
