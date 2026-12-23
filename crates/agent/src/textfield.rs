//! Did a controller click land in a text field? Then the on-screen keyboard opens by itself.
//!
//! Asked through UI Automation, right after the click only: nothing listens in between, and
//! someone at a real keyboard never sees it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation2, IUIAutomationElement, IUIAutomationValuePattern,
    UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetCursorPos, GetForegroundWindow};

/// When to look after a click: apps move the focus late, and browsers only start answering
/// at the first question.
const LOOKS: [Duration; 4] = [
    Duration::from_millis(120),
    Duration::from_millis(200),
    Duration::from_millis(400),
    Duration::from_millis(600),
];

/// Longest one question to another app may take, in ms.
const APP_TIMEOUT: u32 = 500;

/// The newest click; older ones stop looking.
static CLICK: AtomicU64 = AtomicU64::new(0);

/// Look at what the click that just happened focused, and call `found` with the top and bottom
/// of the text field on the screen if it is one.
pub fn after_click(found: impl FnOnce(i32, i32) + Send + 'static) {
    let click = CLICK.fetch_add(1, Ordering::SeqCst) + 1;
    let mut at = POINT::default();
    // SAFETY: valid out-pointer.
    if unsafe { GetCursorPos(&mut at) }.is_err() {
        return;
    }
    let look = move || {
        // SAFETY: init and uninit are paired on this thread; no COM object outlives `look_for`.
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED);
            let field = look_for(at, || CLICK.load(Ordering::SeqCst) == click);
            if com.is_ok() {
                CoUninitialize();
            }
            if let Some(field) = field {
                found(field.top, field.bottom);
            }
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("sofa-textfield".into())
        .spawn(look)
    {
        tracing::warn!("text field check not started: {e}");
    }
}

/// # Safety
/// COM must be initialised on this thread.
unsafe fn look_for(at: POINT, newest: impl Fn() -> bool) -> Option<RECT> {
    // SAFETY: caller initialised COM.
    unsafe {
        let automation: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .inspect_err(|e| tracing::warn!("UI Automation unavailable: {e}"))
                .ok()?;
        let _ = automation.SetConnectionTimeout(APP_TIMEOUT);
        let _ = automation.SetTransactionTimeout(APP_TIMEOUT);
        for wait in LOOKS {
            std::thread::sleep(wait);
            if !newest() {
                return None;
            }
            // Fails while the focus is moving: look again.
            let field = automation
                .GetFocusedElement()
                .and_then(|e| Ok((is_text_field(&e)?, e.CurrentBoundingRectangle()?)));
            if let Ok((true, rect)) = field
                // A field that had the focus all along was not what was clicked. Windows
                // Search is: its box opens elsewhere than the button on the taskbar.
                && (contains(rect, at) || system_flyout_in_front())
            {
                return Some(rect);
            }
        }
        None
    }
}

/// An enabled field that takes text (a web page or a read-only document does not).
fn is_text_field(element: &IUIAutomationElement) -> windows::core::Result<bool> {
    // SAFETY: plain property reads on a live element.
    unsafe {
        let kind = element.CurrentControlType()?;
        if !element.CurrentIsEnabled()?.as_bool() {
            return Ok(false);
        }
        let writable = element
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .and_then(|v| v.CurrentIsReadOnly())
            .map(|read_only| !read_only.as_bool());
        let edit = kind == UIA_EditControlTypeId;
        Ok((edit || kind == UIA_DocumentControlTypeId) && writable.unwrap_or(edit))
    }
}

fn contains(r: RECT, p: POINT) -> bool {
    (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
}

/// The Start menu or Search is in front (apps from the Store have another class in front).
fn system_flyout_in_front() -> bool {
    let mut class = [0u16; 64];
    // SAFETY: valid buffer; a null window only makes it fail.
    let len = unsafe { GetClassNameW(GetForegroundWindow(), &mut class) };
    String::from_utf16_lossy(&class[..len as usize]) == "Windows.UI.Core.CoreWindow"
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, ES_READONLY, MSG, PM_REMOVE,
        PeekMessageW, WINDOW_STYLE, WS_POPUP,
    };
    use windows::core::{PCWSTR, w};

    /// Whether UI Automation sees a control of our own (never shown) as a text field.
    fn control(class: PCWSTR, style: u32) -> bool {
        // SAFETY: own hidden window, destroyed below; its messages are pumped while another
        // thread asks about it.
        unsafe {
            let hwnd = CreateWindowExW(
                Default::default(),
                class,
                w!("text"),
                WS_POPUP | WINDOW_STYLE(style),
                0,
                0,
                100,
                20,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let raw = hwnd.0 as isize;
            let asked = std::thread::spawn(move || {
                CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
                let automation: IUIAutomation2 =
                    CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
                let hwnd = windows::Win32::Foundation::HWND(raw as *mut _);
                is_text_field(&automation.ElementFromHandle(hwnd).unwrap()).unwrap()
            });
            let mut msg = MSG::default();
            while !asked.is_finished() {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            DestroyWindow(hwnd).unwrap();
            asked.join().unwrap()
        }
    }

    #[test]
    fn only_a_writable_field_counts() {
        assert!(control(w!("EDIT"), 0));
        assert!(!control(w!("EDIT"), ES_READONLY as u32));
        assert!(!control(w!("BUTTON"), 0));
    }

    /// `cargo test -p sofa-agent what_has_the_focus -- --ignored --nocapture`: how the field
    /// that has the focus now is seen.
    #[test]
    #[ignore = "looks at the desktop"]
    fn what_has_the_focus() {
        // SAFETY: COM is initialised first; plain queries.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
            let automation: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
            for _ in 0..3 {
                std::thread::sleep(Duration::from_millis(500));
                let e = automation.GetFocusedElement().unwrap();
                println!(
                    "type {:?}, text field {:?}, {:?}",
                    e.CurrentControlType(),
                    is_text_field(&e),
                    e.CurrentBoundingRectangle()
                );
            }
        }
    }

    #[test]
    fn a_click_beside_the_field_does_not_count() {
        let field = RECT {
            left: 10,
            top: 10,
            right: 110,
            bottom: 30,
        };
        assert!(contains(field, POINT { x: 10, y: 29 }));
        assert!(!contains(field, POINT { x: 110, y: 20 }));
        assert!(!contains(field, POINT { x: 50, y: 30 }));
    }
}
