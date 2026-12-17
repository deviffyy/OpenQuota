use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    time::Duration,
};

#[test]
fn defaults_and_explicit_disabling_keep_standard_network_behavior() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("proxy.json");
    assert!(matches!(load(None, &path), Route::Default));
    std::fs::write(&path, r#"{"enabled":false,"url":"invalid"}"#).unwrap();
    assert!(matches!(load(None, &path), Route::Default));
    std::fs::write(&path, r#"{"enabled":true,"url":"socks5://localhost:1080"}"#).unwrap();
    assert!(matches!(load(None, &path), Route::Proxy(_)));
    assert!(matches!(load(Some("off"), &path), Route::Default));
    std::fs::write(&path, b"broken").unwrap();
    assert!(matches!(load(None, &path), Route::Blocked));
    assert!(matches!(
        load(Some("https://proxy.example.invalid"), &path),
        Route::Proxy(_)
    ));
}

#[test]
fn accepts_supported_transports_without_allowing_ambiguous_destinations() {
    for url in [
        "http://localhost:8080",
        "https://proxy.example.invalid",
        "socks5://[::1]",
        "socks5h://user:p%40ss@proxy.example.invalid:8181",
    ] {
        assert!(matches!(route(url), Route::Proxy(_)));
    }
    for url in [
        "",
        "invalid",
        "user:pass@host",
        "file:///test",
        "ftp://localhost",
        "https://",
        "http://host:0",
        "http://host:80000",
        "http://host/path",
        "http://host?q=secret",
        "http://host#private",
        "http://bad host",
        "http://proxy\n.invalid",
        "http://user:password@",
    ] {
        assert!(matches!(route(url), Route::Blocked));
    }
}

fn listener() -> TcpListener {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    socket
}

fn accept(socket: TcpListener) -> std::net::TcpStream {
    let start = std::time::Instant::now();
    let stream = loop {
        if let Ok((stream, _)) = socket.accept() {
            break stream;
        }
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "no request arrived"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();

    stream
}

fn reply(socket: TcpListener) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut stream = accept(socket);
        let mut request = String::new();
        let mut reader = BufReader::new(&stream);
        while !request.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut request).unwrap() > 0);
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\nok")
            .unwrap();
        request
    })
}

#[test]
fn sends_http_to_the_proxy_and_keeps_loopback_and_proxy_auth_separate() {
    let proxy = listener();
    let route = route(&format!("http://user:test@{}", proxy.local_addr().unwrap()));
    let captured = reply(proxy);
    let client = route
        .builder()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    assert_eq!(
        client
            .get("http://target.invalid/usage")
            .send()
            .unwrap()
            .text()
            .unwrap(),
        "ok"
    );
    let message = captured.join().unwrap().to_ascii_lowercase();
    assert!(message.starts_with("get http://target.invalid/usage "));
    assert!(message.contains("proxy-authorization: basic "));
    let local = listener();
    let url = format!("http://{}/local", local.local_addr().unwrap());
    let direct = reply(local);
    assert!(client.get(url).send().unwrap().status().is_success());
    let message = direct.join().unwrap().to_ascii_lowercase();
    assert!(message.starts_with("get /local ") && !message.contains("proxy-authorization"));
}

#[test]
fn https_uses_connect_and_keeps_provider_credentials_out_of_the_proxy_handshake() {
    let socket = listener();
    let route = route(&format!(
        "http://user:test@{}",
        socket.local_addr().unwrap()
    ));
    let captured = reply(socket);
    let client = route
        .builder()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    // The test proxy closes after CONNECT. No TLS endpoint or upstream exists.
    assert!(client
        .get("https://target.invalid/private")
        .bearer_auth("private-token")
        .send()
        .is_err());
    let request = captured.join().unwrap().to_ascii_lowercase();
    assert!(request.starts_with("connect target.invalid:443 "));
    assert!(request.contains("proxy-authorization: basic "));
    assert!(!request.contains("private"));
}

#[test]
fn socks5h_leaves_dns_to_the_proxy() {
    let socket = listener();
    let route = route(&format!("socks5h://{}", socket.local_addr().unwrap()));
    let server = std::thread::spawn(move || {
        let mut stream = accept(socket);
        let mut hello = [0; 2];
        stream.read_exact(&mut hello).unwrap();
        assert_eq!(hello[0], 5);
        let mut methods = vec![0; hello[1] as usize];
        stream.read_exact(&mut methods).unwrap();
        assert!(methods.contains(&0));
        stream.write_all(&[5, 0]).unwrap();
        let mut request = [0; 5];
        stream.read_exact(&mut request).unwrap();
        assert_eq!(&request[..4], &[5, 1, 0, 3]);
        let mut host = vec![0; request[4] as usize];
        stream.read_exact(&mut host).unwrap();
        assert_eq!(host, b"target.invalid");
    });
    let client = route
        .builder()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    assert!(client.get("https://target.invalid/").send().is_err());
    server.join().unwrap();
}

#[test]
fn update_client_uses_the_same_policy() {
    tauri::async_runtime::block_on(async {
        let socket = listener();
        let route = route(&format!("http://{}", socket.local_addr().unwrap()));
        let captured = reply(socket);
        let client = update_client(&route, reqwest::Client::builder())
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        assert!(client
            .get("http://target.invalid/check")
            .send()
            .await
            .unwrap()
            .status()
            .is_success());
        assert!(captured
            .join()
            .unwrap()
            .starts_with("GET http://target.invalid/check "));
        let target = listener();
        let client = update_client(&Route::Blocked, reqwest::Client::builder())
            .timeout(Duration::from_secs(1))
            .build()
            .unwrap();
        assert!(client
            .get(format!("http://{}/", target.local_addr().unwrap()))
            .send()
            .await
            .is_err());
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    });
}

#[test]
fn invalid_proxy_never_attempts_a_direct_connection() {
    let target = listener();
    let client = route("bad-secret-url")
        .builder()
        .timeout(Duration::from_secs(1))
        .build()
        .unwrap();
    let url = format!("http://{}/local", target.local_addr().unwrap());
    let error = client.get(url).send().unwrap_err();
    assert!(!format!("{error:?}").contains("bad-secret-url"));
    assert_eq!(
        target.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
