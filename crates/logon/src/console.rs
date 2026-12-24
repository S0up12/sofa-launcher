//! Console prompts for the elevated admin subcommands (never used by the service).

use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result, bail};
use windows::Win32::System::Console::{
    CONSOLE_MODE, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    FlushConsoleInputBuffer, GetConsoleMode, GetStdHandle, ReadConsoleW, STD_INPUT_HANDLE,
    SetConsoleCtrlHandler, SetConsoleMode,
};

/// Longest accepted secret, in UTF-16 units (Windows passwords are at most 256 characters).
pub const MAX_SECRET: usize = 256;

/// A secret in a fixed, never-reallocated UTF-16 buffer that is zeroed on drop.
pub struct Secret {
    buf: Box<[u16; MAX_SECRET + 3]>,
    len: usize,
}

impl Secret {
    fn new() -> Self {
        Self {
            buf: Box::new([0; MAX_SECRET + 3]),
            len: 0,
        }
    }

    #[cfg(test)]
    pub fn from_str_for_test(s: &str) -> Self {
        let mut out = Self::new();
        for (i, c) in s.encode_utf16().enumerate() {
            out.buf[i] = c;
            out.len = i + 1;
        }
        out
    }

    /// The characters, without terminator.
    pub fn as_slice(&self) -> &[u16] {
        &self.buf[..self.len]
    }

    /// NUL-terminated pointer (the byte after the secret is always 0).
    pub fn as_pcwstr(&self) -> windows::core::PCWSTR {
        debug_assert_eq!(self.buf[self.len], 0);
        windows::core::PCWSTR(self.buf.as_ptr())
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Constant-time-ish equality (length leak only).
    pub fn same_as(&self, other: &Secret) -> bool {
        self.len == other.len
            && self
                .as_slice()
                .iter()
                .zip(other.as_slice())
                .fold(0u16, |acc, (a, b)| acc | (a ^ b))
                == 0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        zero(&mut self.buf[..]);
        self.len = 0;
    }
}

/// Overwrite with zeros in a way the optimiser may not remove.
pub fn zero(buf: &mut [u16]) {
    for c in buf.iter_mut() {
        // SAFETY: `c` is a valid, aligned &mut u16.
        unsafe { std::ptr::write_volatile(c, 0) };
    }
    std::sync::atomic::compiler_fence(Ordering::SeqCst);
}

/// Console input mode to restore if Ctrl+C arrives while echo is off (`u32::MAX` = none).
static SAVED_MODE: AtomicU32 = AtomicU32::new(u32::MAX);

unsafe extern "system" fn restore_on_ctrl(_ctrl: u32) -> windows::core::BOOL {
    let mode = SAVED_MODE.load(Ordering::SeqCst);
    if mode != u32::MAX {
        // SAFETY: plain Win32 calls; failures are ignored (we are about to be terminated).
        unsafe {
            if let Ok(h) = GetStdHandle(STD_INPUT_HANDLE) {
                let _ = SetConsoleMode(h, CONSOLE_MODE(mode));
            }
        }
    }
    false.into() // let the default handler end the process
}

/// Restores the console mode and removes the Ctrl+C handler.
struct EchoGuard {
    handle: windows::Win32::Foundation::HANDLE,
    mode: CONSOLE_MODE,
}

impl Drop for EchoGuard {
    fn drop(&mut self) {
        // SAFETY: plain Win32 calls on our own console handle.
        unsafe {
            let _ = SetConsoleMode(self.handle, self.mode);
            let _ = SetConsoleCtrlHandler(Some(restore_on_ctrl), false);
        }
        SAVED_MODE.store(u32::MAX, Ordering::SeqCst);
    }
}

/// Read a line without echo from the console. Errors if stdin is not a console.
pub fn read_secret(prompt: &str) -> Result<Secret> {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    // SAFETY: no preconditions.
    let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) }.context("GetStdHandle")?;
    let mut mode = CONSOLE_MODE::default();
    // SAFETY: valid out pointer.
    unsafe { GetConsoleMode(handle, &mut mode) }
        .context("password input needs an interactive console (stdin is redirected)")?;
    SAVED_MODE.store(mode.0, Ordering::SeqCst);
    // SAFETY: valid handler function for the process lifetime.
    unsafe { SetConsoleCtrlHandler(Some(restore_on_ctrl), true) }
        .context("SetConsoleCtrlHandler")?;
    let _guard = EchoGuard { handle, mode };
    let quiet = (mode & !ENABLE_ECHO_INPUT) | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT;
    // SAFETY: valid console handle.
    unsafe { SetConsoleMode(handle, quiet) }.context("SetConsoleMode")?;

    let mut secret = Secret::new();
    let cap = MAX_SECRET + 2; // room for CR LF; one more slot stays 0 as terminator
    let mut filled = 0usize;
    let result = loop {
        let mut read = 0u32;
        // SAFETY: the buffer has `cap - filled` writable u16 slots after `filled`.
        let r = unsafe {
            ReadConsoleW(
                handle,
                secret.buf[filled..].as_mut_ptr().cast(),
                (cap - filled) as u32,
                &mut read,
                None,
            )
        };
        if let Err(e) = r {
            break Err(anyhow::Error::from(e).context("ReadConsoleW"));
        }
        if read == 0 {
            break Err(anyhow::anyhow!("input closed"));
        }
        let new = filled..filled + read as usize;
        filled = new.end;
        if let Some(end) = secret.buf[new].iter().position(|&c| c == 0x0D || c == 0x0A) {
            break Ok(filled - read as usize + end);
        }
        if filled >= cap {
            break Err(anyhow::anyhow!("longer than {MAX_SECRET} characters"));
        }
    };
    println!();
    // Wipe everything after the secret (CR LF and anything else that was read).
    zero(&mut secret.buf[result.as_ref().map_or(0, |&n| n)..]);
    match result {
        Ok(len) => {
            secret.len = len;
            Ok(secret)
        }
        Err(e) => {
            // SAFETY: valid console handle; drop whatever is left of an over-long line.
            unsafe {
                let _ = FlushConsoleInputBuffer(handle);
            }
            Err(e)
        }
    }
}

/// Read one line (echoed), trimmed.
pub fn read_line(prompt: &str) -> Result<String> {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line)? == 0 {
        bail!("input closed");
    }
    Ok(line.trim().to_owned())
}

/// `[y/N]` question; anything but y/yes/j/ja is no.
pub fn confirm(prompt: &str) -> Result<bool> {
    Ok(is_yes(&read_line(&format!("{prompt} [y/N] "))?))
}

fn is_yes(answer: &str) -> bool {
    matches!(
        answer.to_ascii_lowercase().as_str(),
        "y" | "yes" | "j" | "ja"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_compare_and_terminator() {
        let a = Secret::from_str_for_test("hunter2");
        let b = Secret::from_str_for_test("hunter2");
        let c = Secret::from_str_for_test("hunter3");
        let d = Secret::from_str_for_test("hunter");
        assert!(a.same_as(&b));
        assert!(!a.same_as(&c));
        assert!(!a.same_as(&d));
        assert_eq!(a.as_slice().len(), 7);
        assert!(!a.is_empty());
        // SAFETY: NUL-terminated by construction.
        assert_eq!(unsafe { a.as_pcwstr().to_string() }.unwrap(), "hunter2");
    }

    #[test]
    fn zero_wipes() {
        let mut v = [1u16, 2, 3];
        zero(&mut v);
        assert_eq!(v, [0, 0, 0]);
    }

    #[test]
    fn yes_answers() {
        assert!(is_yes("y") && is_yes("YES") && is_yes("j"));
        assert!(!is_yes("") && !is_yes("n") && !is_yes("yess"));
    }
}
