//! `_vscode-open`: POST `{"file", "line", "focus"}` to the vscode-etc localhost RPC server.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use serde_json::json;

use crate::{expand_tilde, resolve_absolute_path};

pub fn run(args: &[String]) -> Result<i32, Box<dyn std::error::Error>> {
    let raw_file = args.first().map(String::as_str).unwrap_or("");
    let line: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let focus_arg = args.get(2).map(String::as_str).unwrap_or("0");
    let focus = matches!(focus_arg, "1" | "true");

    let port: u16 = match std::env::var("RGI_VSCODE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
    {
        Some(p) => p,
        None => return Ok(0),
    };

    let file = resolve_absolute_path(&expand_tilde(raw_file));
    post_open(port, &file, line, focus)?;
    Ok(0)
}

pub fn post_open(
    port: u16,
    file: &str,
    line: u64,
    focus: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let body = json!({
        "file": file,
        "line": line,
        "focus": focus,
    })
    .to_string();

    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let timeout = Duration::from_secs(2);
    let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    let request = format!(
        "POST /open HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n\
         {body}",
        body.len()
    );
    stream.write_all(request.as_bytes())?;
    stream.flush()?;

    let mut sink = [0u8; 512];
    while matches!(stream.read(&mut sink), Ok(n) if n > 0) {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn posts_json_with_boolean_focus() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let mut payloads = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut content_length = 0usize;
                let mut line = String::new();
                loop {
                    line.clear();
                    let n = reader.read_line(&mut line).unwrap();
                    if n == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = rest.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0u8; content_length];
                reader.read_exact(&mut body).unwrap();
                let val: serde_json::Value = serde_json::from_slice(&body).unwrap();
                payloads.push(val);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            }
            payloads
        });

        post_open(port, "/tmp/test.txt", 42, false).unwrap();
        post_open(port, "/tmp/test.txt", 42, true).unwrap();

        let payloads = server.join().unwrap();
        assert_eq!(payloads.len(), 2);
        assert_eq!(payloads[0]["file"], "/tmp/test.txt");
        assert_eq!(payloads[0]["line"], 42);
        assert_eq!(payloads[0]["focus"], serde_json::Value::Bool(false));
        assert_eq!(payloads[1]["focus"], serde_json::Value::Bool(true));
    }
}
