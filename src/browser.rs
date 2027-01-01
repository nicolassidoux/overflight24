//! Opens the page in the browser of the user.

use std::io::{Error, Result};
use std::path::Path;

/// Does not wait for the browser: that it could not show the page is not always known.
#[cfg(unix)]
pub fn open(page: &Path) -> Result<()> {
    use std::process::{Command, Stdio};
    // Whole: a path could begin with a dash.
    Command::new("xdg-open")
        .arg(std::path::absolute(page)?)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|error| Error::new(error.kind(), format!("xdg-open: {error}")))
}

#[cfg(windows)]
pub fn open(page: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let page = std::path::absolute(page)?;
    let wide: Vec<u16> = page.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` ends with a zero and outlives the call; the pointers not needed are null, as allowed.
    let done = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            null(),
            wide.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    // By its documentation, a value above 32 is a success.
    if done as usize <= 32 {
        return Err(Error::last_os_error());
    }
    Ok(())
}
