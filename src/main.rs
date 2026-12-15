//! Nöral Web v0.5 — Rust + WebView2 tek exe, derin araştırma kabuğu.

mod fetch;
mod neural;
mod nim;
mod research;

use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tao::{
    dpi::LogicalSize,
    event::{Event, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::WindowBuilder,
};
use wry::WebViewBuilder;

const SHELL_HTML: &str = include_str!("../ui/index.html");

#[derive(Debug, Deserialize)]
struct IpcReq {
    cmd: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    feats: Option<[f32; neural::N_IN]>,
    #[serde(default)]
    skipped: Vec<[f32; neural::N_IN]>,
    /// 0 = hızlı (tek halka), 1 = derin (iki halka). Yoksa derin.
    #[serde(default)]
    depth: Option<u8>,
    /// apinex/agent: 0=kapalı, 1=zayıfken, 2=her zaman. Yoksa zayıfken.
    #[serde(default)]
    apx: Option<u8>,
    /// deneysel hasatçı (gizli tarayıcı) açık mı?
    #[serde(default)]
    harvest: bool,
    /// savekey için: servis + anahtar
    #[serde(default)]
    service: String,
    #[serde(default)]
    key: String,
    /// agent için: kullanıcı mesajı + mod + geçmiş
    #[serde(default)]
    message: String,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    history: Vec<HistMsg>,
}

#[derive(Debug, Clone, Deserialize)]
struct HistMsg {
    #[serde(default)]
    role: String,
    #[serde(default)]
    content: String,
}

/// Servis anahtar dosyası. NIM dış depodadır (%APPDATA%/NoralWeb).
fn key_path(service: &str) -> std::path::PathBuf {
    if service == "nim" {
        return nim::nim_key_path();
    }
    let file = match service {
        "apinex" => "apinex-key.txt",
        "exa" => "exa-key.txt",
        "tavily" => "tavily-key.txt",
        "serper" => "serper-key.txt",
        "langsearch" => "langsearch-key.txt",
        _ => "brave-key.txt",
    };
    // Önce exe yanı, yoksa %APPDATA%/NoralWeb (OneDrive senkron derdine çare).
    let exe_yani = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::env::temp_dir())
        .join(file);
    if exe_yani.exists() {
        exe_yani
    } else {
        nim::appdata_dir().join(file)
    }
}

fn has_key(service: &str) -> bool {
    key_path(service).exists()
        && std::fs::read_to_string(key_path(service))
            .map(|k| !k.trim().is_empty())
            .unwrap_or(false)
}

/// Sekme URL izni: yalnızca http/https/about:blank açılır (javascript:/data:/vbscript: engelli).
fn url_izinli(u: &str) -> bool {
    let l = u.trim().to_lowercase();
    l.starts_with("http://") || l.starts_with("https://") || l == "about:blank"
}

#[derive(Debug)]
enum UserEvent {
    ResearchResult(String),
    TestResult(String),
    KeyStatus(String),
    AgentProgress(String),
    AgentResult(String),
    OpenTab(String),
    /// Deneysel hasatçı isteği: gizli tarayıcıda sayfayı aç, ekran verisini çek.
    HarvestReq {
        id: u64,
        url: String,
        tx: std::sync::mpsc::Sender<String>,
    },
    HarvestDone {
        id: u64,
        json: String,
    },
    HarvestTimeout {
        id: u64,
    },
}

/// Gizli hasat yuvası: pencere + görünüm düşürülünce kapanır.
struct HarvestSlot {
    _win: tao::window::Window,
    _view: wry::WebView,
    tx: std::sync::mpsc::Sender<String>,
}

/// Sayfa yüklenince ekran verisini toplayıp Rust'a postalar.
/// Gerçek Edge motoru = gerçek TLS parmak izi + JS + çerez = bot duvarları aşılır.
const HARVEST_JS: &str = r#"(function(){
  function collect(){
    try{
      var t=document.title||'';
      var tx='';
      try{ tx=(document.body?document.body.innerText:'').slice(0,8000); }catch(e){}
      if(!tx){ try{ tx=(document.body?document.body.textContent:'').slice(0,8000); }catch(e){} }
      var md='',og='';
      try{ var m=document.querySelector('meta[name="description"]'); if(m)md=m.content||'';
        var o=document.querySelector('meta[property="og:image"]'); if(o)og=o.content||''; }catch(e){}
      var ls=[];
      try{ var as=document.links; for(var i=0;i<as.length&&ls.length<40;i++){ var a=as[i];
        if(a.href&&a.href.indexOf('http')===0) ls.push({t:(a.innerText||'').slice(0,120),u:a.href}); } }catch(e){}
      window.ipc.postMessage(JSON.stringify({title:t,text:tx,meta:md,og:og,links:ls}));
    }catch(e){}
  }
  window.addEventListener('load',function(){setTimeout(collect,3000);});
  document.addEventListener('DOMContentLoaded',function(){setTimeout(collect,2000);});
  setTimeout(collect,12000);
})();"#;

/// Google çerez aşısı: taze WebView profiline rıza çerezi eker (duvarı yumuşatır).
/// HARVEST_JS'ten ÖNCE çalışır; google dışı URL'lerde kullanılmaz.
const GOOGLE_INIT: &str = r#"(function(){
  try{ document.cookie="CONSENT=YES+cb.20230626-15-p0.en+FX+700;domain=.google.com;path=/;max-age=31536000"; }catch(e){}
})();"#;

/// Agentic döngü: NIM + araçlar (web_search / fetch_page / harvest / open_tab).
/// Araçlar varsayılan zayıfken-modundadır (UI'daki $ ayarı geçer).
static NEXT_HARVEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Hasat süzgeci için kötü uzantılar (fetch.rs BAD_EXT ile aynı — kopya, bağımlılık yok).
const HARVEST_BAD_EXT: [&str; 14] = [
    ".jpg", ".jpeg", ".png", ".gif", ".webp", ".svg", ".css", ".js", ".pdf", ".zip",
    ".mp4", ".mp3", ".ico", ".woff",
];

/// Minik percent-decode (fetch::dec private olduğu için burada — harvest /url?q= için).
fn harvest_dec(s: &str) -> String {
    fn hex(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    }
    let mut o = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                o.push((h * 16 + l) as char);
                i += 3;
                continue;
            }
        }
        if b[i] == b'+' {
            o.push(' ');
        } else {
            o.push(b[i] as char);
        }
        i += 1;
    }
    o
}

/// HARVEST_JS çıktısından güvenli link listesi çıkarır.
/// Şema: {title,text,meta,links:[{t,u}]} — duvar/consent sayfası boş döner.
fn parse_harvest_links(json: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    // Hata JSON'u (hasat yoğunluğu vb.) sessiz geçilir.
    if v.get("error").is_some() {
        return Vec::new();
    }
    let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("");
    // Duvar/rıza sayfası: başlıkta Sorry/Consent geçerse boş dön.
    let tl = title.to_lowercase();
    if tl.contains("sorry") || tl.contains("consent") {
        return Vec::new();
    }
    let Some(arr) = v.get("links").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr.iter() {
        let (mut t, mut u) = (
            it.get("t").and_then(|x| x.as_str()).unwrap_or("").trim().to_string(),
            it.get("u").and_then(|x| x.as_str()).unwrap_or("").trim().to_string(),
        );
        if u.is_empty() {
            continue;
        }
        // Google yönlendirmesini çöz (/url?q=GERÇEK&sa=...).
        if let Some(p) = u.find("/url?q=") {
            let art = &u[p + 7..];
            let son = art.find('&').unwrap_or(art.len());
            u = harvest_dec(&art[..son]);
        }
        // Yandex yönlendirmesini çöz (/r?...&u=GERÇEK&... — sadece yandex hostunda).
        if u.to_lowercase().contains("yandex.") {
            if let Some(p) = u.find("u=http") {
                let art = &u[p + 2..];
                let son = art.find('&').unwrap_or(art.len());
                u = harvest_dec(&art[..son]);
            }
        }
        if !(u.starts_with("http://") || u.starts_with("https://")) {
            continue;
        }
        let dl = u.to_lowercase();
        // İç sayfalar elenir.
        if dl.contains("google.com") || dl.contains("gstatic") || dl.contains("consent") {
            continue;
        }
        if HARVEST_BAD_EXT.iter().any(|e| dl.contains(e)) {
            continue;
        }
        // Başlık boşsa URL başlık olur.
        if t.is_empty() {
            t = u.clone();
        }
        out.push((t, u));
        if out.len() >= 20 {
            break;
        }
    }
    out
}

/// Hasat boşluğunun nedeni — research yedeğinde silent izi için (BEKLENEN'e
/// dokunmaz, silent free-form): "Google-H(duvar)" / "Google-H(zaman-aşımı)" /
/// "Google-H(yoğun)". parse_harvest_links'e dokunmaz, sadece sınıflar.
fn harvest_bos_neden(json: Option<&str>, etiket: &str) -> String {
    let k = match json {
        // Alıcı hiç gövde görmedi (recv zaman aşımı).
        None => "zaman-aşımı",
        Some(j) => {
            if j.contains("yoğun") {
                "yoğun"
            } else if j.contains("zaman") {
                "zaman-aşımı"
            } else {
                // Duvar/consent sayfası ya da linkler elenip boş kaldı.
                "duvar"
            }
        }
    };
    format!("{etiket}({k})")
}

/// Bloklu sayfa hasadı: gizli WebView ile render edip link toplar.
/// 14sn bekler — hata/timeout sessiz boş + neden döner.
fn harvest_page_blocking(
    proxy: &EventLoopProxy<UserEvent>,
    url: String,
    etiket: &str,
) -> (Vec<(String, String)>, Option<String>) {
    let id = NEXT_HARVEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = proxy.send_event(UserEvent::HarvestReq { id, url, tx });
    // Yedek temizlik: sayfa asılı kalırsa yuvayı düşür (arama akışı 14sn bekler).
    let tp = proxy.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(16));
        let _ = tp.send_event(UserEvent::HarvestTimeout { id });
    });
    match rx.recv_timeout(std::time::Duration::from_secs(14)) {
        Ok(json) => {
            let links = parse_harvest_links(&json);
            let neden = if links.is_empty() {
                Some(harvest_bos_neden(Some(&json), etiket))
            } else {
                None
            };
            (links, neden)
        }
        Err(_) => (Vec::new(), Some(harvest_bos_neden(None, etiket))),
    }
}

/// Bloklu Google harvest (ajan yolu sarmalayıcı — imza sabit, davranış aynı).
fn harvest_google_blocking(proxy: &EventLoopProxy<UserEvent>, query: &str) -> (Vec<(String, String)>, Option<String>) {
    let url = format!(
        "https://www.google.com/search?q={}&num=20&hl=tr",
        fetch::enc(query)
    );
    harvest_page_blocking(proxy, url, "Google-H")
}

const MAX_TOOL_JSON_CHARS: usize = 3950;

fn trunc_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn json_char_len(v: &serde_json::Value) -> usize {
    serde_json::to_string(v).map(|s| s.chars().count()).unwrap_or(usize::MAX)
}

/// Ajan geçmişini temizler: yalnızca `user` ve `assistant` rolleri aktarılır (`tool` düşürülür).
fn prepare_agent_messages(
    mode: &str,
    harvest_on: bool,
    message: &str,
    history: Vec<HistMsg>,
) -> Vec<nim::Msg> {
    let mode = if mode == "osint" { "osint" } else { "arastirma" };
    let mut sys = nim::sys_prompt(mode);
    if harvest_on {
        sys.push_str("\nDeneysel HASAT açık: bot duvarlı/JS-ağır sayfalar için harvest aracını kullan (gerçek tarayıcı ekran verisini çeker).");
    }
    let mut messages = vec![nim::Msg {
        role: "system".into(),
        content: sys,
        tool_calls: None,
        tool_call_id: None,
    }];
    let mut filtered: Vec<HistMsg> = history
        .into_iter()
        .filter(|h| h.role == "user" || h.role == "assistant")
        .collect();
    // Aynı mesaj hem geçmişte hem güncelde gelirse tekille (ardışık kopya 500 yapıyor).
    while filtered
        .last()
        .map(|h| h.content.trim() == message.trim() && !message.trim().is_empty())
        .unwrap_or(false)
    {
        filtered.pop();
    }
    for h in filtered.iter().rev().take(10).collect::<Vec<_>>().into_iter().rev() {
        messages.push(nim::Msg {
            role: h.role.clone(),
            content: trunc_chars(&h.content, 2000),
            tool_calls: None,
            tool_call_id: None,
        });
    }
    messages.push(nim::Msg {
        role: "user".into(),
        content: trunc_chars(message, 2000),
        tool_calls: None,
        tool_call_id: None,
    });
    messages
}

fn build_web_search_payload(ranked: Vec<research::Ranked>) -> serde_json::Value {
    let mut top: Vec<serde_json::Value> = ranked
        .into_iter()
        .take(12)
        .map(|c| {
            serde_json::json!({
                "title": trunc_chars(&c.title, 120),
                "url": trunc_chars(&c.url, 220),
                "snippet": trunc_chars(&c.snippet, 160),
                "source": trunc_chars(&c.source, 40),
                "neural": c.detail.neural,
            })
        })
        .collect();
    loop {
        let val = serde_json::json!({ "results": top, "count": top.len() });
        if json_char_len(&val) <= MAX_TOOL_JSON_CHARS || top.is_empty() {
            return val;
        }
        top.pop();
    }
}

fn build_fetch_page_payload(p: fetch::PageData) -> serde_json::Value {
    let title = trunc_chars(&p.title, 160);
    let meta_desc = trunc_chars(&p.meta_desc, 240);
    let og_image = trunc_chars(&p.og_image, 240);
    let mut links: Vec<serde_json::Value> = p
        .links
        .into_iter()
        .take(10)
        .map(|(a, u)| {
            serde_json::json!({
                "anchor": trunc_chars(&a, 80),
                "url": trunc_chars(&u, 180),
            })
        })
        .collect();
    let mut text_cap = 2200usize;
    loop {
        let val = serde_json::json!({
            "title": title,
            "text": trunc_chars(&p.text, text_cap),
            "meta_desc": meta_desc,
            "og_image": og_image,
            "links": links,
        });
        if json_char_len(&val) <= MAX_TOOL_JSON_CHARS {
            return val;
        }
        if text_cap > 0 {
            text_cap = text_cap / 2;
        } else if !links.is_empty() {
            links.pop();
        } else {
            return serde_json::json!({
                "title": trunc_chars(&title, 80),
                "text": "",
                "meta_desc": "",
                "og_image": "",
                "links": [],
            });
        }
    }
}

fn build_apinex_contents_payload(title: &str, md: &str) -> serde_json::Value {
    let title = trunc_chars(title, 160);
    let mut text_cap = 2800usize;
    loop {
        let val = serde_json::json!({
            "title": title,
            "text": trunc_chars(md, text_cap),
            "via": "apinex-contents",
            "links": [],
        });
        if json_char_len(&val) <= MAX_TOOL_JSON_CHARS || text_cap == 0 {
            return val;
        }
        text_cap /= 2;
    }
}

fn build_harvest_payload(raw_json: &str) -> (serde_json::Value, bool) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw_json) else {
        return (serde_json::json!({"error": "hasat çıktısı geçersiz JSON"}), false);
    };
    if let Some(err) = v.get("error") {
        let msg = err
            .as_str()
            .map(|s| trunc_chars(s, 300))
            .unwrap_or_else(|| trunc_chars(&err.to_string(), 300));
        return (serde_json::json!({"error": msg}), false);
    }
    let title = trunc_chars(v.get("title").and_then(|x| x.as_str()).unwrap_or(""), 160);
    let raw_text = v.get("text").and_then(|x| x.as_str()).unwrap_or("");
    let meta = trunc_chars(v.get("meta").and_then(|x| x.as_str()).unwrap_or(""), 240);
    let og = trunc_chars(v.get("og").and_then(|x| x.as_str()).unwrap_or(""), 240);
    let mut links: Vec<serde_json::Value> = v
        .get("links")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .take(10)
                .map(|it| {
                    serde_json::json!({
                        "t": trunc_chars(it.get("t").and_then(|x| x.as_str()).unwrap_or(""), 80),
                        "u": trunc_chars(it.get("u").and_then(|x| x.as_str()).unwrap_or(""), 180),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut text_cap = 2200usize;
    loop {
        let val = serde_json::json!({
            "title": title,
            "text": trunc_chars(raw_text, text_cap),
            "meta": meta,
            "og": og,
            "links": links,
        });
        if json_char_len(&val) <= MAX_TOOL_JSON_CHARS {
            return (val, true);
        }
        if text_cap > 0 {
            text_cap /= 2;
        } else if !links.is_empty() {
            links.pop();
        } else {
            return (
                serde_json::json!({
                    "title": trunc_chars(&title, 80),
                    "text": "",
                    "meta": "",
                    "og": "",
                    "links": [],
                }),
                true,
            );
        }
    }
}

fn tool_parse_error_payload(tc: &nim::ToolCall) -> Option<(serde_json::Value, bool)> {
    tc.parse_error.as_ref().map(|err| {
        (
            serde_json::json!({
                "error": format!("geçersiz araç argümanı: {}", trunc_chars(err, 300))
            }),
            false,
        )
    })
}

fn finalize_run_cost_usd(accumulated: f64, remaining: f64) -> f64 {
    ((accumulated + remaining) * 100000.0).round() / 100000.0
}

fn build_agent_result_payload(
    mode: &str,
    answer: String,
    steps: Vec<serde_json::Value>,
    evidence: Vec<String>,
    run_cost_usd: f64,
    remaining_cost_usd: f64,
) -> serde_json::Value {
    serde_json::json!({
        "mode": mode,
        "model": nim::DEFAULT_MODEL,
        "answer": answer,
        "steps": steps,
        "evidence": evidence,
        "cost_usd": finalize_run_cost_usd(run_cost_usd, remaining_cost_usd),
    })
}

fn run_agent(
    proxy: EventLoopProxy<UserEvent>,
    key: String,
    mode: String,
    message: String,
    history: Vec<HistMsg>,
    apx: u8,
    harvest_on: bool,
) {
    let mode = if mode == "osint" { "osint" } else { "arastirma" };
    let mut messages = prepare_agent_messages(mode, harvest_on, &message, history);
    let start = Instant::now();
    let deadline = start + std::time::Duration::from_secs(300);
    let tools = nim::tools_schema(harvest_on);
    let mut steps: Vec<serde_json::Value> = Vec::new();
    // Kanıt havuzu: özet turu patlarsa ham bulgularla düşülür.
    let mut evidence: Vec<String> = Vec::new();
    let mut searches = 0u32;
    let mut fetched = false;
    let mut run_cost_usd = 0.0f64;
    // Ajan aramaları nöral ağla sıralanır (eğitimli ağırlık dosyadan okunur).
    let snap_net = neural::load_or_train().net;
    // Tekrar-sorgu freni: aynı sorgu bir kez aranır.
    let mut seen_q: std::collections::HashSet<String> = std::collections::HashSet::new();
    let answer = loop {
        if Instant::now() >= deadline {
            break "Süre doldu (5 dk); bulduklarımla toparlıyorum.".to_string();
        }
        if steps.len() >= nim::MAX_STEPS {
            break String::new();
        }
        let reply = match nim::chat(&key, nim::DEFAULT_MODEL, &messages, &tools, Some(deadline)) {
            Ok(r) => r,
            Err(e) => {
                break if evidence.is_empty() {
                    format!("Model hatası: {}", e)
                } else {
                    format!("Model hatası ({}). Toplanan bulgular:\n{}", e, evidence.join("\n"))
                };
            }
        };
        if reply.tool_calls.is_empty() {
            break reply.content;
        }
        messages.push(nim::Msg {
            role: "assistant".into(),
            content: reply.content.clone(),
            tool_calls: Some(reply.tool_calls.iter().map(|t| t.to_out()).collect()),
            tool_call_id: None,
        });
        for tc in &reply.tool_calls {
            let arg_snip = trunc_chars(
                tc.raw_args
                    .as_deref()
                    .unwrap_or(&tc.args.to_string()),
                120,
            );
            let (out_val, ok) = if let Some(err_out) = tool_parse_error_payload(tc) {
                err_out
            } else {
                match tc.name.as_str() {
                    "web_search" => {
                        let q = tc.args.get("query").and_then(|x| x.as_str()).unwrap_or("");
                        let qn = q.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
                        if !seen_q.insert(qn.clone()) {
                            // AYNI sorgu tekrarı → çalıştırmadan geri çevir, modele yol göster.
                            (
                                serde_json::json!({"error": "bu sorguyu zaten aradın (sonuçlar yukarıda). TEKRAR ARAMA YAPMA; fetch_page ile adayları oku ya da tamamen farklı bir açı dene."}),
                                false,
                            )
                        } else {
                            searches += 1;
                            // UI'daki $ ayarına saygı (zayıfken: kuruyunca Apinex girer).
                            let (mut cands, mut sources, _, search_cost) = fetch::live_search(q, false, apx);
                            run_cost_usd += search_cost;
                            // Google duvar yedeği: ureq-Google boşsa gizli hasat dene (rank öncesi).
                            if !sources.iter().any(|s| s.starts_with("Google(")) {
                                let (h, _) = harvest_google_blocking(&proxy, q);
                                if !h.is_empty() {
                                    let mut n = 0;
                                    for (t, u) in h {
                                        cands.push(research::Candidate {
                                            title: t,
                                            url: u,
                                            snippet: String::new(),
                                            source: "harvest-google".into(),
                                            depth: 0,
                                            page: String::new(),
                                        });
                                        n += 1;
                                    }
                                    sources.push(format!("Google-H({})", n));
                                }
                            }
                            // Nöral sıralama: en iyiler üste.
                            let ranked = research::rank(&research::NeuralRank, &snap_net, q, cands);
                            for c in ranked.iter().take(5) {
                                if evidence.len() < 10 {
                                    evidence.push(format!(
                                        "• {} ({})",
                                        trunc_chars(&c.title, 90),
                                        c.url
                                    ));
                                }
                            }
                            (build_web_search_payload(ranked), true)
                        }
                    }
                    "fetch_page" => {
                        fetched = true;
                        let u = tc.args.get("url").and_then(|x| x.as_str()).unwrap_or("");
                        match fetch::fetch_page(u) {
                            Some(p) => {
                                if evidence.len() < 10 {
                                    evidence.push(format!(
                                        "• SAYFA {}: {}",
                                        trunc_chars(&p.title, 80),
                                        trunc_chars(&p.text, 300)
                                    ));
                                }
                                (build_fetch_page_payload(p), true)
                            }
                            // Direkt çekim öldüyse Apinex contents yedeği (bot duvarları için).
                            None => match fetch::apinex_contents(u) {
                                Some((t, md)) => {
                                    if evidence.len() < 10 {
                                        evidence.push(format!(
                                            "• SAYFA(yedek) {}: {}",
                                            trunc_chars(&t, 80),
                                            trunc_chars(&md, 300)
                                        ));
                                    }
                                    (build_apinex_contents_payload(&t, &md), true)
                                }
                                None => (serde_json::json!({"error": "sayfa çekilemedi"}), false),
                            },
                        }
                    }
                    "open_tabs" => {
                        let arr = tc.args.get("urls").and_then(|x| x.as_array());
                        let mut opened = Vec::new();
                        if let Some(arr) = arr {
                            for it in arr.iter().take(5) {
                                if let Some(u) = it.as_str() {
                                    // Yalnızca http/https/about:blank açılır, gerisi elenir.
                                    if url_izinli(u) {
                                        let _ = proxy.send_event(UserEvent::OpenTab(u.to_string()));
                                        opened.push(u.to_string());
                                    }
                                }
                            }
                        }
                        (serde_json::json!({"opened": opened, "count": opened.len()}), true)
                    }
                    // Deneysel hasat: gizli gerçek-tarayıcıda ekran verisini çeker.
                    "harvest" => {
                        if !harvest_on {
                            (serde_json::json!({"error": "deneysel hasat kapalı — ayarlardan aç"}), false)
                        } else {
                            let u = tc.args.get("url").and_then(|x| x.as_str()).unwrap_or("");
                            if !(u.starts_with("http://") || u.starts_with("https://")) {
                                (serde_json::json!({"error": "geçersiz url"}), false)
                            } else {
                                let id = NEXT_HARVEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let (tx, rx) = std::sync::mpsc::channel();
                                let _ = proxy.send_event(UserEvent::HarvestReq {
                                    id,
                                    url: u.to_string(),
                                    tx,
                                });
                                // 15 sn yedek zamanlayıcı (ana döngü yuvayı düşürür, 8 adım bütçesi erimesin).
                                let tp = proxy.clone();
                                std::thread::spawn(move || {
                                    std::thread::sleep(std::time::Duration::from_secs(15));
                                    let _ = tp.send_event(UserEvent::HarvestTimeout { id });
                                });
                                match rx.recv_timeout(std::time::Duration::from_secs(20)) {
                                    Ok(json) => {
                                        let (val, ok) = build_harvest_payload(&json);
                                        if ok && evidence.len() < 10 {
                                            let ti = val.get("title").and_then(|x| x.as_str()).unwrap_or("");
                                            let tx2 = val.get("text").and_then(|x| x.as_str()).unwrap_or("");
                                            evidence.push(format!(
                                                "• HASAT {}: {}",
                                                trunc_chars(ti, 80),
                                                trunc_chars(tx2, 300)
                                            ));
                                        }
                                        (val, ok)
                                    }
                                    Err(_) => (serde_json::json!({"error": "hasat zaman aşımı (15sn)"}), false),
                                }
                            }
                        }
                    }
                    "open_tab" => {
                        let u = tc.args.get("url").and_then(|x| x.as_str()).unwrap_or("");
                        if url_izinli(u) {
                            let _ = proxy.send_event(UserEvent::OpenTab(u.to_string()));
                            (serde_json::json!({"opened": u}), true)
                        } else {
                            (serde_json::json!({"error": "geçersiz url"}), false)
                        }
                    }
                    other => (serde_json::json!({"error": format!("bilinmeyen araç: {}", other)}), false),
                }
            };
            steps.push(serde_json::json!({"tool": tc.name, "args": arg_snip, "ok": ok}));
            let prog = serde_json::json!({"step": steps.len(), "tool": tc.name, "args": arg_snip});
            if let Ok(j) = serde_json::to_string(&prog) {
                let _ = proxy.send_event(UserEvent::AgentProgress(j));
            }
            let out_json = serde_json::to_string(&out_val)
                .unwrap_or_else(|_| r#"{"error":"araç çıktısı serileştirilemedi"}"#.to_string());
            messages.push(nim::Msg {
                role: "tool".into(),
                content: out_json,
                tool_calls: None,
                tool_call_id: Some(tc.id.clone()),
            });
        }
        // Arama freni: 4 aramadan sonra hâlâ sayfa okunmadıysa oku.
        if searches >= 4 && !fetched {
            fetched = true; // bir kez uyar
            messages.push(nim::Msg {
                role: "user".into(),
                content: "Yeterince adayın var. Yeni web_search YAPMA; en ilgili 2-3 sonucu fetch_page ile oku, sonra toparla.".into(),
                tool_calls: None,
                tool_call_id: None,
            });
        }
    };
    // Adım limitiyle biterse son toparlama turu.
    let answer = if answer.trim().is_empty() {
        messages.push(nim::Msg {
            role: "user".into(),
            content: "Araç çıktılarına dayanarak Türkçe toparla, kaynak URL'lerini ver. Hiçbir şey bulunamadıysa bunu açıkça söyle.".into(),
            tool_calls: None,
            tool_call_id: None,
        });
        nim::chat(&key, nim::DEFAULT_MODEL, &messages, &serde_json::json!([]), Some(deadline))
            .map(|r| r.content)
            .unwrap_or_else(|e| {
                if evidence.is_empty() {
                    format!("Toparlama hatası: {}. İpucu: ücretsiz kaynaklar kuruduysa üst bardan $Herzaman modunu aç.", e)
                } else {
                    format!(
                        "Özet servisi yoruldu ({}). Ham bulgular:\n{}",
                        e,
                        evidence.join("\n")
                    )
                }
            })
    } else {
        answer
    };
    // Boş cevap + boş kanıt = dürüst "bulunamadı" (model gevelediyse).
    let answer = if answer.trim().is_empty() {
        if evidence.is_empty() {
            "Bu konuda ücretsiz kaynaklarda bir şey bulunamadı. İpucu: üst bardan $Herzaman modunu açıp tekrar dene (Apinex web indeksi girer).".to_string()
        } else {
            format!("Özet çıkarılamadı. Ham bulgular:\n{}", evidence.join("\n"))
        }
    } else {
        answer
    };
    let payload = build_agent_result_payload(
        mode,
        answer,
        steps,
        evidence,
        run_cost_usd,
        fetch::take_cost_usd(),
    );
    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = proxy.send_event(UserEvent::AgentResult(json));
    }
}

fn main() {
    // Açılışta model: kayıtlı varsa yüklenir, yoksa gömülü setle eğitilir.
    let state = Arc::new(Mutex::new(neural::load_or_train()));
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy: EventLoopProxy<UserEvent> = event_loop.create_proxy();
    // Deneysel hasat yuvaları (ana döngüde yaşar, iş bitince düşer).
    let mut harvest_slots: HashMap<u64, HarvestSlot> = HashMap::new();

    let window = WindowBuilder::new()
        .with_title("Nöral Web")
        .with_inner_size(LogicalSize::new(1360.0, 880.0))
        .build(&event_loop)
        .expect("pencere açılamadı");

    // Ana döngü için yedek tutamaç (IPC gövdesi proxy'yi taşır).
    let proxy_loop = proxy.clone();

    let webview = WebViewBuilder::new()
        .with_html(SHELL_HTML)
        .with_devtools(cfg!(debug_assertions))
        .with_ipc_handler(move |req: wry::http::Request<String>| {
            let r: IpcReq = match serde_json::from_str(req.body()) {
                Ok(p) => p,
                Err(_) => return,
            };
            if r.cmd == "click" {
                // Tıklamayla online öğrenme: tıklanan > üstte atlananlar.
                if let Some(clicked) = r.feats {
                    if !r.skipped.is_empty() {
                        let st = state.clone();
                        std::thread::spawn(move || {
                            if let Ok(mut s) = st.lock() {
                                neural::learn_click(&mut s.net, clicked, &r.skipped);
                                s.clicks += 1;
                                s.version += 1;
                                neural::save(&s);
                            }
                        });
                    }
                }
                return;
            }
            if r.cmd == "savekey" {
                // Servis API anahtarını exe yanına kaydeder (brave / apinex).
                let proxy = proxy.clone();
                let (service, key) = (r.service.clone(), r.key.trim().to_string());
                std::thread::spawn(move || {
                    let mut ok = false;
                    if (service == "brave"
                        || service == "apinex"
                        || service == "exa"
                        || service == "tavily"
                        || service == "serper"
                        || service == "langsearch"
                        || service == "nim")
                        && !key.is_empty()
                        && key.len() < 300
                    {
                        if service == "nim" {
                            let _ = std::fs::create_dir_all(nim::appdata_dir());
                        }
                        ok = std::fs::write(key_path(&service), &key).is_ok();
                    }
                    let payload = serde_json::json!({
                        "saved": ok,
                        "brave": has_key("brave"),
                        "apinex": has_key("apinex"),
                        "exa": has_key("exa"),
                        "tavily": has_key("tavily"),
                        "serper": has_key("serper"),
                        "langsearch": has_key("langsearch"),
                        "nim": nim::nim_key().is_some(),
                    });
                    if let Ok(json) = serde_json::to_string(&payload) {
                        let _ = proxy.send_event(UserEvent::KeyStatus(json));
                    }
                });
                return;
            }
            if r.cmd == "keystatus" {
                let proxy = proxy.clone();
                std::thread::spawn(move || {
                    let payload = serde_json::json!({
                        "saved": false,
                        "brave": has_key("brave"),
                        "apinex": has_key("apinex"),
                        "exa": has_key("exa"),
                        "tavily": has_key("tavily"),
                        "serper": has_key("serper"),
                        "langsearch": has_key("langsearch"),
                        "nim": nim::nim_key().is_some(),
                    });
                    if let Ok(json) = serde_json::to_string(&payload) {
                        let _ = proxy.send_event(UserEvent::KeyStatus(json));
                    }
                });
                return;
            }
            if r.cmd == "agent" && !r.message.trim().is_empty() {
                // Agentic sohbet: NIM anahtarı dış depodan okunur.
                let proxy = proxy.clone();
                let (mode, message, history) = (r.mode.clone(), r.message.clone(), r.history.clone());
                let apx = r.apx.unwrap_or(1).min(2);
                let harvest_on = r.harvest;
                std::thread::spawn(move || match nim::nim_key() {
                    Some(key) => run_agent(proxy, key, mode, message, history, apx, harvest_on),
                    None => {
                        let payload = serde_json::json!({
                            "mode": if mode == "osint" { "osint" } else { "arastirma" },
                            "model": nim::DEFAULT_MODEL,
                            "answer": "NIM anahtarı yok. Soldaki panelden anahtarını kaydet, sonra tekrar dene.",
                            "steps": [],
                            "need_key": true,
                        });
                        if let Ok(json) = serde_json::to_string(&payload) {
                            let _ = proxy.send_event(UserEvent::AgentResult(json));
                        }
                    }
                });
                return;
            }
            if r.cmd == "testmode" {
                let st = state.clone();
                let proxy = proxy.clone();
                std::thread::spawn(move || {
                    let s = st.lock().map(|g| g.clone()).unwrap_or_else(|_| neural::load_or_train());
                    let probes = neural::self_test(&s.net);
                    let pass = probes.iter().filter(|p| p.pass).count();
                    let payload = serde_json::json!({
                        "arch": s.net.arch,
                        "params": s.net.params,
                        "net": s.net,
                        "probes": probes,
                        "training": {
                            "base_pairs": neural::BASE_PAIRS.len(),
                            "base_epochs": neural::BASE_EPOCHS,
                            "version": s.version,
                            "clicks": s.clicks,
                            "passed": pass,
                        },
                    });
                    if let Ok(json) = serde_json::to_string(&payload) {
                        let _ = proxy.send_event(UserEvent::TestResult(json));
                    }
                });
                return;
            }
            if r.cmd == "research" && !r.query.trim().is_empty() {
                let proxy = proxy.clone();
                let st = state.clone();
                let query = r.query.clone();
                let deep = r.depth.unwrap_or(1) == 1;
                let apx = r.apx.unwrap_or(1).min(2);
                // Ağı bloklamamak için arka planda çalışır, bitince UI'a iter.
                std::thread::spawn(move || {
                    let t0 = Instant::now();
                    // Önbellek YOK: her arama canlı (kötü veri kalıcı olmasın diye).
                    let (mut cands, mut sources, mut silent, cost) = fetch::live_search(&query, deep, apx);
                    // Duvar yedekleri: ureq boşsa gizli hasat dene (rank öncesi, paralel).
                    let need_g = !sources.iter().any(|s| s.starts_with("Google("));
                    let need_y = !sources.iter().any(|s| s.starts_with("Yandex("));
                    let need_e = !sources.iter().any(|s| s.starts_with("Ecosia("));
                    let need_q = !sources.iter().any(|s| s.starts_with("Qwant("));
                    let need_s = !sources.iter().any(|s| s.starts_with("Startpage("));
                    let need_m = !sources.iter().any(|s| s.starts_with("Mojeek("));
                    let (pg, py, pe) = (proxy.clone(), proxy.clone(), proxy.clone());
                    let (pq, ps, pm) = (proxy.clone(), proxy.clone(), proxy.clone());
                    let (qg, qy, qe) = (query.clone(), query.clone(), query.clone());
                    let (qq, qs, qm) = (query.clone(), query.clone(), query.clone());
                    let hg = std::thread::spawn(move || {
                        if need_g {
                            let url = format!(
                                "https://www.google.com/search?q={}&num=20&hl=tr",
                                fetch::enc(&qg)
                            );
                            harvest_page_blocking(&pg, url, "Google-H")
                        } else {
                            (Vec::new(), None)
                        }
                    });
                    let hy = std::thread::spawn(move || {
                        if need_y {
                            let url = format!(
                                "https://yandex.com.tr/search/?text={}",
                                fetch::enc(&qy)
                            );
                            harvest_page_blocking(&py, url, "Yandex-H")
                        } else {
                            (Vec::new(), None)
                        }
                    });
                    let he = std::thread::spawn(move || {
                        if need_e {
                            let url = format!(
                                "https://www.ecosia.org/search?q={}",
                                fetch::enc(&qe)
                            );
                            harvest_page_blocking(&pe, url, "Ecosia-H")
                        } else {
                            (Vec::new(), None)
                        }
                    });
                    let hq = std::thread::spawn(move || {
                        if need_q {
                            let url = format!("https://www.qwant.com/?q={}", fetch::enc(&qq));
                            harvest_page_blocking(&pq, url, "Qwant-H")
                        } else {
                            (Vec::new(), None)
                        }
                    });
                    let hs = std::thread::spawn(move || {
                        if need_s {
                            let url = format!(
                                "https://www.startpage.com/sp/search?query={}",
                                fetch::enc(&qs)
                            );
                            harvest_page_blocking(&ps, url, "Startpage-H")
                        } else {
                            (Vec::new(), None)
                        }
                    });
                    let hm = std::thread::spawn(move || {
                        if need_m {
                            let url = format!("https://www.mojeek.com/search?q={}", fetch::enc(&qm));
                            harvest_page_blocking(&pm, url, "Mojeek-H")
                        } else {
                            (Vec::new(), None)
                        }
                    });
                    let (h_g, n_g) = hg.join().unwrap_or_default();
                    let (h_y, n_y) = hy.join().unwrap_or_default();
                    let (h_e, n_e) = he.join().unwrap_or_default();
                    let (h_q, n_q) = hq.join().unwrap_or_default();
                    let (h_s, n_s) = hs.join().unwrap_or_default();
                    let (h_m, n_m) = hm.join().unwrap_or_default();
                    let mut merge = |h: Vec<(String, String)>,
                                     neden: Option<String>,
                                     etiket: &str,
                                     kaynak: &str| {
                        if !h.is_empty() {
                            let mut n = 0;
                            for (t, u) in h {
                                cands.push(research::Candidate {
                                    title: t,
                                    url: u,
                                    snippet: String::new(),
                                    source: kaynak.into(),
                                    depth: 0,
                                    page: String::new(),
                                });
                                n += 1;
                            }
                            sources.push(format!("{etiket}({n})"));
                            silent.retain(|s| s != etiket);
                        } else if let Some(n) = neden {
                            // Başarısız hasat rapora iz bırakır (BEKLENEN'e dokunmaz, free-form).
                            silent.push(n);
                        }
                    };
                    merge(h_g, n_g, "Google-H", "harvest-google");
                    merge(h_y, n_y, "Yandex-H", "harvest-yandex");
                    merge(h_e, n_e, "Ecosia-H", "harvest-ecosia");
                    merge(h_q, n_q, "Qwant-H", "harvest-qwant");
                    merge(h_s, n_s, "Startpage-H", "harvest-startpage");
                    merge(h_m, n_m, "Mojeek-H", "harvest-mojeek");
                    let was_cached = false;
                    let offline = cands.is_empty();
                    let cands = if offline {
                        research::mock_candidates(&query)
                    } else {
                        cands
                    };
                    let mut srcs = sources;
                    if offline {
                        srcs = vec!["çevrimdışı-yedek".to_string()];
                    }
                    let (snap_net, model) = match st.lock() {
                        Ok(s) => (
                            s.net.clone(),
                            neural::ModelInfo {
                                version: s.version,
                                clicks: s.clicks,
                                trained: true,
                            },
                        ),
                        Err(_) => (
                            neural::net(),
                            neural::ModelInfo {
                                version: 0,
                                clicks: 0,
                                trained: false,
                            },
                        ),
                    };
                    let results = research::rank(&research::NeuralRank, &snap_net, &query, cands);
                    let report = research::Report {
                        candidates: results.len(),
                        sources: srcs,
                        elapsed_ms: t0.elapsed().as_millis(),
                        engine: "mlp-8-16-8-1 + bm25/cos".to_string(),
                        net: snap_net,
                        model,
                        depth: if deep { 1 } else { 0 },
                        silent,
                        cost_usd: (cost * 100000.0).round() / 100000.0,
                        cached: was_cached,
                        results,
                        query,
                    };
                    if let Ok(json) = serde_json::to_string(&report) {
                        let _ = proxy.send_event(UserEvent::ResearchResult(json));
                    }
                });
            }
        })
        .build(&window)
        .expect("webview açılamadı");

    event_loop.run(move |event, event_loop, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => (),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            Event::UserEvent(UserEvent::ResearchResult(json)) => {
                let js = format!("window.__noralPush({})", json);
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UserEvent::TestResult(json)) => {
                let js = format!("window.__noralTest({})", json);
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UserEvent::KeyStatus(json)) => {
                let js = format!("window.__noralKeys({})", json);
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UserEvent::AgentProgress(json)) => {
                let js = format!("window.__noralAgentProgress({})", json);
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UserEvent::AgentResult(json)) => {
                let js = format!("window.__noralAgentResult({})", json);
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UserEvent::OpenTab(url)) => {
                // Son kapı: güvensiz şema açılmaz, durum satırında uyarılır.
                if !url_izinli(&url) {
                    let _ = webview.evaluate_script(
                        "document.getElementById('stxt').textContent='engellendi: güvensiz şema'",
                    );
                    return;
                }
                let esc = url.replace('\\', "\\\\").replace('"', "\\\"");
                let js = format!("window.__noralOpen(\"{}\")", esc);
                let _ = webview.evaluate_script(&js);
            }
            // Deneysel hasatçı: gizli pencerede gerçek tarayıcıyla aç.
            Event::UserEvent(UserEvent::HarvestReq { id, url, tx }) => {
                if harvest_slots.len() >= 3 {
                    let _ = tx.send("{\"error\":\"hasat yoğunluğu\"}".to_string());
                    return;
                }
                let win = match WindowBuilder::new()
                    .with_title("noral-hasat")
                    .with_visible(false)
                    .with_inner_size(LogicalSize::new(1280.0, 900.0))
                    .build(event_loop)
                {
                    Ok(w) => w,
                    Err(_) => {
                        let _ = tx.send("{\"error\":\"pencere açılamadı\"}".to_string());
                        return;
                    }
                };
                let px = proxy_loop.clone();
                // Google URL'sinde çerez aşısı + hasat birlikte koşar.
                let init = if url.contains("google.") {
                    format!("{GOOGLE_INIT}{HARVEST_JS}")
                } else {
                    HARVEST_JS.to_string()
                };
                let view = match WebViewBuilder::new()
                    .with_url(&url)
                    .with_initialization_script(&init)
                    .with_ipc_handler(move |req: wry::http::Request<String>| {
                        let body = req.body().clone();
                        if body.contains("\"title\"") || body.contains("\"error\"") {
                            let _ = px.send_event(UserEvent::HarvestDone { id, json: body });
                        }
                    })
                    .build(&win)
                {
                    Ok(v) => v,
                    Err(_) => {
                        let _ = tx.send("{\"error\":\"görünüm açılamadı\"}".to_string());
                        return;
                    }
                };
                harvest_slots.insert(id, HarvestSlot { _win: win, _view: view, tx });
            }
            Event::UserEvent(UserEvent::HarvestDone { id, json }) => {
                if let Some(slot) = harvest_slots.remove(&id) {
                    let _ = slot.tx.send(json);
                }
            }
            Event::UserEvent(UserEvent::HarvestTimeout { id }) => {
                // Yuvayı düşürmeden önce bekleyen alıcıya haber ver (kör beklemesin).
                // Süresiz sayı yok — ileti tüm harvest-search beklemeleriyle tutarlı.
                if let Some(slot) = harvest_slots.remove(&id) {
                    let _ = slot.tx.send("{\"error\":\"hasat zaman aşımı\"}".to_string());
                }
            }
            _ => (),
        }
    });
}

#[cfg(test)]
mod harvest_tests {
    use super::*;

    #[test]
    fn hasat_link_suzgeci() {
        // Karışık hasat çıktısı: 2 geçerli + elenenler.
        let json = r#"{"title":"test arama","text":"x","meta":"","links":[
            {"t":"Birinci Başlık","u":"https://example.com/sayfa1"},
            {"t":"","u":"https://ornek.com/bos-baslik"},
            {"t":"Google iç","u":"https://www.google.com/url?q=https://example.com/cozulmus%3Fid%3D5&sa=U"},
            {"t":"Reklam","u":"https://www.google.com/aclk?sa=L"},
            {"t":"Boş","u":""},
            {"t":"JS","u":"javascript:void(0)"},
            {"t":"Resim","u":"https://example.com/kedi.jpg"}
        ]}"#;
        let r = parse_harvest_links(json);
        assert_eq!(r.len(), 3);
        assert_eq!(r[0], ("Birinci Başlık".to_string(), "https://example.com/sayfa1".to_string()));
        // Başlık boşsa URL başlık olur.
        assert_eq!(r[1].0, "https://ornek.com/bos-baslik");
        // /url?q= çözülür.
        assert_eq!(r[2].1, "https://example.com/cozulmus?id=5");
        // Hata JSON'u sessiz boş döner.
        assert!(parse_harvest_links(r#"{"error":"hasat yoğunluğu"}"#).is_empty());
        // Bozuk JSON sessiz boş döner.
        assert!(parse_harvest_links("bu json değil").is_empty());
    }

    #[test]
    fn hasat_consent_bos_doner() {
        // Rıza/duvar sayfası: başlıkta Consent geçerse boş.
        let consent = r#"{"title":"Consent","text":"...","links":[
            {"t":"x","u":"https://consent.google.com/x"}
        ]}"#;
        assert!(parse_harvest_links(consent).is_empty());
        // Sorry sayfası da boş döner.
        let sorry = r#"{"title":"Sorry...","text":"captcha","links":[
            {"t":"a","u":"https://www.google.com/sorry/x"}
        ]}"#;
        assert!(parse_harvest_links(sorry).is_empty());
        // Hep google.com linkleri elenince boş kalır.
        let hep_google = r#"{"title":"test","text":"x","links":[
            {"t":"a","u":"https://www.google.com/search?q=test"},
            {"t":"b","u":"https://consent.google.com/m"}
        ]}"#;
        assert!(parse_harvest_links(hep_google).is_empty());
    }

    #[test]
    fn hasat_bos_nedeni() {
        // Yoğunluk hatası → yoğun izi.
        assert_eq!(
            harvest_bos_neden(Some(r#"{"error":"hasat yoğunluğu"}"#), "Google-H"),
            "Google-H(yoğun)"
        );
        // Timeout bildirimi (HarvestTimeout yuvası) → zaman-aşımı izi.
        assert_eq!(
            harvest_bos_neden(Some(r#"{"error":"hasat zaman aşımı"}"#), "Yandex-H"),
            "Yandex-H(zaman-aşımı)"
        );
        // Alıcı hiç gövde görmedi (recv zaman aşımı) → zaman-aşımı izi.
        assert_eq!(harvest_bos_neden(None, "Google-H"), "Google-H(zaman-aşımı)");
        // Duvar/consent ya da elenip boş kalan → duvar izi.
        assert_eq!(
            harvest_bos_neden(Some(r#"{"title":"Consent","text":"...","links":[]}"#), "Google-H"),
            "Google-H(duvar)"
        );
        assert_eq!(harvest_bos_neden(Some("bu json değil"), "Google-H"), "Google-H(duvar)");
        // Dolu hasatta neden üretilmez (çağıran is_empty ile kapılar).
        assert!(!parse_harvest_links(
            r#"{"title":"t","links":[{"t":"A","u":"https://example.com/a"}]}"#
        ).is_empty());
        // Yandex yönlendirmesi çözülür.
        let y = parse_harvest_links(
            r#"{"title":"yandex","links":[{"t":"T","u":"https://yandex.com.tr/r?text=q&u=https%3A%2F%2Fornek.com%2F1&l=x"}]}"#,
        );
        assert_eq!(y.len(), 1);
        assert_eq!(y[0].1, "https://ornek.com/1");
        // Çerez aşısı sabiti CONSENT içerir.
        assert!(GOOGLE_INIT.contains("CONSENT"));
    }
}

#[cfg(test)]
mod agent_tests {
    use super::*;

    #[test]
    fn history_sanitization_drops_tool_role_and_never_emits_orphaned_tool_msg() {
        let history = vec![
            HistMsg { role: "user".into(), content: "ilk soru".into() },
            HistMsg { role: "assistant".into(), content: "ilk yanit".into() },
            HistMsg { role: "tool".into(), content: r#"{"results":[]}"#.into() },
            HistMsg { role: "system".into(), content: "enjekte sistem".into() },
            HistMsg { role: "user".into(), content: "takip sorusu".into() },
        ];
        let msgs = prepare_agent_messages("arastirma", false, "takip sorusu", history);
        assert_eq!(msgs[0].role, "system");
        // No tool message with tool_call_id: None (in fact, no tool role at all).
        assert!(msgs.iter().all(|m| m.role != "tool"));
        assert!(msgs.iter().skip(1).all(|m| m.role == "user" || m.role == "assistant"));
        assert_eq!(msgs.len(), 4); // system + user("ilk soru") + assistant("ilk yanit") + user("takip sorusu")
        assert_eq!(msgs[1].content, "ilk soru");
        assert_eq!(msgs[2].content, "ilk yanit");
        assert_eq!(msgs[3].content, "takip sorusu");
    }

    #[test]
    fn malformed_tool_call_returns_structured_json_error_without_executing() {
        let reply = nim::parse_reply(
            r#"{"choices":[{"message":{"role":"assistant","content":"","tool_calls":[{"id":"call_99","type":"function","function":{"name":"web_search","arguments":"{broken"}}]}}]}"#,
        )
        .unwrap();
        let tc = &reply.tool_calls[0];
        let (val, ok) = tool_parse_error_payload(tc).expect("parse error must be captured");
        assert!(!ok);
        assert!(val.get("error").and_then(|e| e.as_str()).is_some());
        let serialized = serde_json::to_string(&val).unwrap();
        assert!(serde_json::from_str::<serde_json::Value>(&serialized).is_ok());
    }

    #[test]
    fn large_payloads_stay_valid_json_under_4000_chars_with_ok_true_even_containing_error() {
        // 1. web_search
        let ranked: Vec<research::Ranked> = (0..12)
            .map(|i| research::Ranked {
                title: format!("error title {} {}", i, "x".repeat(200)),
                url: format!("https://example.com/error/{}/{}", i, "a".repeat(300)),
                snippet: format!("error \"quoted\"\nline {}", "s".repeat(400)),
                source: "apinex".into(),
                score: 0.9,
                detail: research::ScoreDetail {
                    bm25: 0.5,
                    cosine: 0.5,
                    authority: 0.5,
                    neural: 0.8,
                    classic_norm: 0.5,
                    mmr_penalty: 0.0,
                },
                feats: [0.0; neural::N_IN],
                hidden: [0.0; neural::H2],
            })
            .collect();
        let ws = build_web_search_payload(ranked);
        let ws_s = serde_json::to_string(&ws).unwrap();
        assert!(ws_s.chars().count() < 4000, "web_search len={}", ws_s.chars().count());
        assert!(serde_json::from_str::<serde_json::Value>(&ws_s).is_ok());
        assert!(ws_s.contains("error"));

        // 2. fetch_page
        let page = fetch::PageData {
            title: format!("HTTP error guide {}", "t".repeat(300)),
            text: format!("error handling \"quotes\"\n{}", "body ".repeat(2000)),
            meta_desc: format!("error meta {}", "m".repeat(500)),
            og_image: format!("https://example.com/{}.png", "i".repeat(400)),
            links: (0..20)
                .map(|i| (format!("error link {} {}", i, "a".repeat(150)), format!("https://example.com/{}/{}", i, "u".repeat(250))))
                .collect(),
        };
        let fp = build_fetch_page_payload(page);
        let fp_s = serde_json::to_string(&fp).unwrap();
        assert!(fp_s.chars().count() < 4000, "fetch_page len={}", fp_s.chars().count());
        assert!(serde_json::from_str::<serde_json::Value>(&fp_s).is_ok());
        assert!(fp_s.contains("error"));

        // 3. apinex_contents
        let apx_md = format!("# error report\n\"escaped\"\n{}", "content ".repeat(1500));
        let apx = build_apinex_contents_payload(&format!("error title {}", "z".repeat(300)), &apx_md);
        let apx_s = serde_json::to_string(&apx).unwrap();
        assert!(apx_s.chars().count() < 4000, "apinex_contents len={}", apx_s.chars().count());
        assert!(serde_json::from_str::<serde_json::Value>(&apx_s).is_ok());
        assert!(apx_s.contains("error"));

        // 4. harvest (valid page containing the word "error" in content -> ok: true)
        let raw_harvest = serde_json::json!({
            "title": format!("error page {}", "h".repeat(300)),
            "text": format!("This page discusses error codes and \"quotes\"\n{}", "w".repeat(5000)),
            "meta": "error meta ".repeat(60),
            "og": "https://example.com/og.png",
            "links": (0..25).map(|i| serde_json::json!({
                "t": format!("error link {}", i),
                "u": format!("https://example.com/p/{}/{}", i, "q".repeat(250)),
            })).collect::<Vec<_>>(),
        })
        .to_string();
        let (hv, hv_ok) = build_harvest_payload(&raw_harvest);
        assert!(hv_ok, "harvest with word 'error' in body must still be ok: true");
        let hv_s = serde_json::to_string(&hv).unwrap();
        assert!(hv_s.chars().count() < 4000, "harvest len={}", hv_s.chars().count());
        assert!(serde_json::from_str::<serde_json::Value>(&hv_s).is_ok());
        assert!(hv_s.contains("error"));

        // Harvest explicit error object -> ok: false
        let (hv_err, hv_err_ok) = build_harvest_payload(r#"{"error":"hasat zaman aşımı"}"#);
        assert!(!hv_err_ok);
        assert_eq!(hv_err["error"], "hasat zaman aşımı");
    }

    #[test]
    fn agent_result_combines_live_search_and_apinex_contents_costs() {
        // Simulate two web_search calls returning costs from live_search (which drains API_COST_MICRO)
        // plus a subsequent apinex_contents call cost left in API_COST_MICRO.
        let mut run_cost_usd = 0.0f64;
        let search_cost_1 = 0.00025;
        let search_cost_2 = 0.00025;
        run_cost_usd += search_cost_1;
        run_cost_usd += search_cost_2;
        let apinex_contents_cost = 0.00005;

        let payload = build_agent_result_payload(
            "arastirma",
            "Yanıt".into(),
            vec![
                serde_json::json!({"tool": "web_search", "args": "q1", "ok": true}),
                serde_json::json!({"tool": "fetch_page", "args": "u1", "ok": true}),
            ],
            vec!["• Kanıt".into()],
            run_cost_usd,
            apinex_contents_cost,
        );
        assert_eq!(payload["cost_usd"], serde_json::json!(0.00055));
        assert_eq!(payload["steps"][0]["ok"], serde_json::json!(true));
        assert_eq!(payload["steps"][1]["ok"], serde_json::json!(true));
    }
}
