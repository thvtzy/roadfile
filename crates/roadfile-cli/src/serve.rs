//! A small static file server that behaves like GitHub Pages, for trying things out locally.

use crate::args::Args;
use crate::Failure;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

pub const HELP: &str = "\
Serves a folder like GitHub Pages does, on this computer only.

usage: roadfile serve <folder> [options]

  --port N       port to listen on (default 8080)
  --delay MS     wait this long before every answer, to imitate a slow connection (default 0)
  --mbit N       speed that all requests share, in Mbit/s; 0 means no limit (default 0)
  --log FILE     write one line per request: path, first byte, number of bytes, and how many
                 requests were open
";

struct Server {
    folder: PathBuf,
    delay: Duration,
    bits_per_second: f64,
    /// When the shared connection will have sent everything that is waiting.
    line_free: Mutex<Instant>,
    log: Option<Mutex<File>>,
    open: AtomicUsize,
}

pub fn run(words: &[String]) -> Result<(), Failure> {
    let args = Args::parse(words, &["--port", "--delay", "--mbit", "--log"], &[])?;
    let [folder] = args.positions(["<folder>"])?;
    let port: u16 = args.number("--port", 8080)?;
    let delay = args.number("--delay", 0)?;
    let mbit: f64 = args.number("--mbit", 0.0)?;
    if !mbit.is_finite() || mbit < 0.0 {
        return Err(Failure::Usage("--mbit cannot be negative".into()));
    }
    let folder = PathBuf::from(folder);
    if !folder.is_dir() {
        let message = format!("{} is not a folder", folder.display());
        return Err(Failure::Other(message));
    }
    let log = match args.text("--log") {
        None => None,
        Some(path) => {
            let file = File::create(path).map_err(|e| Failure::Other(format!("{path}: {e}")))?;
            Some(Mutex::new(file))
        }
    };
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| Failure::Other(format!("port {port}: {e}")))?;
    let server = Server {
        folder,
        delay: Duration::from_millis(delay),
        bits_per_second: mbit * 1e6,
        line_free: Mutex::new(Instant::now()),
        log,
        open: AtomicUsize::new(0),
    };
    println!("http://127.0.0.1:{port}/");
    std::thread::scope(|scope| {
        for stream in listener.incoming().flatten() {
            let server = &server;
            // An error only means that the browser hung up.
            scope.spawn(move || server.talk(stream).ok());
        }
    });
    Ok(())
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("webmanifest") => "application/manifest+json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("txt") => "text/plain; charset=utf-8",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// "bytes=5-9" and "bytes=5-" as first byte and end.
fn parse_range(value: &str, size: u64) -> Option<(u64, u64)> {
    let (first, last) = value.trim().strip_prefix("bytes=")?.split_once('-')?;
    let first = first.parse().ok()?;
    let end = match last {
        "" => size,
        last => size.min(last.parse::<u64>().ok()?.checked_add(1)?),
    };
    (first < end).then_some((first, end))
}

impl Server {
    fn talk(&self, stream: TcpStream) -> std::io::Result<()> {
        stream.set_nodelay(true)?;
        let mut reader = BufReader::new(stream);
        loop {
            let mut request = String::new();
            if reader.read_line(&mut request)? == 0 {
                return Ok(());
            }
            let mut range = None;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line)? == 0 {
                    return Ok(());
                }
                match line.split_once(':') {
                    Some((name, value)) if name.eq_ignore_ascii_case("range") => {
                        range = Some(value.to_string())
                    }
                    Some(_) => {}
                    None => break,
                }
            }
            let open = self.open.fetch_add(1, Ordering::SeqCst) + 1;
            sleep(self.delay);
            let sent = self.answer(reader.get_mut(), &request, range.as_deref(), open);
            self.open.fetch_sub(1, Ordering::SeqCst);
            sent?;
        }
    }

    fn answer(
        &self,
        out: &mut TcpStream,
        request: &str,
        range: Option<&str>,
        open: usize,
    ) -> std::io::Result<()> {
        let mut words = request.split(' ');
        let head_only = words.next() == Some("HEAD");
        let path = words.next().unwrap_or("/").split('?').next().unwrap_or("/");
        let path = if path.ends_with('/') {
            format!("{path}index.html")
        } else {
            path.to_string()
        };
        let common = "Access-Control-Allow-Origin: *\r\nCache-Control: max-age=600\r\nAccept-Ranges: bytes\r\n";
        let file = File::open(self.folder.join(path.trim_start_matches('/')));
        let file = file
            .ok()
            .filter(|f| !path.contains("..") && f.metadata().is_ok_and(|m| m.is_file()));
        let Some(mut file) = file else {
            return write!(
                out,
                "HTTP/1.1 404 Not Found\r\n{common}Content-Length: 0\r\n\r\n"
            );
        };
        let size = file.metadata()?.len();
        let (first, end) = match range {
            None => (0, size),
            Some(value) => match parse_range(value, size) {
                Some(range) => range,
                None => {
                    return write!(
                        out,
                        "HTTP/1.1 416 Range Not Satisfiable\r\n{common}Content-Range: bytes */{size}\r\nContent-Length: 0\r\n\r\n"
                    );
                }
            },
        };
        let status = match range {
            Some(_) => format!(
                "206 Partial Content\r\nContent-Range: bytes {first}-{}/{size}",
                end - 1
            ),
            None => "200 OK".into(),
        };
        write!(
            out,
            "HTTP/1.1 {status}\r\n{common}Content-Type: {}\r\nContent-Length: {}\r\n\r\n",
            content_type(&path),
            end - first
        )?;
        if let Some(log) = &self.log {
            writeln!(
                log.lock().unwrap(),
                "{path}\t{first}\t{}\t{open}",
                end - first
            )?;
        }
        if head_only {
            return Ok(());
        }
        file.seek(SeekFrom::Start(first))?;
        let mut left = (end - first) as usize;
        let mut buffer = [0; 4096];
        while left > 0 {
            let part = &mut buffer[..left.min(4096)];
            file.read_exact(part)?;
            self.wait_for_line(part.len());
            out.write_all(part)?;
            left -= part.len();
        }
        Ok(())
    }

    /// All requests share one connection of limited speed.
    fn wait_for_line(&self, bytes: usize) {
        if self.bits_per_second == 0.0 {
            return;
        }
        let ready = {
            let mut free = self.line_free.lock().unwrap();
            let time = Duration::from_secs_f64(bytes as f64 * 8.0 / self.bits_per_second);
            *free = (*free).max(Instant::now()) + time;
            *free
        };
        sleep(ready.saturating_duration_since(Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn ranges() {
        assert_eq!(parse_range(" bytes=0-9\r\n", 100), Some((0, 10)));
        assert_eq!(parse_range("bytes=90-500", 100), Some((90, 100)));
        assert_eq!(parse_range("bytes=90-", 100), Some((90, 100)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("bytes=9-3", 100), None);
        assert_eq!(parse_range("lines=1-2", 100), None);
    }
}
