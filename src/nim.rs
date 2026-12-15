//! NVIDIA NIM istemcisi — agentic araştırma + OSINT motoru.
//!
//! Varsayılan model: nvidia/nemotron-3-super-120b-a12b (OpenAI-uyumlu uç).
//! Anahtar %APPDATA%/NoralWeb/nim-key.txt içindedir (proje klasörü DIŞINDA,
//! koda gömülmez, sadece api.nvidia.com'a gönderilir).

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::Duration;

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

/// Dizini sahip-özel izinlerle oluşturur (Unix'te 0700) ve mevcut izinleri sıkılaştırır.
pub fn ensure_secure_dir(dir: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// Platform veri dizini: Windows'ta %APPDATA%/NoralWeb, Linux'ta $HOME/.config/NoralWeb.
/// Ortam değişkeni yoksa paylaşılan geçici dizine düşmez (None döner).
pub fn appdata_dir() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let taban = std::env::var("APPDATA")
            .ok()
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from)?;
        Some(taban.join("NoralWeb"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        // Linux/macOS'ta APPDATA yoktur; XDG karşılığı $HOME/.config/NoralWeb.
        let taban = std::env::var("HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from)?;
        let dizin = taban.join(".config").join("NoralWeb");
        let _ = ensure_secure_dir(&dizin);
        Some(dizin)
    }
}

pub fn nim_key_path() -> Option<std::path::PathBuf> {
    appdata_dir().map(|d| d.join("nim-key.txt"))
}

/// API anahtarını sahip-özel izinlerle yazar (Unix'te üst dizin 0700, dosya 0600).
#[allow(dead_code)]
pub fn write_key_file(path: &std::path::Path, key: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            ensure_secure_dir(parent)?;
        }
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(key.as_bytes())
}

/// Anahtarı dış depodan okur.
pub fn nim_key() -> Option<String> {
    let k = std::fs::read_to_string(nim_key_path()?).ok()?.trim().to_string();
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
    // Boş tools + tool_choice bazı uçlarda 400 verir; sadece doluyken ekle.
    if tools.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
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
                // Gerçek sebep gövdede yazar — mesaja ve dosyaya dök.
                let detail = r.into_string().unwrap_or_default();
                let dbg = serde_json::json!({
                    "request": body,
                    "status": code,
                    "response": detail,
                });
                if let Ok(txt) = serde_json::to_string(&dbg) {
                    let _ = std::fs::write(std::env::temp_dir().join("noral-nim-hata.json"), txt);
                }
                return Err(format!(
                    "nim {}: {}",
                    code,
                    detail.chars().take(500).collect::<String>()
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

    #[cfg(unix)]
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(unix)]
    struct EnvRestore {
        key: &'static str,
        prev: Option<std::ffi::OsString>,
    }

    #[cfg(unix)]
    impl EnvRestore {
        fn set(key: &'static str, val: Option<&std::ffi::OsStr>) -> Self {
            let prev = std::env::var_os(key);
            match val {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
            Self { key, prev }
        }
    }

    #[cfg(unix)]
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }

    #[cfg(unix)]
    fn unique_test_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "noralweb-test-{}-{}-{}",
            tag,
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn appdata_dir_sets_0700_and_tightens_existing() {
        use std::os::unix::fs::PermissionsExt;
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = unique_test_dir("appdata-0700");
        let home = base.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let _home_restore = EnvRestore::set("HOME", Some(home.as_os_str()));

        let dir = appdata_dir().expect("appdata_dir should return Some when HOME is set");
        assert_eq!(dir, home.join(".config").join("NoralWeb"));
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "new config dir must be 0700, got {:o}", mode);

        // Widen permissions to 0755 and verify appdata_dir tightens them back to 0700.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o755
        );
        let dir2 = appdata_dir().expect("appdata_dir should still return Some");
        assert_eq!(dir2, dir);
        let tightened = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            tightened, 0o700,
            "existing config dir must be tightened to 0700, got {:o}",
            tightened
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn appdata_dir_no_temp_fallback_when_home_unset() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = unique_test_dir("appdata-no-home");
        let tmp_sub = base.join("tmp");
        std::fs::create_dir_all(&tmp_sub).unwrap();
        let _tmp_restore = EnvRestore::set("TMPDIR", Some(tmp_sub.as_os_str()));
        let _home_restore = EnvRestore::set("HOME", None);

        assert!(appdata_dir().is_none(), "appdata_dir must return None when HOME is unset");
        assert!(nim_key_path().is_none(), "nim_key_path must return None when HOME is unset");
        assert!(nim_key().is_none(), "nim_key must return None when HOME is unset");
        assert!(
            !tmp_sub.join(".config").join("NoralWeb").exists(),
            "must not create .config/NoralWeb in TMPDIR"
        );

        // Also check empty HOME="".
        std::env::set_var("HOME", "");
        assert!(appdata_dir().is_none(), "appdata_dir must return None when HOME is empty");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn write_key_file_sets_0600_and_tightens_existing() {
        use std::os::unix::fs::PermissionsExt;
        let base = unique_test_dir("write-key-0600");
        let new_dir = base.join("cfg").join("NoralWeb");
        let key_file = new_dir.join("brave-key.txt");

        write_key_file(&key_file, "secret-key-123").unwrap();
        let dir_mode = std::fs::metadata(&new_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700, "parent dir must be 0700, got {:o}", dir_mode);
        let file_mode = std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600, "new key file must be 0600, got {:o}", file_mode);
        assert_eq!(std::fs::read_to_string(&key_file).unwrap(), "secret-key-123");

        // Simulate a legacy 0644 key file and verify overwrite tightens it to 0600 and truncates.
        std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777,
            0o644
        );
        write_key_file(&key_file, "new-key").unwrap();
        let tightened = std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            tightened, 0o600,
            "existing key file must be tightened to 0600, got {:o}",
            tightened
        );
        assert_eq!(std::fs::read_to_string(&key_file).unwrap(), "new-key");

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
