use std::{
    io::{Read, Write},
    net::TcpStream,
    time::{Duration, Instant},
};

const PAGE: &[u8] = include_bytes!("pairing.html");
// Build Android first: the signed APK is embedded in the engine, then bundled into the EXE.
const APK: &[u8] = include_bytes!("../KaraokeMic.apk");
const MAX_HEADER: usize = 8192;

pub(super) fn serve(mut stream: TcpStream, key: &[u8; 32], feed: &super::media::Feed) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut header = [0u8; MAX_HEADER];
    let mut used = 0;
    let end = loop {
        if let Some(end) = header[..used].windows(4).position(|v| v == b"\r\n\r\n") {
            break end;
        }
        if used == header.len() {
            let _ = response(
                &mut stream,
                "431 Request Header Fields Too Large",
                "text/plain",
                b"",
                false,
                false,
            );
            return;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return;
        };
        if remaining.is_zero() || stream.set_read_timeout(Some(remaining)).is_err() {
            return;
        }
        match stream.read(&mut header[used..]) {
            Ok(0) | Err(_) => return,
            Ok(n) => used += n,
        }
    };
    let Ok(text) = std::str::from_utf8(&header[..end]) else {
        return;
    };
    let mut lines = text.split("\r\n");
    let mut parts = lines.next().unwrap_or_default().split_ascii_whitespace();
    let (Some(method), Some(path), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        let _ = response(
            &mut stream,
            "400 Bad Request",
            "text/plain",
            b"",
            false,
            false,
        );
        return;
    };
    let head = method == "HEAD";
    if !matches!(method, "GET" | "HEAD") || !matches!(version, "HTTP/1.0" | "HTTP/1.1") {
        let _ = response(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain",
            b"",
            head,
            false,
        );
        return;
    }
    // Only serve the exact private endpoint advertised in the QR (no DNS rebinding).
    let local = stream.local_addr().ok().map(|a| a.to_string());
    let mut hosts = lines.filter_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("host").then_some(value.trim())
    });
    if hosts.next() != local.as_deref() || hosts.next().is_some() || local.is_none() {
        let _ = response(&mut stream, "403 Forbidden", "text/plain", b"", head, false);
        return;
    }
    if path.starts_with("/media/") {
        if let Some(body) = super::media::response(path, key, feed) {
            let _ = response(
                &mut stream,
                "200 OK",
                "application/octet-stream",
                &body,
                head,
                false,
            );
        } else {
            let _ = response(&mut stream, "403 Forbidden", "text/plain", b"", head, false);
        }
        return;
    }
    let (status, mime, body, apk) = match path {
        "/" | "/join" => ("200 OK", "text/html; charset=utf-8", PAGE, false),
        "/KaraokeMic.apk" => (
            "200 OK",
            "application/vnd.android.package-archive",
            APK,
            true,
        ),
        _ => (
            "404 Not Found",
            "text/plain; charset=utf-8",
            &b"Not found"[..],
            false,
        ),
    };
    let _ = response(&mut stream, status, mime, body, head, apk);
}

fn response(
    stream: &mut TcpStream,
    status: &str,
    mime: &str,
    body: &[u8],
    head: bool,
    apk: bool,
) -> std::io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut header = Vec::with_capacity(512);
    write!(header, "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'\r\n", body.len())?;
    if apk {
        write!(
            header,
            "Content-Disposition: attachment; filename=\"KaraokeMic.apk\"\r\n"
        )?;
    }
    header.extend_from_slice(b"\r\n");
    write_until(stream, &header, deadline)?;
    if !head {
        write_until(stream, body, deadline)?;
    }
    Ok(())
}
fn write_until(stream: &mut TcpStream, mut bytes: &[u8], deadline: Instant) -> std::io::Result<()> {
    while !bytes.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        stream.set_write_timeout(Some(remaining))?;
        match stream.write(bytes) {
            Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    fn request(method: &str, path: &str, good_host: bool) -> Vec<u8> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            serve(listener.accept().unwrap().0, &[0; 32], &Default::default())
        });
        let mut client = TcpStream::connect(addr).unwrap();
        let host = if good_host {
            addr.to_string()
        } else {
            "external.example".into()
        };
        write!(client, "{method} {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut output = Vec::new();
        client.read_to_end(&mut output).unwrap();
        worker.join().unwrap();
        output
    }
    fn split(output: &[u8]) -> (&str, &[u8]) {
        let i = output.windows(4).position(|b| b == b"\r\n\r\n").unwrap();
        (std::str::from_utf8(&output[..i]).unwrap(), &output[i + 4..])
    }
    #[test]
    fn expired_response_deadline_writes_nothing() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        assert_eq!(
            write_until(&mut server, b"late", Instant::now())
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::TimedOut
        );
        drop(server);
        let mut received = Vec::new();
        client.read_to_end(&mut received).unwrap();
        assert!(received.is_empty());
    }
    #[test]
    fn embedded_apk_exact_bytes() {
        let out = request("GET", "/KaraokeMic.apk", true);
        let (header, body) = split(&out);
        assert!(header.starts_with("HTTP/1.1 200 OK"));
        assert!(header.contains("application/vnd.android.package-archive"));
        assert!(header.contains(&format!("Content-Length: {}", APK.len())));
        assert_eq!(body, APK);
        assert!(body.starts_with(b"PK"));
    }
    #[test]
    fn landing_and_http_guards() {
        let out = request("GET", "/join", true);
        let (header, body) = split(&out);
        assert!(header.contains("Referrer-Policy: no-referrer"));
        assert_eq!(body, PAGE);
        assert!(std::str::from_utf8(body)
            .unwrap()
            .contains("S.browser_fallback_url"));
        let head = request("HEAD", "/KaraokeMic.apk", true);
        assert!(split(&head).1.is_empty());
        assert!(request("GET", "/../Cargo.toml", true).starts_with(b"HTTP/1.1 404"));
        assert!(request("GET", "/join", false).starts_with(b"HTTP/1.1 403"));
        assert!(request("POST", "/join", true).starts_with(b"HTTP/1.1 405"));
    }
}
