//! Every integration test of `lyrics` in one test program, one module per
//! former test file, so the crate links one test executable instead of 2.
//! Run them with `cargo nextest run` (one process per test); see `.config/nextest.toml`.
#![allow(
    clippy::print_stderr,
    clippy::print_stdout,
    reason = "tests report skips and measurements"
)]

mod bad_answers;
mod live;
mod lrclib;
mod tap;
mod word_timed;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

pub(crate) fn json_reply(status: u16, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// Runs a local HTTP/1.1 server for up to `requests` connections, passing each request line
/// to `answer` to obtain the raw response bytes (or `None` to stop).
pub(crate) fn serve(
    requests: usize,
    mut answer: impl FnMut(&str) -> Option<Vec<u8>> + Send + 'static,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local port");
    let addr = listener.local_addr().expect("local addr");
    std::thread::spawn(move || {
        for stream in listener.incoming().take(requests) {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let mut header = String::new();
            while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                header.clear();
            }
            let Some(bytes) = answer(&line) else {
                break;
            };
            let _ = stream.write_all(&bytes);
        }
    });
    format!("http://{addr}/")
}
