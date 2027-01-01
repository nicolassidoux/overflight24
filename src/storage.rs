//! The folder of the downloads, which are kept for the next runs.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};

use crate::http;
use crate::time::Day;

/// An index (airports, stations, tiles, releases) older than this is read again.
const INDEX_AGE: Duration = Duration::from_secs(24 * 3600);

pub struct Storage {
    folder: PathBuf,
}

impl Storage {
    pub fn open(folder: &Path) -> Result<Self> {
        // Whole, to tell where the downloads go.
        let folder = std::path::absolute(folder)?;
        fs::create_dir_all(&folder).with_context(|| folder.display().to_string())?;
        Ok(Self { folder })
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// A small text of the web, read again once a day.
    pub fn index(&self, name: &str, url: &str) -> Result<String> {
        let path = self.path("index").join(name);
        let age = fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok());
        if age.is_some_and(|age| age < INDEX_AGE) {
            return fs::read_to_string(&path).with_context(|| path.display().to_string());
        }
        let text = http::text(url)?;
        fs::create_dir_all(self.path("index"))?;
        let part = path.with_extension("part");
        fs::write(&part, &text)
            .and_then(|()| fs::rename(&part, &path))
            .with_context(|| path.display().to_string())?;
        Ok(text)
    }

    /// The folder of the archive of a day.
    pub fn day(&self, day: Day) -> PathBuf {
        self.path("adsb.lol").join(day.to_string())
    }

    pub fn check_free_space(&self, needed: u64) -> Result<()> {
        let free = free_space(&self.folder)?;
        if needed > free {
            let (needed, free) = (needed as f64 / 1e9, free as f64 / 1e9);
            bail!(
                "{}: {needed:.1} GB are needed, {free:.1} GB are free",
                self.folder.display()
            );
        }
        Ok(())
    }
}

#[cfg(unix)]
fn free_space(folder: &Path) -> Result<u64> {
    let output = std::process::Command::new("df")
        .arg("-Pk")
        .arg(folder)
        .output()
        .context("df")?;
    let text = String::from_utf8_lossy(&output.stdout);
    let blocks: Option<u64> = text
        .lines()
        .nth(1)
        .and_then(|line| line.split_whitespace().nth(3)?.parse().ok());
    Ok(
        blocks.with_context(|| format!("the free space of {} is not known", folder.display()))?
            * 1024,
    )
}

#[cfg(windows)]
fn free_space(folder: &Path) -> Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: `wide` ends with a zero and outlives the call; the pointers not needed are null, as allowed.
    let done = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if done == 0 {
        return Err(std::io::Error::last_os_error()).with_context(|| folder.display().to_string());
    }
    Ok(free)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::tests::{BODY, serve};

    #[test]
    fn a_text_of_the_web_is_read_again_once_a_day() {
        let folder =
            std::env::temp_dir().join(format!("overflight-storage-{}", std::process::id()));
        let storage = Storage::open(&folder).unwrap();
        assert_eq!(storage.folder(), folder);
        assert_eq!(storage.path("a"), folder.join("a"));
        assert_eq!(
            storage.day(Day(0)),
            folder.join("adsb.lol").join("1970-01-01")
        );
        let url = format!("{}file", serve());
        let read = || storage.index("list.csv", &url).unwrap();
        assert_eq!(read(), BODY);
        // As it was kept, as long as it is not a day old.
        let path = folder.join("index").join("list.csv");
        for (hours, expected) in [(0, "kept"), (23, "kept"), (25, BODY)] {
            fs::write(&path, "kept").unwrap();
            let then = SystemTime::now() - Duration::from_secs(hours * 3600);
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(then).unwrap();
            assert_eq!(read(), expected, "{hours}");
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), BODY);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_lack_of_space_is_told_before_the_downloads() {
        let storage = Storage::open(&std::env::temp_dir()).unwrap();
        storage.check_free_space(0).unwrap();
        let free = free_space(&std::env::temp_dir()).unwrap();
        // A disk of the tests has over a gigabyte, which kilobytes taken for bytes would not reach, and under an exabyte.
        assert!(
            (1_000_000_000..1_000_000_000_000_000_000).contains(&free),
            "{free}"
        );
        let error = storage
            .check_free_space(2_000_000_000_000_000_000)
            .unwrap_err();
        let error = error.to_string();
        assert!(error.contains(": 2000000000.0 GB are needed, "), "{error}");
        let told = error.split("needed, ").nth(1).unwrap();
        let told: f64 = told.trim_end_matches(" GB are free").parse().unwrap();
        // Others may write there meanwhile.
        assert!((told - free as f64 / 1e9).abs() < 5.0, "{error}");
    }
}
