//! Temporary file capabilities served by the existing MCP HTTP listener.
use super::workspace_io::{self, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, OnceLock,
    },
};

struct Export {
    snapshot: PathBuf,
    root: PathBuf,
    name: String,
    size: u64,
    hash: String,
    expires: u64,
    active: AtomicBool,
}
impl Drop for Export {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.snapshot);
    }
}
fn exports() -> &'static Mutex<HashMap<String, Arc<Export>>> {
    static E: OnceLock<Mutex<HashMap<String, Arc<Export>>>> = OnceLock::new();
    E.get_or_init(Default::default)
}
pub fn expire() {
    if let Ok(mut e) = exports().lock() {
        e.retain(|_, v| {
            let keep = v.expires > workspace_io::timestamp();
            if !keep {
                v.active.store(false, Ordering::Release);
            }
            keep
        });
    }
}
pub struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Ok(mut e) = exports().lock() {
            for v in e.values() {
                v.active.store(false, Ordering::Release);
            }
            e.clear();
        }
    }
}
fn secret() -> Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|_| "secure random source unavailable")?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
fn public_origin() -> Result<String> {
    let value = std::env::var("CHATGPT_USE_PUBLIC_URL").unwrap_or_default();
    validate_origin(&value)
}
fn validate_origin(value: &str) -> Result<String> {
    let error =
        "Public URL is not configured. Set CHATGPT_USE_PUBLIC_URL or start the supported tunnel.";
    let value = value.trim_end_matches('/');
    let authority = value.strip_prefix("https://").ok_or(error)?;
    let mut parts = authority.split(':');
    let host = parts.next().unwrap_or_default();
    let port = parts.next();
    if parts.next().is_some()
        || port.is_some_and(|s| s.parse::<u16>().map_or(true, |p| p == 0))
        || !host.contains('.')
        || host.len() > 253
        || host.parse::<std::net::IpAddr>().is_ok()
        || host.to_ascii_lowercase().ends_with(".localhost")
        || host.to_ascii_lowercase().ends_with(".local")
        || !host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err(error.into());
    }
    Ok(value.into())
}
fn plain(p: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = p.to_string_lossy();
        if let Some(s) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{s}"));
        }
        if let Some(s) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(s);
        }
    }
    p.to_path_buf()
}
fn source(root: &Path, name: &str) -> Result<PathBuf> {
    let p = Path::new(name);
    if !p.is_absolute() {
        return workspace_io::path(root, name);
    }
    for base in std::iter::once(root.to_path_buf())
        .chain(super::extended::ROOTS.get().cloned().unwrap_or_default())
    {
        let base = plain(&base.canonicalize().map_err(|e| e.to_string())?);
        if let Ok(rel) = plain(p).strip_prefix(&base) {
            return workspace_io::path(&base, &rel.to_string_lossy());
        }
    }
    Err("path is outside workspace and allowed roots".into())
}
fn metadata(id: &str, e: &Export) -> Value {
    json!({"id":id,"export_id":id,"name":e.name,"size":e.size,"sha256":e.hash,"expires_at":iso_time(e.expires),"active":e.active.load(Ordering::Acquire)})
}
// Gregorian civil date from Unix days; export timestamps are always UTC.
fn iso_time(seconds: u64) -> String {
    let days = (seconds / 86400) as i64 + 719468;
    let era = days / 146097;
    let doe = days - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}
pub fn execute(name: &str, a: &Value, root: &Path) -> Result<Value> {
    expire();
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    if name == "list_exports" {
        return Ok(
            json!({"exports":exports().lock().map_err(|_|"export lock")?.iter().filter(|(_,e)|e.root==root).map(|(id,e)|metadata(id,e)).collect::<Vec<_>>() }),
        );
    }
    if name == "revoke_export" {
        let id = a["export_id"].as_str().ok_or("export_id required")?;
        let mut all = exports().lock().map_err(|_| "export lock")?;
        let found = all.get(id).is_some_and(|e| e.root == root);
        if found {
            if let Some(e) = all.remove(id) {
                e.active.store(false, Ordering::Release);
            }
        }
        return Ok(json!({"revoked":found}));
    }
    let origin = public_origin()?;
    let ttl = a
        .get("ttl_seconds")
        .map_or(Some(3600), Value::as_u64)
        .filter(|n| (1..=86400).contains(n))
        .ok_or("ttl_seconds must be 1..86400")?;
    let max = match std::env::var("CHATGPT_USE_EXPORT_MAX_BYTES") {
        Ok(v) => v
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("invalid CHATGPT_USE_EXPORT_MAX_BYTES")?,
        Err(_) => 10 * 1024 * 1024 * 1024,
    };
    let p = source(&root, a["path"].as_str().ok_or("path required")?)?;
    let mut input = File::open(&p).map_err(|_| "cannot open export source")?;
    let before = input
        .metadata()
        .map_err(|_| "cannot inspect export source")?;
    if !before.is_file() || before.len() > max {
        return Err("regular file required within CHATGPT_USE_EXPORT_MAX_BYTES".into());
    }
    if exports().lock().map_err(|_| "export lock")?.len() >= 32 {
        return Err("32 active exports; revoke or wait for expiration".into());
    }
    let token = secret()?;
    let filename = p
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("UTF-8 filename required")?
        .to_string();
    let snapshot = std::env::temp_dir().join(format!("chatgpt-use-export-{}", secret()?));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options
        .open(&snapshot)
        .map_err(|_| "cannot create export snapshot")?;
    let mut e = Export {
        snapshot,
        root,
        name: filename,
        size: 0,
        hash: String::new(),
        expires: workspace_io::timestamp() + ttl,
        active: AtomicBool::new(true),
    };
    let result = (|| {
        let mut hash = Sha256::new();
        let mut b = [0u8; 65536];
        loop {
            let n = input
                .read(&mut b)
                .map_err(|_| "cannot read export source")?;
            if n == 0 {
                break;
            }
            e.size += n as u64;
            if e.size > max {
                return Err("export exceeds configured byte limit");
            }
            hash.update(&b[..n]);
            out.write_all(&b[..n])
                .map_err(|_| "cannot write export snapshot")?;
        }
        let after = input
            .metadata()
            .map_err(|_| "cannot inspect export source")?;
        if before.len() != e.size || before.modified().ok() != after.modified().ok() {
            return Err("source changed during export; retry");
        }
        e.hash = format!("{:x}", hash.finalize());
        Ok(())
    })();
    drop(out);
    result.map_err(str::to_string)?;
    e.expires = workspace_io::timestamp() + ttl;
    let mut result = metadata(&token, &e);
    result["success"] = json!(true);
    result["download_url"] = json!(format!("{origin}/files/{token}/{}", encode(&e.name)));
    exports()
        .lock()
        .map_err(|_| "export lock")?
        .insert(token, Arc::new(e));
    Ok(result)
}
fn mime(name: &str) -> &'static str {
    match name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "txt" | "log" => "text/plain; charset=utf-8",
        "zip" => "application/zip",
        "apk" => "application/vnd.android.package-archive",
        "pdf" => "application/pdf",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "html" => "text/html; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        _ => "application/octet-stream",
    }
}
fn range(value: &str, size: u64) -> Option<(u64, u64)> {
    let (a, b) = value.strip_prefix("bytes=")?.split_once('-')?;
    if size == 0 {
        return None;
    }
    if a.is_empty() {
        let suffix = b.parse::<u64>().ok()?.min(size);
        return (suffix > 0).then_some((size - suffix, size - 1));
    }
    let start = a.parse::<u64>().ok()?;
    let end = if b.is_empty() {
        size - 1
    } else {
        b.parse::<u64>().ok()?.min(size - 1)
    };
    (start <= end && start < size).then_some((start, end))
}
struct Download {
    file: File,
    export: Arc<Export>,
}
impl Read for Download {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        if !self.export.active.load(Ordering::Acquire)
            || self.export.expires <= workspace_io::timestamp()
        {
            return Err(std::io::Error::other("export no longer active"));
        }
        let count = b.len().min(65536);
        self.file.read(&mut b[..count])
    }
}
static DOWNLOADS: AtomicUsize = AtomicUsize::new(0);
fn header(name: &str, value: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name, value).expect("ASCII HTTP header")
}
pub fn serve(request: tiny_http::Request) {
    expire();
    let pieces: Vec<_> = request.url().split('/').collect();
    let e = if pieces.len() == 4 && pieces[1] == "files" {
        exports().lock().ok().and_then(|all| {
            all.get(pieces[2])
                .filter(|e| pieces[3] == encode(&e.name))
                .cloned()
        })
    } else {
        None
    };
    let Some(e) = e else {
        let _ = request.respond(tiny_http::Response::empty(404));
        return;
    };
    if !matches!(request.method().as_str(), "GET" | "HEAD") {
        let _ = request.respond(tiny_http::Response::empty(405));
        return;
    }
    let mut current = DOWNLOADS.load(Ordering::Acquire);
    loop {
        if current >= 8 {
            let _ = request.respond(tiny_http::Response::empty(503));
            return;
        }
        match DOWNLOADS.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break,
            Err(observed) => current = observed,
        }
    }
    std::thread::spawn(move || {
        struct Slot;
        impl Drop for Slot {
            fn drop(&mut self) {
                DOWNLOADS.fetch_sub(1, Ordering::AcqRel);
            }
        }
        let _slot = Slot;
        let mut file = match File::open(&e.snapshot) {
            Ok(f) => f,
            Err(_) => {
                let _ = request.respond(tiny_http::Response::empty(404));
                return;
            }
        };
        let mut status = 200;
        let mut start = 0;
        let mut length = e.size;
        let mut headers = vec![
            header("Content-Type", mime(&e.name)),
            header(
                "Content-Disposition",
                &format!(
                    "attachment; filename=\"{}\"; filename*=UTF-8''{}",
                    e.name
                        .chars()
                        .map(|c| if c.is_ascii_alphanumeric() || " ._-".contains(c) {
                            c
                        } else {
                            '_'
                        })
                        .collect::<String>(),
                    encode(&e.name)
                ),
            ),
            header("Cache-Control", "no-store"),
            header("Referrer-Policy", "no-referrer"),
            header("X-Content-Type-Options", "nosniff"),
            header("Accept-Ranges", "bytes"),
        ];
        if let Some(r) = request.headers().iter().find(|h| h.field.equiv("Range")) {
            match range(r.value.as_str(), e.size) {
                Some((a, b)) => {
                    status = 206;
                    start = a;
                    length = b - a + 1;
                    headers.push(header(
                        "Content-Range",
                        &format!("bytes {a}-{b}/{}", e.size),
                    ));
                }
                None => {
                    let _ = request.respond(
                        tiny_http::Response::empty(416)
                            .with_header(header("Content-Range", &format!("bytes */{}", e.size))),
                    );
                    return;
                }
            }
        }
        if file.seek(SeekFrom::Start(start)).is_err() {
            let _ = request.respond(tiny_http::Response::empty(500));
            return;
        }
        let Ok(length_usize) = usize::try_from(length) else {
            let _ = request.respond(tiny_http::Response::empty(500));
            return;
        };
        let reader = Download { file, export: e }.take(length);
        let _ = request.respond(
            tiny_http::Response::new(
                tiny_http::StatusCode(status),
                headers,
                reader,
                Some(length_usize),
                None,
            )
            .with_chunked_threshold(usize::MAX),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamps_and_stream_revocation() {
        assert_eq!(iso_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_time(1709251199), "2024-02-29T23:59:59Z");
        let snapshot =
            std::env::temp_dir().join(format!("chatgpt-use-export-{}", secret().unwrap()));
        fs::write(&snapshot, b"snapshot").unwrap();
        let e = Arc::new(Export {
            snapshot: snapshot.clone(),
            root: PathBuf::new(),
            name: "test".into(),
            size: 8,
            hash: String::new(),
            expires: workspace_io::timestamp() + 60,
            active: AtomicBool::new(true),
        });
        let mut reader = Download {
            file: File::open(&snapshot).unwrap(),
            export: e.clone(),
        };
        assert_eq!(reader.read(&mut [0; 1]).unwrap(), 1);
        e.active.store(false, Ordering::Release);
        assert!(reader.read(&mut [0; 1]).is_err());
        drop(reader);
        drop(e);
        assert!(!snapshot.exists());
    }
    #[test]
    fn origins_and_ranges() {
        for bad in [
            "",
            "http://example.com",
            "https://localhost",
            "https://test.LOCALHOST",
            "https://127.0.0.1",
            "https://example.com/path",
            "https://a@b.com",
            "https://x.com?x",
            "https://x.com\r\n",
        ] {
            assert!(validate_origin(bad).is_err(), "{bad}");
        }
        assert_eq!(
            validate_origin("https://example.com/").unwrap(),
            "https://example.com"
        );
        assert_eq!(range("bytes=2-4", 10), Some((2, 4)));
        assert_eq!(range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(range("bytes=8-", 10), Some((8, 9)));
        assert_eq!(range("bytes=10-", 10), None);
        assert_eq!(range("bytes=0-1,3-4", 10), None);
        assert_eq!(range("bytes=-0", 10), None);
    }
    #[test]
    fn encoded_names() {
        assert_eq!(encode("a b#.zip"), "a%20b%23.zip");
        assert!(encode("ملف.zip").starts_with('%'));
        assert_eq!(mime("FILE.ZIP"), "application/zip");
    }
}
