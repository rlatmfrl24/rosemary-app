use crate::CatalogError;
use serde_json::Value;
use std::{io::Read, time::Duration};

pub(super) const ENGINE: &str = "http://127.0.0.1:16009";

pub(super) trait Transport {
    fn request(&self, url: &str, body: Option<&Value>) -> Result<Value, CatalogError>;
}
pub(super) struct Http(reqwest::blocking::Client);
pub(super) fn invalid(s: impl ToString) -> CatalogError {
    CatalogError::InvalidInput(s.to_string())
}
impl Http {
    pub fn new() -> Result<Self, CatalogError> {
        Ok(Self(
            reqwest::blocking::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(25))
                .connect_timeout(Duration::from_secs(8))
                .user_agent("RosemaryNext/0.1 local-library")
                .build()
                .map_err(invalid)?,
        ))
    }

    pub(super) fn ping_downloader(&self, timeout: Duration) -> bool {
        self.0
            .get(format!("{ENGINE}/ping"))
            .timeout(timeout)
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .ok()
            .and_then(|r| read_response(r).ok())
            .is_some_and(|value| value["status"] == "ok")
    }

    fn request_with_engine(
        &self,
        url: &str,
        body: Option<&Value>,
        engine: &str,
    ) -> Result<Value, CatalogError> {
        if url == "https://api.e-hentai.org/api.php" {
            std::thread::sleep(Duration::from_millis(1500));
        }
        let engine_route = url.strip_prefix(engine);
        let is_task_list = body.is_none() && engine_route == Some("/list");
        let send = || {
            let request = if let Some(body) = body {
                self.0.post(url).json(body)
            } else {
                self.0.get(url)
            };
            request.send().map_err(|error| {
                if is_task_list && (error.is_connect() || error.is_timeout()) {
                    invalid("Hitomi Downloader 작업 목록에 연결하지 못했습니다. 다운로더 실행 상태와 API 포트 16009를 확인해주세요.")
                } else {
                    invalid(error)
                }
            })
        };
        let mut response = send()?;
        if is_task_list {
            for delay_ms in [250, 750] {
                if response.status() != reqwest::StatusCode::INTERNAL_SERVER_ERROR {
                    break;
                }
                drop(response);
                std::thread::sleep(Duration::from_millis(delay_ms));
                response = send()?;
            }
            if response.status() == reqwest::StatusCode::INTERNAL_SERVER_ERROR {
                return Err(invalid(
                    "Hitomi Downloader 작업 목록 조회가 반복해서 실패했습니다 (HTTP 500). 다운로더의 작업 목록을 확인한 뒤 다시 시도해주세요.",
                ));
            }
        }
        if response.status() == reqwest::StatusCode::BAD_REQUEST
            && engine_route == Some("/valid_url")
        {
            let error = response.error_for_status_ref().unwrap_err();
            let value = read_response(response)?;
            if value["error"] == "not_valid" {
                return Ok(value);
            }
            return Err(invalid(error));
        }
        read_response(response.error_for_status().map_err(invalid)?)
    }
}

impl Transport for Http {
    fn request(&self, url: &str, body: Option<&Value>) -> Result<Value, CatalogError> {
        self.request_with_engine(url, body, ENGINE)
    }
}

fn read_response(response: reqwest::blocking::Response) -> Result<Value, CatalogError> {
    let is_html = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|x| x.to_str().ok())
        .is_some_and(|s| s.contains("text/html"));
    let mut bytes = Vec::new();
    response
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err(invalid("외부 응답 크기가 제한을 넘었습니다."));
    }
    match serde_json::from_slice(&bytes) {
        Ok(value) => Ok(value),
        Err(_) if is_html => Ok(Value::String(String::from_utf8(bytes).map_err(invalid)?)),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list_server(
        statuses: Vec<(&'static str, &'static str)>,
    ) -> (String, std::thread::JoinHandle<()>) {
        use std::{io::Write, net::TcpListener};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for (status, body) in statuses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let len = stream.read(&mut request).unwrap();
                assert!(request[..len].starts_with(b"GET /list "));
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        (format!("http://{addr}"), server)
    }

    #[test]
    fn transient_download_list_500_is_retried() {
        let (engine, server) = list_server(vec![
            (
                "500 Internal Server Error",
                r#"{"error":"internal_server_error"}"#,
            ),
            (
                "200 OK",
                r#"{"list":[{"url":"https://example.com/item","done":false}]}"#,
            ),
        ]);
        let response = Http::new()
            .unwrap()
            .request_with_engine(&format!("{engine}/list"), None, &engine)
            .unwrap();
        assert_eq!(
            response,
            serde_json::json!({"list":[{"url":"https://example.com/item","done":false}]})
        );
        server.join().unwrap();
    }

    #[test]
    fn persistent_download_list_500_remains_an_error() {
        let (engine, server) = list_server(vec![
            (
                "500 Internal Server Error",
                r#"{"error":"internal_server_error"}"#
            );
            3
        ]);
        let error = Http::new()
            .unwrap()
            .request_with_engine(&format!("{engine}/list"), None, &engine)
            .unwrap_err();
        assert!(error.to_string().contains("작업 목록"));
        server.join().unwrap();
    }

    #[test]
    fn json_api_body_is_decoded_even_with_html_content_type() {
        use std::{io::Write, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut b = [0; 4096];
            assert!(s.read(&mut b).unwrap() > 0);
            let body = r#"{"gmetadata":[]}"#;
            write!(s,"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        });
        assert_eq!(
            Http::new()
                .unwrap()
                .request(
                    &format!("http://{addr}/api.php"),
                    Some(&serde_json::json!({}))
                )
                .unwrap(),
            serde_json::json!({"gmetadata":[]})
        );
        t.join().unwrap();
    }
}
