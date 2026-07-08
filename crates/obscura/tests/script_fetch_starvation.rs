//! One hung <script src> fetch must not starve the rest of the page's
//! scripts. The fetch phase used to collect() all script fetches against the
//! full script deadline: a single black-holed request timed out the whole
//! collect, discarded every script that DID fetch, and left the execute loop
//! past its deadline so inline scripts were skipped too. The page rendered as
//! a static shell with no JS error (the quotes.toscrape.com/js/ symptom when
//! a middlebox tarpits the jQuery request).

use std::io::{Read, Write};

/// Minimal HTTP/1.1 server, one thread per connection so the tarpitted
/// /hang.js request cannot block the /fast.js response.
fn spawn_tarpit_server() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for incoming in listener.incoming() {
            let mut s = match incoming {
                Ok(s) => s,
                Err(_) => continue,
            };
            std::thread::spawn(move || {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let req = std::str::from_utf8(&buf).unwrap_or("");
                let path = req.split_whitespace().nth(1).unwrap_or("/");
                if path.starts_with("/hang.js") {
                    // Black hole: never answer within any script deadline.
                    std::thread::sleep(std::time::Duration::from_secs(60));
                    return;
                }
                let (ct, body) = if path.starts_with("/fast.js") {
                    ("application/javascript", "window.__fast = 'FAST';".to_string())
                } else {
                    (
                        "text/html",
                        concat!(
                            "<html><body><h1>Shell</h1>",
                            "<script src=\"/hang.js\"></script>",
                            "<script src=\"/fast.js\"></script>",
                            "<script>document.write('<div id=\"r\">' + (window.__fast || 'MISSING') + ':INLINE</div>');</script>",
                            "</body></html>"
                        )
                        .to_string(),
                    )
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    ct,
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes());
                let _ = s.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    format!("http://{}", addr)
}

#[tokio::test]
async fn hung_script_fetch_does_not_starve_other_scripts() {
    std::env::set_var("OBSCURA_ALLOW_PRIVATE_NETWORK", "1");
    // Small budget so the test completes quickly. The fetch phase reserves a
    // slice of this for execution, which is what the test locks in.
    std::env::set_var("OBSCURA_SCRIPT_DEADLINE_MS", "3000");
    let base = spawn_tarpit_server();

    let browser = obscura::Browser::new().unwrap();
    let mut page = browser.new_page().await.unwrap();
    page.goto(&base).await.unwrap();

    let content = page.content();
    assert!(
        content.contains("FAST:INLINE"),
        "a hung sibling fetch starved the fetched + inline scripts, got: {}",
        content
    );
}
