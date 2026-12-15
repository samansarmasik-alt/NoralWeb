//! Nöral Web v0.5 — Rust + WebView2 tek exe, derin araştırma kabuğu.

mod fetch;
mod neural;
mod nim;
mod origin;
mod research;

use serde::Deserialize;
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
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
fn key_path(service: &str) -> Option<std::path::PathBuf> {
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
    if let Some(exe_yani) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(file)))
    {
        if exe_yani.exists() {
            return Some(exe_yani);
        }
    }
    nim::appdata_dir().map(|d| d.join(file))
}

fn has_key(service: &str) -> bool {
    let Some(path) = key_path(service) else {
        return false;
    };
    std::fs::read_to_string(path)
        .map(|k| !k.trim().is_empty())
        .unwrap_or(false)
}

fn has_non_empty_host(rest: &str) -> bool {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return false;
    }
    let host_port = authority.rsplit('@').next().unwrap_or("");
    if host_port.is_empty() {
        return false;
    }
    if host_port.starts_with('[') {
        matches!(host_port.find(']'), Some(end) if end > 1)
    } else {
        let host = host_port.split(':').next().unwrap_or("");
        !host.is_empty()
    }
}

/// Sekme URL izni: yalnızca http/https (boş olmayan host ile) veya tam `about:blank` açılır.
/// Kontrol karakterleri, iç boşluklar ve Unicode satır ayırıcıları engellenir.
fn url_izinli(u: &str) -> bool {
    if u.chars()
        .any(|c| c.is_ascii_control() || c.is_control() || c == '\u{2028}' || c == '\u{2029}')
    {
        return false;
    }
    let trimmed = u.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    if trimmed == "about:blank" {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("http://") {
        &trimmed[7..]
    } else if lower.starts_with("https://") {
        &trimmed[8..]
    } else {
        return false;
    };
    has_non_empty_host(rest)
}

/// `UserEvent::OpenTab` için güvenli JS çağrısı üretir (`serde_json::to_string` ile serileştirir).
fn open_tab_script(url: &str) -> Option<String> {
    if !url_izinli(url) {
        return None;
    }
    let literal = serde_json::to_string(url.trim()).ok()?;
    Some(format!("window.__noralOpen({})", literal))
}

/// Ana WebView yalnızca kabuk kökenindeyken JS çalıştırır.
fn eval_if_shell(webview: &wry::WebView, js: &str) {
    if webview
        .url()
        .map(|u| origin::is_shell_origin(&u))
        .unwrap_or(false)
    {
        let _ = webview.evaluate_script(js);
    }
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
        timeout: Duration,
        search_gen: Option<u64>,
    },
    HarvestDone {
        id: u64,
        json: String,
    },
    CancelStaleHarvests {
        active_gen: u64,
    },
}

/// Gizli hasat yuvası: pencere + görünüm düşürülünce kapanır.
struct HarvestSlot {
    _win: tao::window::Window,
    _view: wry::WebView,
    tx: std::sync::mpsc::Sender<String>,
    deadline: Instant,
    search_gen: Option<u64>,
}

/// Sayfa yüklenince ekran verisini toplayıp Rust'a postalar.
/// Gerçek Edge motoru = gerçek TLS parmak izi + JS + çerez = bot duvarları aşılır.
const HARVEST_JS: &str = r#"(function(){
  var sent=false,deb=null,obs=null,fb=null;
  function countLinks(){
    var n=0;
    try{
      var as=document.links;
      for(var i=0;i<as.length;i++){
        var a=as[i];
        if(a.href&&a.href.indexOf('http')===0)n++;
      }
    }catch(e){}
    return n;
  }
  function collect(){
    if(sent)return;
    sent=true;
    if(deb){clearTimeout(deb);deb=null;}
    if(fb){clearTimeout(fb);fb=null;}
    if(obs){try{obs.disconnect();}catch(e){}obs=null;}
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
  function schedule(){
    if(sent)return;
    if(countLinks()>0){
      if(deb)clearTimeout(deb);
      deb=setTimeout(collect,300);
    }
  }
  function start(){
    if(sent)return;
    schedule();
    try{
      if(!obs&&typeof MutationObserver!=='undefined'){
        obs=new MutationObserver(function(){schedule();});
        var root=document.body||document.documentElement||document;
        if(root)obs.observe(root,{childList:true,subtree:true});
      }
    }catch(e){}
  }
  if(document.readyState==='loading'){
    document.addEventListener('DOMContentLoaded',start);
  }else{
    start();
  }
  window.addEventListener('load',schedule);
  fb=setTimeout(collect,6000);
})();"#;

/// Google çerez aşısı: taze WebView profiline rıza çerezi eker (duvarı yumuşatır).
/// HARVEST_JS'ten ÖNCE çalışır; google dışı URL'lerde kullanılmaz.
const GOOGLE_INIT: &str = r#"(function(){
  try{ document.cookie="CONSENT=YES+cb.20230626-15-p0.en+FX+700;domain=.google.com;path=/;max-age=31536000"; }catch(e){}
})();"#;

/// Agentic döngü: NIM + araçlar (web_search / fetch_page / harvest / open_tab).
/// Araçlar varsayılan zayıfken-modundadır (UI'daki $ ayarı geçer).
static NEXT_HARVEST: AtomicU64 = AtomicU64::new(1);
/// Masaüstü araştırma nesil sayacı: yeni sorgu başlayınca eski zenginleştirmeler iptal edilir.
static SEARCH_GEN: AtomicU64 = AtomicU64::new(0);
/// Eşzamanlı gizli WebView yuva sınırı (`harvest_slots` ile birebir).
const MAX_HARVEST_CONCURRENCY: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
struct HarvestJob {
    url: String,
    etiket: &'static str,
    kaynak: &'static str,
}

#[derive(Debug, Clone)]
struct HarvestOutcome {
    etiket: &'static str,
    kaynak: &'static str,
    links: Vec<(String, String)>,
    neden: Option<String>,
}

fn should_harvest_research(deep: bool, harvest_on: bool) -> bool {
    deep && harvest_on
}

fn should_harvest_agent_google(harvest_on: bool, sources: &[String]) -> bool {
    harvest_on && !sources.iter().any(|s| s.starts_with("Google("))
}

/// Derin + hasat açık aramalar için eksik kaynakların hasat kuyruğunu oluşturur.
/// HTTP destekli motorlar (`Google-H`, `Yandex-H`, `Ecosia-H`, `Qwant-H`) önce,
/// yalnızca hasat motorları (`Startpage-H`, `Mojeek-H`) sonra gelir.
fn plan_harvest_jobs(
    query: &str,
    sources: &[String],
    deep: bool,
    harvest_on: bool,
) -> Vec<HarvestJob> {
    if !should_harvest_research(deep, harvest_on) {
        return Vec::new();
    }
    let eq = fetch::enc(query);
    let mut jobs = Vec::new();
    if !sources.iter().any(|s| s.starts_with("Google(")) {
        jobs.push(HarvestJob {
            url: format!("https://www.google.com/search?q={eq}&num=20&hl=tr"),
            etiket: "Google-H",
            kaynak: "harvest-google",
        });
    }
    if !sources.iter().any(|s| s.starts_with("Yandex(")) {
        jobs.push(HarvestJob {
            url: format!("https://yandex.com.tr/search/?text={eq}"),
            etiket: "Yandex-H",
            kaynak: "harvest-yandex",
        });
    }
    if !sources.iter().any(|s| s.starts_with("Ecosia(")) {
        jobs.push(HarvestJob {
            url: format!("https://www.ecosia.org/search?q={eq}"),
            etiket: "Ecosia-H",
            kaynak: "harvest-ecosia",
        });
    }
    if !sources.iter().any(|s| s.starts_with("Qwant(")) {
        jobs.push(HarvestJob {
            url: format!("https://www.qwant.com/?q={eq}"),
            etiket: "Qwant-H",
            kaynak: "harvest-qwant",
        });
    }
    if !sources.iter().any(|s| s.starts_with("Startpage(")) {
        jobs.push(HarvestJob {
            url: format!("https://www.startpage.com/sp/search?query={eq}"),
            etiket: "Startpage-H",
            kaynak: "harvest-startpage",
        });
    }
    if !sources.iter().any(|s| s.starts_with("Mojeek(")) {
        jobs.push(HarvestJob {
            url: format!("https://www.mojeek.com/search?q={eq}"),
            etiket: "Mojeek-H",
            kaynak: "harvest-mojeek",
        });
    }
    jobs
}

/// Hasat işlerini en fazla `max_concurrency` işçiyle çalıştırır; nesil değişince kuyruktakileri bırakır.
fn run_bounded_harvest_queue<F>(
    jobs: Vec<HarvestJob>,
    gen_counter: &AtomicU64,
    my_gen: u64,
    max_concurrency: usize,
    run_one: F,
) -> Vec<HarvestOutcome>
where
    F: Fn(&HarvestJob) -> (Vec<(String, String)>, Option<String>) + Send + Sync,
{
    if jobs.is_empty() || max_concurrency == 0 || gen_counter.load(Ordering::SeqCst) != my_gen {
        return Vec::new();
    }
    let workers = jobs.len().min(max_concurrency);
    let queue: Mutex<VecDeque<(usize, HarvestJob)>> =
        Mutex::new(jobs.into_iter().enumerate().collect());
    let outcomes: Mutex<Vec<(usize, HarvestOutcome)>> = Mutex::new(Vec::new());

    std::thread::scope(|s| {
        for _ in 0..workers {
            let queue = &queue;
            let outcomes = &outcomes;
            let run_one = &run_one;
            s.spawn(move || loop {
                if gen_counter.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                let next = queue.lock().ok().and_then(|mut q| q.pop_front());
                let Some((idx, job)) = next else {
                    break;
                };
                if gen_counter.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                let (links, neden) = run_one(&job);
                if gen_counter.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                if let Ok(mut out) = outcomes.lock() {
                    out.push((
                        idx,
                        HarvestOutcome {
                            etiket: job.etiket,
                            kaynak: job.kaynak,
                            links,
                            neden,
                        },
                    ));
                }
            });
        }
    });

    if gen_counter.load(Ordering::SeqCst) != my_gen {
        return Vec::new();
    }
    let mut collected = outcomes.into_inner().unwrap_or_default();
    collected.sort_by_key(|(idx, _)| *idx);
    collected.into_iter().map(|(_, o)| o).collect()
}

fn merge_harvest_outcomes(
    cands: &mut Vec<research::Candidate>,
    sources: &mut Vec<String>,
    silent: &mut Vec<String>,
    outcomes: Vec<HarvestOutcome>,
) -> usize {
    let mut added = 0usize;
    for outcome in outcomes {
        if !outcome.links.is_empty() {
            let mut n = 0usize;
            for (t, u) in outcome.links {
                cands.push(research::Candidate {
                    title: t,
                    url: u,
                    snippet: String::new(),
                    source: outcome.kaynak.into(),
                    depth: 0,
                    page: String::new(),
                });
                n += 1;
            }
            added += n;
            sources.push(format!("{}({n})", outcome.etiket));
            silent.retain(|s| s != outcome.etiket);
        } else if let Some(n) = outcome.neden {
            // Başarısız hasat rapora iz bırakır (BEKLENEN'e dokunmaz, free-form).
            silent.push(n);
        }
    }
    added
}

fn build_report(
    st: &Arc<Mutex<neural::TrainState>>,
    query: &str,
    deep: bool,
    cost: f64,
    cands: Vec<research::Candidate>,
    sources: Vec<String>,
    silent: Vec<String>,
    elapsed_ms: u128,
) -> research::Report {
    let offline = cands.is_empty();
    let mut cands = if offline {
        research::mock_candidates(query)
    } else {
        cands
    };
    cands.retain(|c| url_izinli(&c.url));
    let srcs = if offline {
        vec!["çevrimdışı-yedek".to_string()]
    } else {
        sources
    };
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
    let results = research::rank(&research::NeuralRank, &snap_net, query, cands);
    research::Report {
        candidates: results.len(),
        sources: srcs,
        elapsed_ms,
        engine: "mlp-8-16-8-1 + bm25/cos".to_string(),
        net: snap_net,
        model,
        depth: if deep { 1 } else { 0 },
        silent,
        cost_usd: (cost * 100000.0).round() / 100000.0,
        cached: false,
        results,
        query: query.to_string(),
    }
}

fn expire_overdue_deadlines<T>(
    slots: &mut HashMap<u64, T>,
    now: Instant,
    deadline_of: impl Fn(&T) -> Instant,
    mut on_expire: impl FnMut(u64, T),
) -> usize {
    let overdue: Vec<u64> = slots
        .iter()
        .filter(|(_, s)| deadline_of(s) <= now)
        .map(|(&id, _)| id)
        .collect();
    let count = overdue.len();
    for id in overdue {
        if let Some(slot) = slots.remove(&id) {
            on_expire(id, slot);
        }
    }
    count
}

fn next_harvest_control_flow<T>(
    slots: &HashMap<u64, T>,
    deadline_of: impl Fn(&T) -> Instant,
) -> ControlFlow {
    match slots.values().map(deadline_of).min() {
        Some(earliest) => ControlFlow::WaitUntil(earliest),
        None => ControlFlow::Wait,
    }
}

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
/// Süre aşımı ana olay döngüsündeki `HarvestSlot.deadline` üzerinden yönetilir (uyuyan watchdog yok).
fn harvest_page_blocking(
    proxy: &EventLoopProxy<UserEvent>,
    url: String,
    etiket: &str,
    search_gen: Option<u64>,
) -> (Vec<(String, String)>, Option<String>) {
    let id = NEXT_HARVEST.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = proxy.send_event(UserEvent::HarvestReq {
        id,
        url,
        tx,
        timeout: Duration::from_secs(14),
        search_gen,
    });
    match rx.recv_timeout(Duration::from_secs(15)) {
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
    harvest_page_blocking(proxy, url, "Google-H", None)
}

fn run_agent(
    proxy: EventLoopProxy<UserEvent>,
    state: Arc<Mutex<neural::TrainState>>,
    key: String,
    mode: String,
    message: String,
    history: Vec<HistMsg>,
    apx: u8,
    harvest_on: bool,
) {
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
    let start = std::time::Instant::now();
    // Aynı mesaj hem geçmişte hem güncelde gelirse tekille (ardışık kopya 500 yapıyor).
    let mut history = history;
    while history
        .last()
        .map(|h| h.content.trim() == message.trim() && !message.trim().is_empty())
        .unwrap_or(false)
    {
        history.pop();
    }
    for h in history.iter().rev().take(10).collect::<Vec<_>>().into_iter().rev() {
        let role = if h.role == "assistant" || h.role == "tool" {
            h.role.clone()
        } else {
            "user".into()
        };
        messages.push(nim::Msg {
            role,
            content: h.content.chars().take(2000).collect(),
            tool_calls: None,
            tool_call_id: None,
        });
    }
    messages.push(nim::Msg {
        role: "user".into(),
        content: message.chars().take(2000).collect(),
        tool_calls: None,
        tool_call_id: None,
    });
    let tools = nim::tools_schema(harvest_on);
    let mut steps: Vec<serde_json::Value> = Vec::new();
    // Kanıt havuzu: özet turu patlarsa ham bulgularla düşülür.
    let mut evidence: Vec<String> = Vec::new();
    let mut searches = 0u32;
    let mut fetched = false;
    // Ajan aramaları nöral ağla sıralanır (paylaşılan bellek durumundan anlık kopya alınır).
    let snap_net = match state.lock() {
        Ok(s) => s.net.clone(),
        Err(poisoned) => poisoned.into_inner().net.clone(),
    };
    // Tekrar-sorgu freni: aynı sorgu bir kez aranır.
    let mut seen_q: std::collections::HashSet<String> = std::collections::HashSet::new();
    let answer = loop {
        if start.elapsed().as_secs() > 300 {
            break "Süre doldu (5 dk); bulduklarımla toparlıyorum.".to_string();
        }
        if steps.len() >= nim::MAX_STEPS {
            break String::new();
        }
        let reply = match nim::chat(&key, nim::DEFAULT_MODEL, &messages, &tools) {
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
            let arg_snip = tc.args.to_string().chars().take(120).collect::<String>();
            let out = match tc.name.as_str() {
                "web_search" => {
                    let q = tc.args.get("query").and_then(|x| x.as_str()).unwrap_or("");
                    let qn = q.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
                    if !seen_q.insert(qn.clone()) {
                        // AYNI sorgu tekrarı → çalıştırmadan geri çevir, modele yol göster.
                        serde_json::json!({"error": "bu sorguyu zaten aradın (sonuçlar yukarıda). TEKRAR ARAMA YAPMA; fetch_page ile adayları oku ya da tamamen farklı bir açı dene."}).to_string()
                    } else {
                        searches += 1;
                        // UI'daki $ ayarına saygı (zayıfken: kuruyunca Apinex girer).
                        let (mut cands, mut sources, _, _) = fetch::live_search(q, false, apx);
                        // Google duvar yedeği: yalnızca hasat açıksa ve ureq-Google boşsa gizli hasat dene (rank öncesi).
                        if should_harvest_agent_google(harvest_on, &sources) {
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
                                    c.title.chars().take(90).collect::<String>(),
                                    c.url
                                ));
                            }
                        }
                        let top: Vec<serde_json::Value> = ranked
                            .into_iter()
                            .take(12)
                            .map(|c| {
                                serde_json::json!({
                                    "title": c.title,
                                    "url": c.url,
                                    "snippet": c.snippet.chars().take(220).collect::<String>(),
                                    "source": c.source,
                                    "neural": c.detail.neural,
                                })
                            })
                            .collect();
                        serde_json::json!({ "results": top, "count": top.len() }).to_string()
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
                                    p.title.chars().take(80).collect::<String>(),
                                    p.text.chars().take(300).collect::<String>()
                                ));
                            }
                            serde_json::json!({
                            "title": p.title.chars().take(200).collect::<String>(),
                            "text": p.text.chars().take(2500).collect::<String>(),
                            "meta_desc": p.meta_desc,
                            "og_image": p.og_image,
                            "links": p.links.into_iter().take(14).map(|(a, u)| {
                                serde_json::json!({"anchor": a.chars().take(120).collect::<String>(), "url": u})
                            }).collect::<Vec<_>>(),
                        })
                        .to_string()
                        }
                        // Direkt çekim öldüyse Apinex contents yedeği (bot duvarları için).
                        None => match fetch::apinex_contents(u) {
                            Some((t, md)) => {
                                if evidence.len() < 10 {
                                    evidence.push(format!(
                                        "• SAYFA(yedek) {}: {}",
                                        t.chars().take(80).collect::<String>(),
                                        md.chars().take(300).collect::<String>()
                                    ));
                                }
                                serde_json::json!({
                                    "title": t.chars().take(200).collect::<String>(),
                                    "text": md,
                                    "via": "apinex-contents",
                                    "links": [],
                                })
                                .to_string()
                            }
                            None => serde_json::json!({"error": "sayfa çekilemedi"}).to_string(),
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
                                    let trimmed = u.trim().to_string();
                                    let _ = proxy.send_event(UserEvent::OpenTab(trimmed.clone()));
                                    opened.push(trimmed);
                                }
                            }
                        }
                    }
                    serde_json::json!({"opened": opened, "count": opened.len()}).to_string()
                }
                // Deneysel hasat: gizli gerçek-tarayıcıda ekran verisini çeker.
                "harvest" => {
                    if !harvest_on {
                        serde_json::json!({"error": "deneysel hasat kapalı — ayarlardan aç"}).to_string()
                    } else {
                        let u = tc.args.get("url").and_then(|x| x.as_str()).unwrap_or("");
                        if fetch::validate_public_url(u).is_err() {
                            serde_json::json!({"error": "geçersiz url"}).to_string()
                        } else {
                            let id = NEXT_HARVEST.fetch_add(1, Ordering::Relaxed);
                            let (tx, rx) = std::sync::mpsc::channel();
                            let _ = proxy.send_event(UserEvent::HarvestReq {
                                id,
                                url: u.to_string(),
                                tx,
                                timeout: Duration::from_secs(15),
                                search_gen: None,
                            });
                            match rx.recv_timeout(Duration::from_secs(20)) {
                                Ok(json) => {
                                    if evidence.len() < 10 {
                                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) {
                                            let ti = v.get("title").and_then(|x| x.as_str()).unwrap_or("");
                                            let tx2 = v.get("text").and_then(|x| x.as_str()).unwrap_or("");
                                            evidence.push(format!(
                                                "• HASAT {}: {}",
                                                ti.chars().take(80).collect::<String>(),
                                                tx2.chars().take(300).collect::<String>()
                                            ));
                                        }
                                    }
                                    json
                                }
                                Err(_) => serde_json::json!({"error": "hasat zaman aşımı (15sn)"}).to_string(),
                            }
                        }
                    }
                }
                "open_tab" => {
                    let u = tc.args.get("url").and_then(|x| x.as_str()).unwrap_or("");
                    if url_izinli(u) {
                        let trimmed = u.trim().to_string();
                        let _ = proxy.send_event(UserEvent::OpenTab(trimmed.clone()));
                        serde_json::json!({"opened": trimmed}).to_string()
                    } else {
                        serde_json::json!({"error": "geçersiz url"}).to_string()
                    }
                }
                other => serde_json::json!({"error": format!("bilinmeyen araç: {}", other)}).to_string(),
            };
            steps.push(serde_json::json!({"tool": tc.name, "args": arg_snip, "ok": !out.contains("error")}));
            let prog = serde_json::json!({"step": steps.len(), "tool": tc.name, "args": arg_snip});
            if let Ok(j) = serde_json::to_string(&prog) {
                let _ = proxy.send_event(UserEvent::AgentProgress(j));
            }
            messages.push(nim::Msg {
                role: "tool".into(),
                content: out.chars().take(4000).collect(),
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
        nim::chat(&key, nim::DEFAULT_MODEL, &messages, &serde_json::json!([]))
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
    let payload = serde_json::json!({
        "mode": mode,
        "model": nim::DEFAULT_MODEL,
        "answer": answer,
        "steps": steps,
        "evidence": evidence,
        "cost_usd": (fetch::take_cost_usd() * 100000.0).round() / 100000.0,
    });
    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = proxy.send_event(UserEvent::AgentResult(json));
    }
}

fn main() {
    // Açılışta model: kayıtlı varsa yüklenir, yoksa gömülü setle eğitilir.
    let state = Arc::new(Mutex::new(neural::load_or_train()));
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy: EventLoopProxy<UserEvent> = event_loop.create_proxy();
    // Deneysel hasat yuvaları (ana döngüde yaşar, iş bitince ya da süre dolunca düşer).
    let mut harvest_slots: HashMap<u64, HarvestSlot> = HashMap::new();
    let mut latest_research_gen: u64 = 0;

    let window = WindowBuilder::new()
        .with_title("Nöral Web")
        .with_inner_size(LogicalSize::new(1360.0, 880.0))
        .build(&event_loop)
        .expect("pencere açılamadı");

    // Ana döngü için yedek tutamaç (IPC gövdesi proxy'yi taşır).
    let proxy_loop = proxy.clone();

    let webview = WebViewBuilder::new()
        .with_custom_protocol(origin::SHELL_SCHEME.into(), |_webview_id, req| {
            let path = req.uri().path();
            if path == "/" || path.is_empty() || path == "/index.html" {
                wry::http::Response::builder()
                    .status(wry::http::StatusCode::OK)
                    .header(wry::http::header::CONTENT_TYPE, "text/html; charset=utf-8")
                    .body(Cow::Borrowed(SHELL_HTML.as_bytes()))
                    .unwrap()
            } else {
                wry::http::Response::builder()
                    .status(wry::http::StatusCode::NOT_FOUND)
                    .body(Cow::Borrowed(b"".as_slice()))
                    .unwrap()
            }
        })
        .with_url(origin::SHELL_URL)
        .with_navigation_handler(|url| origin::is_shell_origin(&url))
        .with_devtools(cfg!(debug_assertions))
        .with_ipc_handler(move |req: wry::http::Request<String>| {
            if !origin::is_shell_origin(&req.uri().to_string()) {
                return;
            }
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
                        if let Some(path) = key_path(&service) {
                            ok = nim::write_key_file(&path, &key).is_ok();
                        }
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
                let st = state.clone();
                let proxy = proxy.clone();
                let (mode, message, history) = (r.mode.clone(), r.message.clone(), r.history.clone());
                let apx = r.apx.unwrap_or(1).min(2);
                let harvest_on = r.harvest;
                std::thread::spawn(move || match nim::nim_key() {
                    Some(key) => run_agent(proxy, st, key, mode, message, history, apx, harvest_on),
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
                let harvest_on = r.harvest;
                let my_gen = SEARCH_GEN.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = proxy.send_event(UserEvent::CancelStaleHarvests { active_gen: my_gen });
                // Ağı bloklamamak için arka planda çalışır, HTTP bitince hemen UI'a iter.
                std::thread::spawn(move || {
                    let t0 = Instant::now();
                    // Önbellek YOK: her arama canlı (kötü veri kalıcı olmasın diye).
                    let (mut cands, mut sources, mut silent, cost) = fetch::live_search(&query, deep, apx);
                    if SEARCH_GEN.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    let jobs = plan_harvest_jobs(&query, &sources, deep, harvest_on);
                    if jobs.is_empty() {
                        let report = build_report(
                            &st,
                            &query,
                            deep,
                            cost,
                            cands,
                            sources,
                            silent,
                            t0.elapsed().as_millis(),
                        );
                        if SEARCH_GEN.load(Ordering::SeqCst) == my_gen {
                            if let Ok(json) = serde_json::to_string(&report) {
                                let _ = proxy.send_event(UserEvent::ResearchResult(json));
                            }
                        }
                        return;
                    }
                    // İlk aşama: HTTP sonuçlarını WebView hasadını beklemeden hemen yayınla.
                    let initial_report = build_report(
                        &st,
                        &query,
                        deep,
                        cost,
                        cands.clone(),
                        sources.clone(),
                        silent.clone(),
                        t0.elapsed().as_millis(),
                    );
                    if SEARCH_GEN.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    if let Ok(json) = serde_json::to_string(&initial_report) {
                        let _ = proxy.send_event(UserEvent::ResearchResult(json));
                    }
                    // İkinci aşama: en fazla 3 eşzamanlı gizli WebView ile arka plan zenginleştirme.
                    let outcomes = run_bounded_harvest_queue(
                        jobs,
                        &SEARCH_GEN,
                        my_gen,
                        MAX_HARVEST_CONCURRENCY,
                        |job| harvest_page_blocking(&proxy, job.url.clone(), job.etiket, Some(my_gen)),
                    );
                    if SEARCH_GEN.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    let added = merge_harvest_outcomes(&mut cands, &mut sources, &mut silent, outcomes);
                    if added > 0 && SEARCH_GEN.load(Ordering::SeqCst) == my_gen {
                        let enriched_report = build_report(
                            &st,
                            &query,
                            deep,
                            cost,
                            cands,
                            sources,
                            silent,
                            t0.elapsed().as_millis(),
                        );
                        if SEARCH_GEN.load(Ordering::SeqCst) == my_gen {
                            if let Ok(json) = serde_json::to_string(&enriched_report) {
                                let _ = proxy.send_event(UserEvent::ResearchResult(json));
                            }
                        }
                    }
                });
            }
        })
        .build(&window)
        .expect("webview açılamadı");

    event_loop.run(move |event, event_loop, control_flow| {
        match event {
            Event::NewEvents(StartCause::Init) => (),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control_flow = ControlFlow::Exit;
                return;
            }
            Event::UserEvent(UserEvent::ResearchResult(json)) => {
                let js = format!("window.__noralPush({})", json);
                eval_if_shell(&webview, &js);
            }
            Event::UserEvent(UserEvent::TestResult(json)) => {
                let js = format!("window.__noralTest({})", json);
                eval_if_shell(&webview, &js);
            }
            Event::UserEvent(UserEvent::KeyStatus(json)) => {
                let js = format!("window.__noralKeys({})", json);
                eval_if_shell(&webview, &js);
            }
            Event::UserEvent(UserEvent::AgentProgress(json)) => {
                let js = format!("window.__noralAgentProgress({})", json);
                eval_if_shell(&webview, &js);
            }
            Event::UserEvent(UserEvent::AgentResult(json)) => {
                let js = format!("window.__noralAgentResult({})", json);
                eval_if_shell(&webview, &js);
            }
            Event::UserEvent(UserEvent::OpenTab(url)) => {
                // Son kapı: güvensiz şema açılmaz, durum satırında uyarılır.
                if let Some(js) = open_tab_script(&url) {
                    eval_if_shell(&webview, &js);
                } else {
                    eval_if_shell(
                        &webview,
                        "document.getElementById('stxt').textContent='engellendi: güvensiz şema'",
                    );
                }
            }
            Event::UserEvent(UserEvent::CancelStaleHarvests { active_gen }) => {
                latest_research_gen = latest_research_gen.max(active_gen);
                harvest_slots.retain(|_, slot| {
                    !slot
                        .search_gen
                        .map(|g| g < latest_research_gen)
                        .unwrap_or(false)
                });
            }
            // Deneysel hasatçı: gizli pencerede gerçek tarayıcıyla aç.
            Event::UserEvent(UserEvent::HarvestReq {
                id,
                url,
                tx,
                timeout,
                search_gen,
            }) => {
                if search_gen
                    .map(|g| g < latest_research_gen)
                    .unwrap_or(false)
                {
                    // Eski arama neslinden gelen istek: yuva açmadan bırak.
                } else if fetch::validate_public_url(&url).is_err() {
                    let _ = tx.send("{\"error\":\"geçersiz url\"}".to_string());
                } else if harvest_slots.len() >= MAX_HARVEST_CONCURRENCY {
                    let _ = tx.send("{\"error\":\"hasat yoğunluğu\"}".to_string());
                } else if let Ok(win) = WindowBuilder::new()
                    .with_title("noral-hasat")
                    .with_visible(false)
                    .with_inner_size(LogicalSize::new(1280.0, 900.0))
                    .build(event_loop)
                {
                    let px = proxy_loop.clone();
                    // Google URL'sinde çerez aşısı + hasat birlikte koşar.
                    let init = if url.contains("google.") {
                        format!("{GOOGLE_INIT}{HARVEST_JS}")
                    } else {
                        HARVEST_JS.to_string()
                    };
                    match WebViewBuilder::new()
                        .with_url(&url)
                        .with_navigation_handler(|nav_url| fetch::validate_public_url(&nav_url).is_ok())
                        .with_initialization_script(&init)
                        .with_ipc_handler(move |req: wry::http::Request<String>| {
                            let body = req.body().clone();
                            if body.contains("\"title\"") || body.contains("\"error\"") {
                                let _ = px.send_event(UserEvent::HarvestDone { id, json: body });
                            }
                        })
                        .build(&win)
                    {
                        Ok(view) => {
                            harvest_slots.insert(
                                id,
                                HarvestSlot {
                                    _win: win,
                                    _view: view,
                                    tx,
                                    deadline: Instant::now() + timeout,
                                    search_gen,
                                },
                            );
                        }
                        Err(_) => {
                            let _ = tx.send("{\"error\":\"görünüm açılamadı\"}".to_string());
                        }
                    }
                } else {
                    let _ = tx.send("{\"error\":\"pencere açılamadı\"}".to_string());
                }
            }
            Event::UserEvent(UserEvent::HarvestDone { id, json }) => {
                if let Some(slot) = harvest_slots.remove(&id) {
                    let _ = slot.tx.send(json);
                }
            }
            _ => (),
        }
        expire_overdue_deadlines(
            &mut harvest_slots,
            Instant::now(),
            |s| s.deadline,
            |_, slot| {
                let _ = slot.tx.send("{\"error\":\"hasat zaman aşımı\"}".to_string());
            },
        );
        if *control_flow != ControlFlow::Exit {
            *control_flow = next_harvest_control_flow(&harvest_slots, |s| s.deadline);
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

    #[test]
    fn hasat_kapisi_ve_oncelik() {
        let empty_sources: Vec<String> = Vec::new();
        // Hızlı modda (deep=false) hasat açık olsa bile sıfır iş üretilir.
        assert!(plan_harvest_jobs("rust", &empty_sources, false, true).is_empty());
        // Derin modda hasat kapalıysa (harvest=false) sıfır iş üretilir.
        assert!(plan_harvest_jobs("rust", &empty_sources, true, false).is_empty());
        // Derin + hasat açık: HTTP destekli motorlar önce, Startpage-H ve Mojeek-H sonra.
        let jobs = plan_harvest_jobs("rust", &empty_sources, true, true);
        let labels: Vec<&str> = jobs.iter().map(|j| j.etiket).collect();
        assert_eq!(
            labels,
            vec![
                "Google-H",
                "Yandex-H",
                "Ecosia-H",
                "Qwant-H",
                "Startpage-H",
                "Mojeek-H",
            ]
        );
        // HTTP kaynakları zaten dolu olan motorlar atlanır.
        let partial = vec!["Google(10)".to_string(), "Ecosia(5)".to_string()];
        let jobs2 = plan_harvest_jobs("rust", &partial, true, true);
        let labels2: Vec<&str> = jobs2.iter().map(|j| j.etiket).collect();
        assert_eq!(
            labels2,
            vec!["Yandex-H", "Qwant-H", "Startpage-H", "Mojeek-H"]
        );
        // Ajan Google hasadı yalnızca harvest_on && Google boşsa çalışır.
        assert!(!should_harvest_agent_google(false, &empty_sources));
        assert!(should_harvest_agent_google(true, &empty_sources));
        assert!(!should_harvest_agent_google(true, &partial));
    }

    #[test]
    fn hasat_kuyrugu_uc_yuva_siniri() {
        use std::sync::atomic::AtomicUsize;

        let jobs = plan_harvest_jobs("rust", &[], true, true);
        assert_eq!(jobs.len(), 6);

        let gen = AtomicU64::new(1);
        let active = AtomicUsize::new(0);
        let max_active = AtomicUsize::new(0);
        let ran = AtomicUsize::new(0);

        let outcomes = run_bounded_harvest_queue(jobs, &gen, 1, MAX_HARVEST_CONCURRENCY, |job| {
            let cur = active.fetch_add(1, Ordering::SeqCst) + 1;
            max_active.fetch_max(cur, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(25));
            ran.fetch_add(1, Ordering::SeqCst);
            active.fetch_sub(1, Ordering::SeqCst);
            (
                vec![(
                    format!("{} sonuc", job.etiket),
                    format!("https://example.com/{}", job.etiket),
                )],
                None,
            )
        });

        assert_eq!(ran.load(Ordering::SeqCst), 6);
        assert_eq!(outcomes.len(), 6);
        assert!(
            max_active.load(Ordering::SeqCst) <= MAX_HARVEST_CONCURRENCY,
            "eşzamanlı hasat 3 sınırını aştı: {}",
            max_active.load(Ordering::SeqCst)
        );
        assert_eq!(max_active.load(Ordering::SeqCst), MAX_HARVEST_CONCURRENCY);
        // Sonuçlar öncelik sırasını korur.
        let labels: Vec<&str> = outcomes.iter().map(|o| o.etiket).collect();
        assert_eq!(
            labels,
            vec![
                "Google-H",
                "Yandex-H",
                "Ecosia-H",
                "Qwant-H",
                "Startpage-H",
                "Mojeek-H",
            ]
        );
    }

    #[test]
    fn hasat_nesil_degisince_iptal_edilir() {
        use std::sync::atomic::AtomicUsize;

        let jobs = plan_harvest_jobs("rust", &[], true, true);
        let gen = AtomicU64::new(1);
        let started = AtomicUsize::new(0);
        let (tx, rx) = std::sync::mpsc::channel();

        let outcomes = std::thread::scope(|s| {
            let gen_ref = &gen;
            let started_ref = &started;
            let handle = s.spawn(move || {
                run_bounded_harvest_queue(jobs, gen_ref, 1, MAX_HARVEST_CONCURRENCY, |job| {
                    started_ref.fetch_add(1, Ordering::SeqCst);
                    let _ = tx.send(job.etiket);
                    std::thread::sleep(Duration::from_millis(40));
                    (
                        vec![("T".to_string(), format!("https://example.com/{}", job.etiket))],
                        None,
                    )
                })
            });
            // İlk iş başladıktan sonra yeni sorgu nesline geç.
            let _ = rx.recv_timeout(Duration::from_secs(2));
            gen.store(2, Ordering::SeqCst);
            handle.join().unwrap()
        });

        assert!(outcomes.is_empty(), "eski nesil sonucu yayınlanmamalı");
        assert!(
            started.load(Ordering::SeqCst) <= MAX_HARVEST_CONCURRENCY,
            "kuyruktaki işler yeni nesilden sonra başlatılmamalı: {}",
            started.load(Ordering::SeqCst)
        );
    }

    #[test]
    fn hasat_zaman_asimi_olay_dongusu_temizligi() {
        struct MockSlot {
            deadline: Instant,
            tx: std::sync::mpsc::Sender<String>,
        }

        let now = Instant::now();
        let (tx1, rx1) = std::sync::mpsc::channel();
        let (tx2, rx2) = std::sync::mpsc::channel();
        let mut slots: HashMap<u64, MockSlot> = HashMap::new();
        slots.insert(
            1,
            MockSlot {
                deadline: now - Duration::from_millis(10),
                tx: tx1,
            },
        );
        let future_deadline = now + Duration::from_secs(5);
        slots.insert(
            2,
            MockSlot {
                deadline: future_deadline,
                tx: tx2,
            },
        );

        let expired = expire_overdue_deadlines(
            &mut slots,
            now,
            |s| s.deadline,
            |_, slot| {
                let _ = slot.tx.send("{\"error\":\"hasat zaman aşımı\"}".to_string());
            },
        );
        assert_eq!(expired, 1);
        assert_eq!(slots.len(), 1);
        assert!(slots.contains_key(&2));
        let msg = rx1.try_recv().expect("süresi dolan yuva bildirilmeli");
        assert_eq!(harvest_bos_neden(Some(&msg), "Google-H"), "Google-H(zaman-aşımı)");
        assert!(rx2.try_recv().is_err());

        // Kalan yuva için ControlFlow::WaitUntil en erken son tarihe ayarlanır.
        assert_eq!(
            next_harvest_control_flow(&slots, |s| s.deadline),
            ControlFlow::WaitUntil(future_deadline)
        );

        // Tüm yuvalar bitince ControlFlow::Wait'e dönülür.
        let expired2 = expire_overdue_deadlines(
            &mut slots,
            future_deadline + Duration::from_millis(1),
            |s| s.deadline,
            |_, slot| {
                let _ = slot.tx.send("{\"error\":\"hasat zaman aşımı\"}".to_string());
            },
        );
        assert_eq!(expired2, 1);
        assert!(slots.is_empty());
        assert_eq!(
            next_harvest_control_flow(&slots, |s| s.deadline),
            ControlFlow::Wait
        );
    }

    #[test]
    fn hasat_js_ve_ui_sozlesmesi() {
        assert!(HARVEST_JS.contains("MutationObserver"));
        assert!(HARVEST_JS.contains("300"));
        assert!(HARVEST_JS.contains("6000"));
        assert!(HARVEST_JS.contains("if(sent)return;"));
        assert!(!HARVEST_JS.contains("2000"));
        assert!(!HARVEST_JS.contains("3000"));
        assert!(!HARVEST_JS.contains("12000"));
        assert!(SHELL_HTML.contains("cmd:\"research\",query:q,depth:DEPTH,apx:APX,harvest:HST"));
    }

    #[test]
    fn hasat_birlestirme_ve_zenginlestirme() {
        let mut cands = vec![research::Candidate {
            title: "Mevcut".into(),
            url: "https://example.com/0".into(),
            snippet: "s".into(),
            source: "ddg".into(),
            depth: 0,
            page: String::new(),
        }];
        let mut sources = vec!["DuckDuckGo(1)".to_string()];
        let mut silent = vec!["Google-H".to_string(), "Yandex-H".to_string()];

        // Boş hasat yeni aday eklemez (gereksiz ikinci yayın yok), ama hata izini kaydeder.
        let added_empty = merge_harvest_outcomes(
            &mut cands,
            &mut sources,
            &mut silent,
            vec![HarvestOutcome {
                etiket: "Yandex-H",
                kaynak: "harvest-yandex",
                links: Vec::new(),
                neden: Some("Yandex-H(duvar)".to_string()),
            }],
        );
        assert_eq!(added_empty, 0);
        assert_eq!(cands.len(), 1);
        assert!(silent.contains(&"Yandex-H(duvar)".to_string()));

        // Dolu hasat yeni adayları ekler, sources'a yazar ve etiketi silent'tan temizler.
        let added = merge_harvest_outcomes(
            &mut cands,
            &mut sources,
            &mut silent,
            vec![HarvestOutcome {
                etiket: "Google-H",
                kaynak: "harvest-google",
                links: vec![
                    ("A".to_string(), "https://example.com/a".to_string()),
                    ("B".to_string(), "https://example.com/b".to_string()),
                ],
                neden: None,
            }],
        );
        assert_eq!(added, 2);
        assert_eq!(cands.len(), 3);
        assert!(sources.contains(&"Google-H(2)".to_string()));
        assert!(!silent.iter().any(|s| s == "Google-H"));
    }

    #[test]
    fn url_izinli_validates_schemes_hosts_and_control_chars() {
        assert!(url_izinli("http://example.com"));
        assert!(url_izinli("https://example.com/path?a=1&b=2#top"));
        assert!(url_izinli("  HTTPS://EXAMPLE.COM:443/ok  "));
        assert!(url_izinli("https://[::1]/test"));
        assert!(url_izinli("about:blank"));
        assert!(url_izinli("  about:blank  "));

        for bad in [
            "",
            "   ",
            "ABOUT:BLANK",
            "about:blank#x",
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "file:///etc/passwd",
            "FILE:///C:/Windows/win.ini",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:msgbox(1)",
            "http://",
            "https://",
            "http:///only-path",
            "https://?q=1",
            "http://:80/x",
            "http://user@/x",
            "https://example.com/\nalert(1)",
            "https://example.com/\r\nalert(1)",
            "https://example.com/\tfoo",
            "https://example.com/\0foo",
            "https://example.com/with space",
            "https://example.com/\u{2028}alert(1)",
            "https://example.com/\u{2029}alert(1)",
            "https://example.com\n",
            "https://example.com/ & calc.exe",
        ] {
            assert!(!url_izinli(bad), "expected rejection for {bad:?}");
        }
    }

    #[test]
    fn open_tab_script_serializes_with_serde_json() {
        assert_eq!(
            open_tab_script("  https://example.com/path?q=\"1\"&x=\\2  "),
            Some("window.__noralOpen(\"https://example.com/path?q=\\\"1\\\"&x=\\\\2\")".to_string())
        );
        assert_eq!(
            open_tab_script("about:blank"),
            Some("window.__noralOpen(\"about:blank\")".to_string())
        );
        assert_eq!(open_tab_script("javascript:alert(1)"), None);
        assert_eq!(open_tab_script("https://example.com/\");alert(1);//\n"), None);
        assert_eq!(open_tab_script("https://example.com/\u{2028}alert(1)"), None);
    }
}
