//! Downloads over https with the network functions of Windows, which know its proxy settings and
//! certificates.

use std::{
    ffi::c_void,
    net::Ipv4Addr,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use windows::{
    Win32::{Networking::WinHttp::*, Security::Cryptography::*},
    core::{HSTRING, PCWSTR, w},
};

struct Handle(*mut c_void);

// WinHTTP handles can be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self> {
        if raw.is_null() { Err(windows::core::Error::from_thread().into()) } else { Ok(Self(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// Where people who run a server can reach the makers of Backdrift. Wikimedia refuses many
/// downloads without this.
const CONTACT: &str = env!("CARGO_PKG_REPOSITORY");

fn session() -> Result<&'static Handle> {
    static SESSION: OnceLock<Option<Handle>> = OnceLock::new();
    let open = || unsafe {
        let name = format!("Backdrift/{} ({CONTACT})", env!("CARGO_PKG_VERSION"));
        let name = HSTRING::from(name);
        let proxy = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = Handle::new(WinHttpOpen(&name, proxy, None, None, 0)).ok()?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 20_000, 20_000).ok()?;
        Some(session)
    };
    SESSION.get_or_init(open).as_ref().context("Windows networking does not work")
}

#[derive(Debug, PartialEq)]
struct Address<'a> {
    secure: bool,
    host: &'a str,
    port: u16,
    path: &'a str,
}

fn split(url: &str) -> Option<Address<'_>> {
    let (scheme, rest) = url.split_once("://")?;
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    if url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return None;
    }
    let rest = rest.split('#').next()?;
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (place, path) = rest.split_at(end);
    let (host, port) = match place.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (place, if secure { 443 } else { 80 }),
    };
    // Names and passwords in an address mostly serve to mislead people.
    let good = !host.is_empty() && !host.contains(['@', ':', '[']) && !path.starts_with('?');
    good.then_some(Address { secure, host, port, path: if path.is_empty() { "/" } else { path } })
}

/// On this PC, where people try their own marketplace.
pub fn is_local(url: &str) -> bool {
    split(url).is_some_and(|address| matches!(address.host, "localhost" | "127.0.0.1"))
}

/// On this PC or in the network around it, such as the settings page of a router.
pub fn is_nearby(url: &str) -> bool {
    let Some(address) = split(url) else { return false };
    let host = address.host.trim_end_matches('.').to_ascii_lowercase();
    // Browsers and Windows also understand odd forms like `2130706433` and `0x7f.1`.
    let last = host.rsplit('.').next().unwrap_or_default();
    let is_number = last.starts_with(|c: char| c.is_ascii_digit());
    match host.parse::<Ipv4Addr>() {
        Ok(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.octets()[0] == 0,
        Err(_) => is_number || !host.contains('.') || matches!(last, "local" | "localhost"),
    }
}

/// Whether we are willing to download from here at all.
pub fn is_allowed(url: &str) -> bool {
    split(url).is_some_and(|address| address.secure) || is_local(url)
}

/// The server works, but does not give us the file.
#[derive(Debug)]
pub struct Refused {
    pub host: String,
    pub status: u32,
    /// How many seconds the server wants us to wait before we ask again.
    pub wait: Option<u32>,
}

impl Refused {
    /// Whether it may work in a moment.
    pub fn is_busy(&self) -> bool {
        matches!(self.status, 429 | 500..)
    }
}

impl std::error::Error for Refused {}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let Self { host, status, .. } = self;
        match status {
            404 | 410 => write!(f, "{host} does not have this file (error {status})"),
            429 | 503 => write!(f, "{host} is too busy right now. Try again in a minute"),
            _ => write!(f, "{host} answered with error {status}"),
        }
    }
}

/// Like `get`, but when the server is too busy, waits and asks again a few times.
pub fn get_patiently(
    url: &str,
    limit: u64,
    cancel: &AtomicBool,
    mut sink: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    for number in 1..6 {
        // A refusal comes before the first piece, so nothing arrives twice.
        let result = get(url, limit, cancel, &mut sink);
        let refused = result.as_ref().err().and_then(|error| error.downcast_ref::<Refused>());
        match refused {
            Some(refused) if refused.is_busy() => {
                // Longer than this is for the user to decide.
                let seconds = refused.wait.unwrap_or(0).max(number);
                if seconds > 15 {
                    return result;
                }
                pause(Duration::from_secs(seconds.into()), cancel)?;
            }
            _ => return result,
        }
    }
    get(url, limit, cancel, sink)
}

/// Waits, unless `cancel` is set.
pub fn pause(time: Duration, cancel: &AtomicBool) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < time {
        std::thread::sleep(Duration::from_millis(50).min(time));
        ensure!(!cancel.load(Ordering::Relaxed), "cancelled");
    }
    Ok(())
}

/// Passes the file on in pieces. Stops when it is larger than `limit`, or when `cancel` is set.
pub fn get(
    url: &str,
    limit: u64,
    cancel: &AtomicBool,
    mut sink: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let address = split(url).filter(|_| is_allowed(url));
    let address = address.with_context(|| format!("{url} is not an https address"))?;
    let explain = |error: windows::core::Error| explain(error, address.host);
    unsafe {
        let host = HSTRING::from(address.host);
        let connection = Handle::new(WinHttpConnect(session()?.0, &host, address.port, 0))?;
        let flags =
            if address.secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let path = HSTRING::from(address.path);
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &path,
            None,
            None,
            std::ptr::null(),
            flags,
        ))?;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&WINHTTP_DISABLE_COOKIES.to_ne_bytes()),
        )?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(explain)?;
        // Follows redirects, but never from https to http.
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(explain)?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&raw mut status as _),
            &mut size,
            std::ptr::null_mut(),
        )?;
        if status != 200 {
            // Windows only gives this one as text. It can also be a date, which nobody uses.
            let (mut text, mut size) = ([0u16; 16], 32u32);
            let wait = WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_RETRY_AFTER,
                PCWSTR::null(),
                Some(text.as_mut_ptr() as _),
                &mut size,
                std::ptr::null_mut(),
            )
            .ok()
            .and_then(|()| {
                String::from_utf16_lossy(&text[..size as usize / 2]).trim().parse().ok()
            });
            bail!(Refused { host: address.host.to_string(), status, wait });
        }
        let (mut length, mut size) = (0u64, 8u32);
        let has_length = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER64,
            PCWSTR::null(),
            Some(&raw mut length as _),
            &mut size,
            std::ptr::null_mut(),
        )
        .is_ok();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut total = 0;
        loop {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let mut read = 0;
            WinHttpReadData(request.0, buffer.as_mut_ptr() as _, buffer.len() as u32, &mut read)
                .map_err(explain)?;
            if read == 0 {
                if has_length && total != length {
                    bail!("the connection to {} stopped too early", address.host);
                }
                return Ok(());
            }
            total += read as u64;
            if total > limit {
                bail!("the file is larger than it should be");
            }
            sink(&buffer[..read as usize])?;
        }
    }
}

fn explain(error: windows::core::Error, host: &str) -> anyhow::Error {
    let code = error.code().0 as u32 & 0xFFFF;
    match code {
        ERROR_WINHTTP_NAME_NOT_RESOLVED | ERROR_WINHTTP_CANNOT_CONNECT => {
            anyhow::anyhow!("{host} cannot be reached. Check the address and your connection")
        }
        ERROR_WINHTTP_TIMEOUT => anyhow::anyhow!("{host} takes too long to answer"),
        ERROR_WINHTTP_SECURE_FAILURE => {
            anyhow::anyhow!("the connection to {host} is not secure, so it was stopped")
        }
        _ => anyhow::anyhow!("the connection to {host} failed (error {code})"),
    }
}

/// Calculates a SHA-256 checksum.
pub struct Checksum(BCRYPT_HASH_HANDLE);

impl Checksum {
    pub fn new() -> Result<Self> {
        let mut hash = BCRYPT_HASH_HANDLE::default();
        unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut hash, None, None, 0).ok()? };
        Ok(Self(hash))
    }

    pub fn add(&mut self, bytes: &[u8]) -> Result<()> {
        unsafe { BCryptHashData(self.0, bytes, 0).ok()? };
        Ok(())
    }

    pub fn finish(self) -> Result<String> {
        let mut result = [0u8; 32];
        unsafe { BCryptFinishHash(self.0, &mut result, 0).ok()? };
        Ok(result.iter().map(|byte| format!("{byte:02x}")).collect())
    }
}

impl Drop for Checksum {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyHash(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    #[test]
    fn addresses_are_split() {
        let address = split("https://example.com/a/b.json?x=1#top").unwrap();
        let expected =
            Address { secure: true, host: "example.com", port: 443, path: "/a/b.json?x=1" };
        assert_eq!(address, expected);
        assert_eq!(split("http://localhost:8080").unwrap().port, 8080);
    }

    #[test]
    fn only_secure_or_local_addresses_are_allowed() {
        assert!(is_allowed("https://example.com/x"));
        assert!(is_allowed("http://127.0.0.1:80/x"));
        for bad in [
            "http://example.com/x",
            "http://localhost.example.com/x",
            "http://localhost@example.com/x",
            "https://user:password@example.com/x",
            "file:///C:/x",
            "ftp://example.com/x",
            "https://exa mple.com/",
            "https://",
            "example.com",
        ] {
            assert!(!is_allowed(bad), "{bad}");
        }
    }

    #[test]
    fn places_near_this_pc_are_recognised() {
        for near in ["localhost", "127.0.0.2", "192.168.1.1", "10.0.0.1", "router", "tv.local", "0"]
        {
            assert!(is_nearby(&format!("https://{near}/x")), "{near}");
        }
        for near in ["2130706433", "0x7f.1", "169.254.1.1", "a.localhost.", "0.0.0.0"] {
            assert!(is_nearby(&format!("https://{near}/x")), "{near}");
        }
        for far in ["example.com", "8.8.8.8", "upload.wikimedia.org", "1.example.com"] {
            assert!(!is_nearby(&format!("https://{far}/x")), "{far}");
        }
    }

    /// Answers every request with the same text, and returns its address.
    fn serve(answer: &'static str) -> String {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/file", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut client in server.incoming().map_while(Result::ok) {
                let _ = client.read(&mut [0; 4096]);
                let _ = client.write_all(answer.as_bytes());
            }
        });
        address
    }

    fn fetch(url: &str, limit: u64) -> Result<Vec<u8>> {
        let mut content = Vec::new();
        get(url, limit, &AtomicBool::new(false), |bytes| {
            content.extend_from_slice(bytes);
            Ok(())
        })?;
        Ok(content)
    }

    #[test]
    fn only_whole_files_of_the_right_size_are_accepted() {
        let good = serve("HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello");
        assert_eq!(fetch(&good, 5).unwrap(), b"hello");
        assert!(fetch(&good, 4).unwrap_err().to_string().contains("larger"));
        let short = serve("HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\nhello");
        assert!(fetch(&short, 100).is_err());
    }

    #[test]
    fn refusals_say_how_long_to_wait() {
        let busy = serve(
            "HTTP/1.1 429 Slow down\r\nRetry-After: 7\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        let error = fetch(&busy, 5).unwrap_err();
        let refused = error.downcast_ref::<Refused>().unwrap();
        assert_eq!((refused.status, refused.wait), (429, Some(7)));
        assert!(refused.is_busy());
    }

    #[test]
    fn checksums_are_right() {
        let mut sum = Checksum::new().unwrap();
        sum.add(b"a").unwrap();
        sum.add(b"bc").unwrap();
        let known = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sum.finish().unwrap(), known);
    }
}
