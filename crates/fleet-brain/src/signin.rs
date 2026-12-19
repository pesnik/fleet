//! Sign in in the browser and get a key for Fleet alone, which the person can
//! take back at the provider. OAuth with PKCE: nothing secret goes through the
//! browser, and only this computer can finish it.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::provider::SignIn;
use crate::wire::key_for;

/// Time to make an account, if need be.
const PATIENCE: Duration = Duration::from_secs(300);

fn random() -> Result<String> {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(b))
}

/// `open`: shows a page in the person's browser.
pub fn sign_in(at: &SignIn, open: impl FnOnce(&str) -> Result<()>) -> Result<String> {
    let here = TcpListener::bind("127.0.0.1:0")?;
    here.set_nonblocking(true)?;
    let (verifier, state) = (random()?, random()?);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let port = here.local_addr()?.port();
    open(&format!(
        "{}?callback_url=http%3A%2F%2Flocalhost%3A{port}%2Fcallback&code_challenge={challenge}\
         &code_challenge_method=S256&state={state}&key_label=Fleet",
        at.page
    ))?;
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end {
        match here.accept() {
            Ok((c, _)) => {
                if let Some(code) = answer(c, &state) {
                    return key_for(
                        at.keys,
                        &json!({"code": code, "code_verifier": verifier, "code_challenge_method": "S256"}),
                    );
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    bail!("nobody finished the sign-in in the browser")
}

/// The code the browser brings back. Anything else is turned away: other pages
/// can call this address too.
fn answer(mut c: TcpStream, state: &str) -> Option<String> {
    c.set_nonblocking(false).ok()?;
    c.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    let mut line = String::new();
    let mut from = BufReader::new(c.try_clone().ok()?);
    from.read_line(&mut line).ok()?;
    // Read the rest, or the browser sees a broken connection.
    let mut rest = String::new();
    while from.read_line(&mut rest).is_ok_and(|n| n > 2) {
        rest.clear();
    }
    let query = line
        .split(' ')
        .nth(1)
        .and_then(|u| u.strip_prefix("/callback?"));
    let part = |k: &str| {
        let all = query?.split('&').filter_map(|p| p.split_once('='));
        all.clone().find(|(n, _)| *n == k).map(|(_, v)| v)
    };
    let plain = |s: &&str| {
        !s.is_empty()
            && s.len() < 512
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.~".contains(c))
    };
    let code = part("code")
        .filter(|_| part("state") == Some(state))
        .filter(plain);
    let (status, text) = match code {
        Some(_) => ("200 OK", "Fleet is signed in. You can close this tab."),
        None => ("404 Not Found", "Nothing here."),
    };
    let page = format!(
        "<!doctype html><meta charset=utf-8><meta name=color-scheme content=\"light dark\">\
         <title>Fleet</title><body style=\"font:17px system-ui;display:grid;place-items:center;\
         height:90vh\">{text}"
    );
    let _ = write!(
        c,
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{page}",
        page.len()
    );
    code.map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::tests::server;
    use std::io::Read;

    #[test]
    fn only_the_browser_that_was_sent_can_finish() {
        let (p, seen) = server(|_, _| (200, json!({"key": "sk-new"})));
        let keys: &'static str = Box::leak(p.url.into_boxed_str());
        let at = SignIn {
            page: "https://p.example/auth",
            keys,
        };
        let key = sign_in(&at, |url| {
            let get = |k: &str| {
                let v = url.split_once(&format!("{k}=")).unwrap().1;
                v.split('&').next().unwrap().to_string()
            };
            let port = get("callback_url");
            let port = port.split("%3A").nth(2).unwrap()[..]
                .split('%')
                .next()
                .unwrap();
            let (port, state) = (port.to_string(), get("state"));
            assert_eq!(get("code_challenge").len(), 43);
            std::thread::spawn(move || {
                let go = |path: String| {
                    let mut c = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
                    write!(c, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                    let mut s = String::new();
                    c.read_to_string(&mut s).unwrap();
                    s
                };
                assert!(go("/favicon.ico".into()).contains("404"));
                assert!(go("/callback?code=evil&state=guess".into()).contains("404"));
                assert!(go(format!("/callback?code=abc&state={state}")).contains("signed in"));
            });
            Ok(())
        });
        assert_eq!(key.unwrap(), "sk-new");
        let seen = seen.lock().unwrap();
        assert_eq!((seen.len(), &seen[0].1["code"]), (1, &json!("abc")));
    }
}
