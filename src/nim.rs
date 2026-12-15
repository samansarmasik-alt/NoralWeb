//! NVIDIA NIM istemcisi — agentic araştırma + OSINT motoru.
//!
//! Varsayılan model: nvidia/nemotron-3-super-120b-a12b (OpenAI-uyumlu uç).
//! Anahtar %APPDATA%/NoralWeb/nim-key.txt içindedir (proje klasörü DIŞINDA,
//! koda gömülmez, sadece api.nvidia.com'a gönderilir).

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static NIM_AGENT: OnceLock<ureq::Agent> = OnceLock::new();

fn nim_agent() -> &'static ureq::Agent {
    NIM_AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(90))
            .build()
    })
}

pub const NIM_BASE: &str = "https://integrate.api.nvidia.com/v1";
pub const DEFAULT_MODEL: &str = "nvidia/nemotron-3-super-120b-a12b";
pub const MAX_STEPS: usize = 8;

const DEBUG_LOG_ENV: &str = "NORAL_NIM_DEBUG";
static DEBUG_LOG_SEQ: AtomicU64 = AtomicU64::new(0);

/// Dizini güvenli (Unix'te 0o700) izinlerle oluşturur; symlink takip etmez.
fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match std::fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let meta = std::fs::symlink_metadata(dir)?;
                if !meta.file_type().is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "target appdata path is not a real directory",
                    ));
                }
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            }
            Err(e) => Err(e),
        }
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Platform veri dizini: Windows'ta %APPDATA%/NoralWeb, Linux'ta $HOME/.config/NoralWeb.
pub fn appdata_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("NoralWeb")
    }
    #[cfg(not(target_os = "windows"))]
    {
        // Linux'ta APPDATA yoktur; XDG karşılığı $HOME/.config/NoralWeb (0o700 ile oluşturmayı dene).
        let taban = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir());
        let dizin = taban.join(".config").join("NoralWeb");
        let _ = ensure_private_dir(&dizin);
        dizin
    }
}

pub fn nim_key_path() -> std::path::PathBuf {
    appdata_dir().join("nim-key.txt")
}

/// Anahtarı dış depodan okur.
pub fn nim_key() -> Option<String> {
    let k = std::fs::read_to_string(nim_key_path()).ok()?.trim().to_string();
    if k.is_empty() {
        None
    } else {
        Some(k)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Msg {
    pub role: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<OutCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: serde_json::Value,
}

/// Giden format: OpenAI şeması (type + function + arguments STRING).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: OutFunc,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutFunc {
    pub name: String,
    pub arguments: String,
}

impl ToolCall {
    pub fn to_out(&self) -> OutCall {
        OutCall {
            id: self.id.clone(),
            kind: "function".into(),
            function: OutFunc {
                name: self.name.clone(),
                arguments: serde_json::to_string(&self.args).unwrap_or("{}".into()),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NimReply {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
}

/// Ajan araç şemaları (OpenAI function-calling formatı).
/// harvest=true ise deneysel ekran-hasadı da listelenir.
pub fn tools_schema(harvest: bool) -> serde_json::Value {
    let mut tools = match serde_json::json!([
        {
            "type": "function",
            "function": {
                "name": "web_search",
                "description": "Yerel ücretsiz motorda web araması. Kişi, site, konu, kullanıcı adı bulur. Son 3-4 kelimelik odaklı sorgular kullan.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {"type": "string", "description": "Arama sorgusu"}
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "fetch_page",
                "description": "Bir sayfanın metnini, meta/OG bilgisini ve dış linklerini çeker. Profil bio'larındaki linkleri takip etmek, siteler arası bağlantı kurmak için kullan. Linktree/about.me gibi hub sayfaları otomatik açılır.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "url": {"type": "string", "description": "Tam URL (http...)"}
                    },
                    "required": ["url"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "open_tabs",
                "description": "Birden fazla önemli URL'yi tek seferde yeni sekmelerde açar (en fazla 5). Profil + haber + resmi site gibi toplu açışlarda open_tab yerine bunu kullan.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "urls": {"type": "array", "items": {"type": "string"}, "description": "Tam URL listesi"}
                    },
                    "required": ["urls"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "open_tab",
                "description": "URL'yi kullanıcının tarayıcısında yeni sekmede açar. Önemli bulguları (profil, kaynak) açmak için kullan.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "url": {"type": "string", "description": "Tam URL (http...)"}
                    },
                    "required": ["url"]
                }
            }
        }
    ]) {
        serde_json::Value::Array(a) => a,
        _ => Vec::new(),
    };
    if harvest {
        tools.push(serde_json::json!({
            "type": "function",
            "function": {
                "name": "harvest",
                "description": "DENEYSEL: URL'yi gizli gerçek-tarayıcıda açıp EKRAN verisini çeker (JS ile oluşan içerik dahil). Bot duvarlı sitelerde fetch_page ölürse bunu dene. Yavaştır (10-30sn), idareli kullan.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "url": {"type": "string", "description": "Tam URL (http...)"}
                    },
                    "required": ["url"]
                }
            }
        }));
    }
    serde_json::Value::Array(tools)
}

/// Tek chat turu (araç çağrısı dönebilir).
pub fn chat(
    key: &str,
    model: &str,
    messages: &[Msg],
    tools: &serde_json::Value,
) -> Result<NimReply, String> {
    let mut body = serde_json::json!({
        "model": model,
        "messages": messages,
        "max_tokens": 2048,
        "temperature": 0.3,
    });
    let has_tools = tools.as_array().map(|a| !a.is_empty()).unwrap_or(false);
    // Boş tools + tool_choice bazı uçlarda 400 verir; sadece doluyken ekle.
    if has_tools {
        body["tools"] = tools.clone();
        body["tool_choice"] = serde_json::json!("auto");
    }
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        let resp = nim_agent()
            .post(&format!("{}/chat/completions", NIM_BASE))
            .set("Authorization", &format!("Bearer {}", key))
            .set("Content-Type", "application/json")
            .send_string(&body.to_string());
        match resp {
            Ok(r) => {
                let txt = r.into_string().map_err(|e| format!("nim gövde: {}", e))?;
                return parse_reply(&txt);
            }
            // Aşırı yük / kota / geçici arıza → bekleyip tekrar dene (6 deneme).
            Err(ureq::Error::Status(_code @ (429 | 500 | 502 | 503 | 504), r)) if attempt <= 6 => {
                let _ = r.into_string();
                let wait = 2u64.pow(attempt).min(20);
                std::thread::sleep(Duration::from_secs(wait));
                continue;
            }
            Err(ureq::Error::Status(code, r)) => {
                let detail = r.into_string().unwrap_or_default();
                return Err(handle_status_error(
                    code,
                    &detail,
                    model,
                    messages.len(),
                    has_tools,
                ));
            }
            // Taşıma hatası (zaman aşımı vb.) → 2 kez daha dene.
            Err(_e) if attempt <= 2 => {
                std::thread::sleep(Duration::from_secs(3));
                continue;
            }
            Err(e) => return Err(format!("nim http: {}", e)),
        }
    }
}

fn format_status_error(code: u16, detail: &str) -> String {
    format!(
        "nim {}: {}",
        code,
        detail.chars().take(500).collect::<String>()
    )
}

fn debug_logging_enabled() -> bool {
    std::env::var(DEBUG_LOG_ENV)
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true"))
        .unwrap_or(false)
}

/// Yeni bir dosyayı atomik olarak (`create_new`) ve Unix'te `0o600` izinle yazar.
/// `O_CREAT | O_EXCL` nedeniyle hedef yoldaki symlink'leri takip etmez.
fn write_private_file(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(content)
}

/// İsteğe bağlı (opt-in) hata günlüğü: `messages` içeriğini HARİÇ tutar ve yalnızca
/// kullanıcıya özel dizine benzersiz adla yazar.
fn write_debug_error_log_to(
    dir: &Path,
    code: u16,
    detail: &str,
    model: &str,
    message_count: usize,
    has_tools: bool,
) -> std::io::Result<PathBuf> {
    ensure_private_dir(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "debug directory is not a real directory",
        ));
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = DEBUG_LOG_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!(
        "nim-error-{}-{}-{}.json",
        std::process::id(),
        nanos,
        seq
    ));
    let dbg = serde_json::json!({
        "model": model,
        "message_count": message_count,
        "has_tools": has_tools,
        "status": code,
        "response": detail,
    });
    let txt = serde_json::to_vec(&dbg).map_err(|e| {
        std::io::Error::new(std::io::ErrorKind::Other, e.to_string())
    })?;
    write_private_file(&path, &txt)?;
    Ok(path)
}

fn handle_status_error_with_opt_in(
    code: u16,
    detail: &str,
    model: &str,
    message_count: usize,
    has_tools: bool,
    debug_dir: Option<&Path>,
) -> String {
    if let Some(dir) = debug_dir {
        let _ = write_debug_error_log_to(dir, code, detail, model, message_count, has_tools);
    }
    format_status_error(code, detail)
}

fn handle_status_error(
    code: u16,
    detail: &str,
    model: &str,
    message_count: usize,
    has_tools: bool,
) -> String {
    let dir = if debug_logging_enabled() {
        Some(appdata_dir())
    } else {
        None
    };
    handle_status_error_with_opt_in(
        code,
        detail,
        model,
        message_count,
        has_tools,
        dir.as_deref(),
    )
}

/// Yanıt ayrıştırma (test edilebilir).
pub fn parse_reply(txt: &str) -> Result<NimReply, String> {
    let v: serde_json::Value =
        serde_json::from_str(txt).map_err(|e| format!("nim json: {}", e))?;
    if let Some(err) = v.get("error") {
        return Err(format!("nim api: {}", err));
    }
    let msg = v
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .ok_or_else(|| "nim: choices.message yok".to_string())?;
    let content = msg
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();
    let mut calls = Vec::new();
    if let Some(arr) = msg.get("tool_calls").and_then(|t| t.as_array()) {
        for tc in arr {
            let id = tc.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let f = tc.get("function");
            let name = f
                .and_then(|x| x.get("name"))
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let args_s = f
                .and_then(|x| x.get("arguments"))
                .and_then(|x| x.as_str())
                .unwrap_or("{}");
            let args: serde_json::Value = serde_json::from_str(args_s).unwrap_or(serde_json::json!({}));
            if name.is_empty() {
                continue;
            }
            calls.push(ToolCall { id, name, args });
        }
    }
    Ok(NimReply {
        content,
        tool_calls: calls,
    })
}

pub fn sys_prompt(mode: &str) -> String {
    if mode == "osint" {
        "Sen Nöral Web'in OSINT ajanısın. Türkçe yanıt verirsin. Görevin: kişi, kullanıcı adı ve sosyal profil korelasyonu. \
        Kurallar: (1) Önce web_search ile geniş tara — sorguları spesifik yaz (tam ad + platform/ipucu ekle, örn. '\"Ad Soyad\" instagram'). Sonra fetch_page ile profil bio'larındaki linkleri takip et, siteler arası bağlantı kur (github↔mastodon↔bluesky↔X↔kişisel site). \
        (2) Tahmin üretme; her iddiayı kaynak URL ile destekle. (3) Emin olmadıklarını 'olasılık' diye etiketle. \
        (4) Önemli bulguları open_tabs ile toplu aç (tek tek open_tab yerine). (5) En fazla 8 araç adımı; sonra toparla: kim, nerede aktif, kanıt linkleri.".to_string()
    } else {
        "Sen Nöral Web'in araştırma ajanısın. Türkçe yanıt verirsin. Görevin: soruyu derinlemesine araştırıp kaynaklı yanıt vermek. \
        Kurallar: (1) web_search ile farklı açılardan 2-4 spesifik sorgu yap, (2) kritik sayfaları fetch_page ile oku, \
        (3) yanıtında kaynak URL'lerini belirt, (4) önemli sayfaları open_tabs ile toplu aç, (5) en fazla 8 araç adımı.".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yanit_ayristir() {
        let txt = r#"{"id":"x","choices":[{"message":{"role":"assistant","content":"Merhaba","tool_calls":[{"id":"c1","type":"function","function":{"name":"web_search","arguments":"{\"query\":\"test\"}"}}]},"finish_reason":"tool_calls"}]}"#;
        let r = parse_reply(txt).unwrap();
        assert_eq!(r.content, "Merhaba");
        assert_eq!(r.tool_calls.len(), 1);
        assert_eq!(r.tool_calls[0].name, "web_search");
        assert_eq!(r.tool_calls[0].args["query"], "test");
    }

    #[test]
    fn aracsiz_yanit() {
        let txt = r#"{"choices":[{"message":{"role":"assistant","content":"42","tool_calls":[]}}]}"#;
        let r = parse_reply(txt).unwrap();
        assert_eq!(r.content, "42");
        assert!(r.tool_calls.is_empty());
    }

    #[test]
    fn hata_yaniti() {
        let txt = r#"{"error":{"message":"kota bitti"}}"#;
        assert!(parse_reply(txt).is_err());
    }

    #[test]
    fn durum_hatasi_temp_dosya_olusturmaz_ve_kirpar() {
        let legacy_path = std::env::temp_dir().join("noral-nim-hata.json");
        let _ = std::fs::remove_file(&legacy_path);

        let long_detail = "ç".repeat(600);
        let msg = handle_status_error_with_opt_in(
            400,
            &long_detail,
            DEFAULT_MODEL,
            3,
            true,
            None,
        );

        assert!(msg.starts_with("nim 400: "));
        assert_eq!(msg.chars().count(), "nim 400: ".chars().count() + 500);
        assert!(
            !legacy_path.exists(),
            "noral-nim-hata.json must not be created in temp_dir"
        );
    }

    #[test]
    fn opt_in_hata_gunlugu_mesaj_icermez_ve_guvenli_yazar() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let test_dir = std::env::temp_dir().join(format!(
            "noral-nim-test-{}-{}",
            std::process::id(),
            nanos
        ));
        let _ = std::fs::remove_dir_all(&test_dir);

        let log_path = write_debug_error_log_to(
            &test_dir,
            403,
            "forbidden detail",
            DEFAULT_MODEL,
            4,
            false,
        )
        .expect("opt-in debug log should succeed");

        assert!(log_path.starts_with(&test_dir));
        let raw = std::fs::read_to_string(&log_path).expect("read log file");
        let v: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(v["status"], 403);
        assert_eq!(v["response"], "forbidden detail");
        assert_eq!(v["model"], DEFAULT_MODEL);
        assert_eq!(v["message_count"], 4);
        assert_eq!(v["has_tools"], false);
        assert!(v.get("messages").is_none());
        assert!(v.get("request").is_none());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::symlink_metadata(&test_dir)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);

            let file_mode = std::fs::symlink_metadata(&log_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600);
        }

        let _ = std::fs::remove_dir_all(&test_dir);
    }

    #[cfg(unix)]
    #[test]
    fn ozel_dosya_ve_dizin_symlink_reddeder() {
        use std::os::unix::fs::symlink;

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "noral-nim-symlink-test-{}-{}",
            std::process::id(),
            nanos
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // 1) Dosya yolunda symlink reddedilmeli
        let target_file = base.join("victim.txt");
        std::fs::write(&target_file, b"original").unwrap();
        let link_file = base.join("link.json");
        symlink(&target_file, &link_file).unwrap();

        let file_res = write_private_file(&link_file, b"overwritten");
        assert!(file_res.is_err(), "write_private_file must reject symlinks");
        assert_eq!(std::fs::read(&target_file).unwrap(), b"original");

        // 2) Dizin yolunda symlink reddedilmeli
        let real_dir = base.join("real_dir");
        std::fs::create_dir_all(&real_dir).unwrap();
        let link_dir = base.join("link_dir");
        symlink(&real_dir, &link_dir).unwrap();

        let dir_res = write_debug_error_log_to(&link_dir, 500, "err", DEFAULT_MODEL, 1, false);
        assert!(
            dir_res.is_err(),
            "write_debug_error_log_to must reject symlinked directories"
        );
        assert!(
            std::fs::read_dir(&real_dir).unwrap().next().is_none(),
            "nothing should be written through a symlinked directory"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn paylasilan_nim_ajani() {
        assert!(std::ptr::eq(nim_agent(), nim_agent()));
    }

    #[test]
    fn nim_ajani_tcp_baglantisini_yeniden_kullanir() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        const REQ_COUNT: usize = 4;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let accepted_srv = accepted.clone();

        let srv = std::thread::spawn(move || {
            let mut served = 0usize;
            while served < REQ_COUNT {
                let (mut stream, _) = listener.accept().unwrap();
                accepted_srv.fetch_add(1, Ordering::SeqCst);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = Vec::new();
                let mut tmp = [0u8; 1024];
                while served < REQ_COUNT {
                    buf.clear();
                    let mut closed = false;
                    let mut header_end = None;
                    let mut content_len = 0usize;
                    loop {
                        if let Some(end) = header_end {
                            if buf.len() >= end + content_len {
                                break;
                            }
                        } else if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let end = pos + 4;
                            let hdr = String::from_utf8_lossy(&buf[..pos]);
                            for line in hdr.lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                            header_end = Some(end);
                            if buf.len() >= end + content_len {
                                break;
                            }
                        }
                        match stream.read(&mut tmp) {
                            Ok(0) => {
                                closed = true;
                                break;
                            }
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                            Err(_) => {
                                closed = true;
                                break;
                            }
                        }
                    }
                    if closed {
                        break;
                    }
                    let body = r#"{"choices":[{"message":{"role":"assistant","content":"ok","tool_calls":[]}}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    stream.write_all(resp.as_bytes()).unwrap();
                    stream.flush().unwrap();
                    served += 1;
                }
            }
        });

        let url = format!("http://{}/v1/chat/completions", addr);
        for _ in 0..REQ_COUNT {
            let txt = nim_agent()
                .post(&url)
                .set("Content-Type", "application/json")
                .send_string("{}")
                .unwrap()
                .into_string()
                .unwrap();
            let reply = parse_reply(&txt).unwrap();
            assert_eq!(reply.content, "ok");
        }
        srv.join().unwrap();

        assert_eq!(
            accepted.load(Ordering::SeqCst),
            1,
            "ardışık {} NIM isteği tek TCP bağlantısını yeniden kullanmalı",
            REQ_COUNT
        );
    }
}
