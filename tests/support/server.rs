//! Short-lived fake llama-server for launch, authentication and retry tests.
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

fn main() -> std::io::Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    let arg = |key: &str| args[args.iter().position(|s| s == key).unwrap() + 1].as_str();
    let slots = arg("--parallel");
    writeln!(
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&args[1])?,
        "{},{slots},{}",
        arg("-ngl"),
        arg("-c")
    )?;
    if args[2] == "fail_multi" && slots == "4" {
        std::process::exit(1);
    }
    let listener = TcpListener::bind(("127.0.0.1", arg("--port").parse().unwrap()))?;
    let expected = format!("Bearer {}", arg("--api-key"));
    for stream in listener.incoming() {
        let mut stream = stream?;
        let mut lines = BufReader::new(&stream).lines();
        let health = lines
            .next()
            .transpose()?
            .is_some_and(|s| s.starts_with("GET /health "));
        let mut authorized = false;
        for line in lines {
            let line = line?;
            if line.is_empty() {
                break;
            }
            if let Some((key, value)) = line.split_once(':') {
                authorized |= key.eq_ignore_ascii_case("authorization") && value.trim() == expected;
            }
        }
        let status = if health && authorized {
            "200 OK"
        } else {
            "403 Forbidden"
        };
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?;
    }
    Ok(())
}
