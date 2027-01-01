//! Reading the web: small texts, sizes, and large files with their progress. The work is done by `curl`, which Windows
//! and Linux have.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

use crate::archive::Follower;

const ATTEMPTS: u32 = 5;
const REPORT: Duration = Duration::from_secs(10);

/// `curl`, quiet but for its errors, which gives up on a server silent for a minute.
fn curl(url: &str) -> Command {
    let mut curl = Command::new("curl");
    curl.args([
        "--silent",
        "--show-error",
        "--fail",
        "--location",
        "--user-agent",
        "overflight",
    ]);
    curl.args([
        "--connect-timeout",
        "30",
        "--speed-limit",
        "1",
        "--speed-time",
        "60",
        "--url",
        url,
    ]);
    curl
}

/// What `curl` writes, or `None` if there is no such file.
fn answer(curl: &mut Command, url: &str) -> Result<Option<String>> {
    let output = curl
        .args(["--retry", "4", "--write-out", "\n%{http_code}"])
        .output()
        .context("`curl` is needed")?;
    let text = String::from_utf8(output.stdout).with_context(|| format!("{url}: not a text"))?;
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", ""));
    match (output.status.success(), code) {
        (true, _) => Ok(Some(body.to_owned())),
        (false, "404") => Ok(None),
        (false, "403" | "429") if url.starts_with("https://api.github.com/") => {
            bail!("GitHub answers 60 questions an hour at most: try again in an hour")
        }
        _ => bail!("{url}: {}", String::from_utf8_lossy(&output.stderr).trim()),
    }
}

pub fn text(url: &str) -> Result<String> {
    text_if_any(url)?.with_context(|| format!("{url}: no such file"))
}

/// A small text, or `None` if there is no such file.
pub fn text_if_any(url: &str) -> Result<Option<String>> {
    answer(&mut curl(url), url)
}

/// The size of a file, or `None` if there is no such file.
pub fn size(url: &str) -> Result<Option<u64>> {
    let Some(headers) = answer(curl(url).arg("--head"), url)? else {
        return Ok(None);
    };
    // Each redirection has its own headers: the last ones are those of the file.
    let mut headers = headers.lines().filter_map(|line| line.split_once(':'));
    let length = headers.rfind(|(name, _)| name.eq_ignore_ascii_case("content-length"));
    let length = length.and_then(|(_, value)| value.trim().parse().ok());
    Ok(Some(
        length.with_context(|| format!("{url}: no size given"))?,
    ))
}

/// Downloads a file under a temporary name, and gives it its own once its size and its SHA-256 are right.
/// What an earlier attempt received is not asked again. The file goes by `follower`, if it is a part of an archive.
pub fn download(
    url: &str,
    path: &Path,
    size: u64,
    sha256: Option<&str>,
    mut follower: Option<&mut Follower>,
) -> Result<()> {
    let folder = path.parent().context("a file without a folder")?;
    fs::create_dir_all(folder).with_context(|| folder.display().to_string())?;
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = Path::new(&part);
    // Without a SHA-256, nothing would tell that the web has changed since an earlier run.
    if sha256.is_none() && part.exists() {
        fs::remove_file(part).with_context(|| part.display().to_string())?;
    }
    for attempt in 1.. {
        // Each attempt goes through the file from its beginning.
        let mut trial = follower.as_deref().cloned();
        match fetch(url, part, size, sha256, trial.as_mut()) {
            Ok(()) => {
                if let (Some(follower), Some(trial)) = (&mut follower, trial) {
                    **follower = trial;
                }
                break;
            }
            Err(error) if attempt == ATTEMPTS => return Err(error),
            Err(error) => eprintln!("  {error:#}; again in {} s", 5 << attempt),
        }
        std::thread::sleep(Duration::from_secs(5 << attempt));
    }
    fs::rename(part, path).with_context(|| path.display().to_string())
}

/// Receives what the file lacks. Its SHA-256 is computed on the way: read again afterwards, a day of positions took half a
/// minute more.
fn fetch(
    url: &str,
    part: &Path,
    size: u64,
    sha256: Option<&str>,
    mut follower: Option<&mut Follower>,
) -> Result<()> {
    let name = url.rsplit('/').next().unwrap_or(url);
    let named = || part.display().to_string();
    let mut file = File::options()
        .read(true)
        .append(true)
        .create(true)
        .open(part)
        .with_context(named)?;
    let (mut hash, mut block) = (Sha256::new(), vec![0; 1 << 20]);
    let mut see = |bytes: &[u8]| {
        if sha256.is_some() {
            hash.update(bytes);
        }
        if let Some(follower) = &mut follower {
            follower.follow(bytes);
        }
    };
    let mut received = 0;
    while let n @ 1.. = file.read(&mut block).with_context(named)? {
        see(&block[..n]);
        received += n as u64;
    }
    if received < size {
        let mut child = curl(url)
            .args(["--continue-at", &received.to_string()])
            .stdout(Stdio::piped())
            .spawn()
            .context("`curl` is needed")?;
        let mut stream = child.stdout.take().context("`curl` gives nothing")?;
        let (before, start, mut told) = (received, Instant::now(), Instant::now());
        let mut receive = || -> Result<()> {
            while let n @ 1.. = stream.read(&mut block).context("`curl`")? {
                file.write_all(&block[..n]).with_context(named)?;
                see(&block[..n]);
                received += n as u64;
                if told.elapsed() > REPORT {
                    told = Instant::now();
                    let speed = (received - before) as f64 / start.elapsed().as_secs_f64();
                    let left = size.saturating_sub(received) as f64 / speed / 60.0;
                    println!(
                        "  {name}: {} %, {:.1} MB/s, {left:.0} min left",
                        received * 100 / size,
                        speed / 1e6
                    );
                }
            }
            Ok(())
        };
        let done = receive();
        // Closed first: `curl` would wait for ever for what is not read.
        drop(stream);
        let status = child.wait()?;
        done?;
        if !status.success() {
            bail!("{name}: the download was cut");
        }
    }
    let wrong = if received != size {
        format!("{received} bytes received of {size}")
    } else if sha256.is_some_and(|expected| hex(&hash.finalize()) != expected) {
        "its SHA-256 is not the one announced".to_owned()
    } else {
        return Ok(());
    };
    // Closed first: Windows may keep the name of an open file.
    drop(file);
    fs::remove_file(part).with_context(named)?;
    bail!("{name}: {wrong}")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    /// The end of the line would tell a stream read as a text on Windows.
    pub const BODY: &str = "overfligh\n";
    const SHA256: &str = "c5df83c11eefca4d9ea3576a592fa1b1af9a20e316c644880291be70eb7bbff4";

    /// Answers the requests of `curl` with `BODY`, whole or from where it is asked.
    pub fn serve() -> String {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let lines = BufReader::new(stream.try_clone().unwrap())
                    .lines()
                    .map(Result::unwrap);
                let request: Vec<String> = lines.take_while(|line| !line.is_empty()).collect();
                let range = request.iter().find_map(|line| {
                    line.strip_prefix("Range: bytes=")?
                        .strip_suffix('-')?
                        .parse()
                        .ok()
                });
                let from: usize = range.unwrap_or(0);
                let (code, body) = match (request[0].contains("/file"), from) {
                    (false, _) if request[0].contains("/refused") => ("403 Forbidden", ""),
                    (false, _) => ("404 Not Found", ""),
                    (true, 0) => ("200 OK", BODY),
                    (true, _) => ("206 Partial Content", &BODY[from..]),
                };
                let range = format!(
                    "Content-Range: bytes {from}-{}/{}",
                    BODY.len() - 1,
                    BODY.len()
                );
                let head = format!(
                    "HTTP/1.1 {code}\r\nContent-Length: {}\r\n{range}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let body = if request[0].starts_with("HEAD") {
                    ""
                } else {
                    body
                };
                stream.write_all((head + body).as_bytes()).unwrap();
            }
        });
        url
    }

    #[test]
    fn a_missing_file_is_not_an_error() {
        let url = serve();
        assert_eq!(
            text_if_any(&format!("{url}file")).unwrap().as_deref(),
            Some(BODY)
        );
        assert_eq!(text_if_any(&format!("{url}none")).unwrap(), None);
        assert_eq!(size(&format!("{url}file")).unwrap(), Some(10));
        assert_eq!(size(&format!("{url}none")).unwrap(), None);
        assert!(text(&format!("{url}none")).is_err());
        assert!(text("http://127.0.0.1:1/").is_err());
    }

    #[test]
    fn only_a_whole_and_right_file_is_accepted() {
        let url = serve() + "file";
        let part =
            std::env::temp_dir().join(format!("overflight-test-{}.part", std::process::id()));
        fetch(&url, &part, 10, Some(SHA256), None).unwrap();
        assert_eq!(fs::read_to_string(&part).unwrap(), BODY);
        fs::write(&part, &BODY[..4]).unwrap();
        fetch(&url, &part, 10, Some(SHA256), None).unwrap();
        assert_eq!(fs::read_to_string(&part).unwrap(), BODY);
        // Received whole by an earlier run, it is not asked again: nobody would answer there.
        fetch("http://127.0.0.1:1/", &part, 10, Some(SHA256), None).unwrap();
        fs::write(&part, "0000").unwrap();
        assert!(fetch(&url, &part, 10, Some(SHA256), None).is_err() && !part.exists());
        assert!(fetch(&url, &part, 11, None, None).is_err() && !part.exists());
    }

    #[test]
    fn a_file_goes_by_once_whatever_its_attempts() {
        let url = serve() + "file";
        let path = std::env::temp_dir().join(format!("overflight-follow-{}", std::process::id()));
        let part = path.with_extension("part");
        let mut follower = Follower::default();
        // Begun by wrong bytes, which are refused; then resumed.
        for begun in ["0000", &BODY[..4]] {
            fs::write(&part, begun).unwrap();
            download(&url, &path, 10, Some(SHA256), Some(&mut follower)).unwrap();
        }
        let mut expected = Follower::default();
        expected.follow(BODY.repeat(2).as_bytes());
        assert_eq!(follower, expected);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_refusal_of_github_is_told_apart() {
        let url = serve() + "refused";
        let refused = |told: &str| answer(&mut curl(&url), told).unwrap_err().to_string();
        assert!(refused("https://api.github.com/x").contains("60 questions an hour"));
        assert!(!refused(&url).contains("60 questions an hour"));
    }

    #[test]
    fn a_file_without_a_sum_is_not_resumed() {
        let url = serve() + "file";
        let path = std::env::temp_dir().join(format!("overflight-whole-{}", std::process::id()));
        for begun in [false, true] {
            if begun {
                fs::write(path.with_extension("part"), "0000").unwrap();
            }
            download(&url, &path, 10, None, None).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), BODY);
            fs::remove_file(&path).unwrap();
        }
    }
}
