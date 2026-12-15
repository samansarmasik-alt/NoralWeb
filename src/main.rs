//! Nöral Web v0.5 — Rust + WebView2 tek exe, derin araştırma kabuğu.

mod fetch;
mod neural;
mod nim;
mod origin;
mod research;

use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tao::{
    dpi::LogicalSize,
    event::{Event, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
    window::{WindowBuilder, WindowId},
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
    /// research_page için: aktif arama oturumu ve sayfa penceresi
    #[serde(default)]
    search_id: Option<u64>,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
    /// İstemcinin önbelleğindeki NetViz sürümü (değişmediyse ağırlıklar tekrar gönderilmez).
    #[serde(default)]
    net_version: Option<u32>,
}

struct SearchSession {
    search_id: u64,
    #[allow(dead_code)]
    query: String,
    results: Vec<research::Ranked>,
}

#[derive(Default)]
struct SessionStore {
    next_id: u64,
    active: Option<SearchSession>,
}

impl SessionStore {
    fn store(&mut self, query: String, results: Vec<research::Ranked>) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.active = Some(SearchSession {
            search_id: id,
            query,
            results,
        });
        id
    }

    fn page(
        &self,
        search_id: Option<u64>,
        mode: &str,
        offset: usize,
        limit: usize,
    ) -> Option<research::PageResponse> {
        let sess = self.active.as_ref()?;
        if let Some(req_id) = search_id {
            if sess.search_id != req_id {
                return None;
            }
        }
        let page_limit = if limit == 0 {
            research::DEFAULT_PAGE_SIZE
        } else {
            limit
        };
        let norm_mode = if mode == "noral" { "noral" } else { "klasik" };
        let (results, has_more) =
            research::slice_page(&sess.results, norm_mode, offset, page_limit);
        Some(research::PageResponse {
            search_id: sess.search_id,
            mode: norm_mode.to_string(),
            offset,
            limit: page_limit,
            total_results: sess.results.len(),
            has_more,
            results,
        })
    }
}

#[derive(Debug, Serialize)]
struct TestModeTraining {
    base_pairs: usize,
    base_epochs: u32,
    version: u32,
    clicks: u32,
    passed: usize,
}

#[derive(Debug, Serialize)]
struct TestModePayload {
    arch: String,
    params: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    net: Option<neural::NetViz>,
    probes: Vec<neural::Probe>,
    training: TestModeTraining,
}

fn build_testmode_payload(
    s: &neural::TrainState,
    client_net_version: Option<u32>,
) -> TestModePayload {
    let probes = neural::self_test(&s.net);
    let passed = probes.iter().filter(|p| p.pass).count();
    let net = if client_net_version == Some(s.version) {
        None
    } else {
        Some(neural::NetViz::from_spec(&s.net, s.version))
    };
    TestModePayload {
        arch: s.net.arch.clone(),
        params: s.net.params,
        net,
        probes,
        training: TestModeTraining {
            base_pairs: neural::BASE_PAIRS.len(),
            base_epochs: neural::BASE_EPOCHS,
            version: s.version,
            clicks: s.clicks,
            passed,
        },
    }
}

/// JSON metnini ham JS nesne literali yerine güvenli string + `JSON.parse(...)` çağrısına sarar.
fn js_json_call(fn_name: &str, json: &str) -> Option<String> {
    let literal = serde_json::to_string(json).ok()?;
    let safe = literal
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    Some(format!("{}(JSON.parse({}))", fn_name, safe))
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
    ResearchPage(String),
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
        exec_timeout: Duration,
        overall_deadline: Instant,
    },
    HarvestDone {
        id: u64,
        json: String,
    },
    #[allow(dead_code)]
    HarvestTimeout {
        id: u64,
    },
}

const HARVEST_MAX_ACTIVE: usize = 3;
const HARVEST_MAX_QUEUE: usize = 9;
const HARVEST_PAGE_EXEC_TIMEOUT: Duration = Duration::from_secs(14);
const HARVEST_PAGE_QUEUE_BUDGET: Duration = Duration::from_secs(28);
const HARVEST_PAGE_RECV_TIMEOUT: Duration = Duration::from_secs(30);
const HARVEST_AGENT_EXEC_TIMEOUT: Duration = Duration::from_secs(15);
const HARVEST_AGENT_QUEUE_BUDGET: Duration = Duration::from_secs(30);
const HARVEST_AGENT_RECV_TIMEOUT: Duration = Duration::from_secs(32);

const HARVEST_ERR_BUSY: &str = "{\"error\":\"hasat yoğunluğu\"}";
const HARVEST_ERR_TIMEOUT: &str = "{\"error\":\"hasat zaman aşımı\"}";
const HARVEST_ERR_CLOSED: &str = "{\"error\":\"hasat penceresi kapandı\"}";

/// Gizli hasat yuvası: WebView pencereden önce düşürülerek temiz kapanır.
struct HarvestSlot {
    _view: wry::WebView,
    _win: tao::window::Window,
}

struct PendingHarvest {
    id: u64,
    url: String,
    tx: std::sync::mpsc::Sender<String>,
    exec_timeout: Duration,
    overall_deadline: Instant,
}

struct ActiveHarvest<S, W> {
    window_id: W,
    _handle: S,
    tx: std::sync::mpsc::Sender<String>,
    deadline: Instant,
}

/// Sınırlı FIFO hasat havuzu + olay döngüsü zaman aşımı yöneticisi.
struct HarvestPool<S, W> {
    max_active: usize,
    max_queue: usize,
    active: HashMap<u64, ActiveHarvest<S, W>>,
    queue: VecDeque<PendingHarvest>,
}

impl<S, W: Copy + Eq> HarvestPool<S, W> {
    fn new(max_active: usize, max_queue: usize) -> Self {
        Self {
            max_active,
            max_queue,
            active: HashMap::new(),
            queue: VecDeque::new(),
        }
    }

    fn enqueue(&mut self, req: PendingHarvest, now: Instant) -> bool {
        if req.overall_deadline <= now {
            let _ = req.tx.send(HARVEST_ERR_TIMEOUT.to_string());
            return false;
        }
        if self.active.len() >= self.max_active && self.queue.len() >= self.max_queue {
            let _ = req.tx.send(HARVEST_ERR_BUSY.to_string());
            return false;
        }
        self.queue.push_back(req);
        true
    }

    fn dispatch_ready<F>(&mut self, now: Instant, mut open_slot: F)
    where
        F: FnMut(u64, &str) -> Result<(S, W), &'static str>,
    {
        while self.active.len() < self.max_active {
            let Some(req) = self.queue.pop_front() else {
                break;
            };
            if req.overall_deadline <= now {
                let _ = req.tx.send(HARVEST_ERR_TIMEOUT.to_string());
                continue;
            }
            match open_slot(req.id, &req.url) {
                Ok((handle, window_id)) => {
                    let deadline = (now + req.exec_timeout).min(req.overall_deadline);
                    self.active.insert(
                        req.id,
                        ActiveHarvest {
                            window_id,
                            _handle: handle,
                            tx: req.tx,
                            deadline,
                        },
                    );
                }
                Err(err_json) => {
                    let _ = req.tx.send(err_json.to_string());
                }
            }
        }
    }

    fn complete(&mut self, id: u64, json: String) -> bool {
        if let Some(slot) = self.active.remove(&id) {
            let _ = slot.tx.send(json);
            return true;
        }
        false
    }

    fn timeout(&mut self, id: u64) -> bool {
        if let Some(slot) = self.active.remove(&id) {
            let _ = slot.tx.send(HARVEST_ERR_TIMEOUT.to_string());
            return true;
        }
        if let Some(pos) = self.queue.iter().position(|q| q.id == id) {
            if let Some(req) = self.queue.remove(pos) {
                let _ = req.tx.send(HARVEST_ERR_TIMEOUT.to_string());
                return true;
            }
        }
        false
    }

    fn close_window(&mut self, window_id: W) -> bool {
        let id = self
            .active
            .iter()
            .find_map(|(&id, s)| (s.window_id == window_id).then_some(id));
        if let Some(id) = id {
            if let Some(slot) = self.active.remove(&id) {
                let _ = slot.tx.send(HARVEST_ERR_CLOSED.to_string());
                return true;
            }
        }
        false
    }

    fn expire_due(&mut self, now: Instant) -> usize {
        let mut expired = 0;
        let expired_ids: Vec<u64> = self
            .active
            .iter()
            .filter_map(|(&id, s)| (s.deadline <= now).then_some(id))
            .collect();
        for id in expired_ids {
            if let Some(slot) = self.active.remove(&id) {
                let _ = slot.tx.send(HARVEST_ERR_TIMEOUT.to_string());
                expired += 1;
            }
        }
        let mut kept = VecDeque::with_capacity(self.queue.len());
        while let Some(req) = self.queue.pop_front() {
            if req.overall_deadline <= now {
                let _ = req.tx.send(HARVEST_ERR_TIMEOUT.to_string());
                expired += 1;
            } else {
                kept.push_back(req);
            }
        }
        self.queue = kept;
        expired
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.active
            .values()
            .map(|s| s.deadline)
            .chain(self.queue.iter().map(|q| q.overall_deadline))
            .min()
    }
}

/// Sayfa yüklenince ekran verisini toplayıp Rust'a postalar.
/// Gerçek Edge motoru = gerçek TLS parmak izi + JS + çerez = bot duvarları aşılır.
const HARVEST_JS: &str = r#"(function(){
  try{ if(window!==window.top) return; }catch(e){ return; }
  var sent=false;
  function collect(){
    if(sent) return;
    sent=true;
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
            u = fetch::dec(&art[..son]);
        }
        // Yandex yönlendirmesini çöz (/r?...&u=GERÇEK&... — sadece yandex hostunda).
        if u.to_lowercase().contains("yandex.") {
            if let Some(p) = u.find("u=http") {
                let art = &u[p + 2..];
                let son = art.find('&').unwrap_or(art.len());
                u = fetch::dec(&art[..son]);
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
/// Süre takibi ana olay döngüsünde (ControlFlow::WaitUntil) yapılır; uyuyan iş parçacığı bırakmaz.
fn harvest_page_blocking(
    proxy: &EventLoopProxy<UserEvent>,
    url: String,
    etiket: &str,
    search_gen: Option<u64>,
) -> (Vec<(String, String)>, Option<String>) {
    let id = NEXT_HARVEST.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    let overall_deadline = Instant::now() + HARVEST_PAGE_QUEUE_BUDGET;
    let _ = proxy.send_event(UserEvent::HarvestReq {
        id,
        url,
        tx,
        exec_timeout: HARVEST_PAGE_EXEC_TIMEOUT,
        overall_deadline,
    });
    match rx.recv_timeout(HARVEST_PAGE_RECV_TIMEOUT) {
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

const MAX_TOOL_WORKERS: usize = 3;

#[derive(Debug, Default)]
struct ToolOutcome {
    out: String,
    evidence: Vec<String>,
}

enum DesktopNetJob {
    WebSearch { query: String },
    FetchPage { url: String },
    Harvest { url: String },
}

/// Bağımsız ağ işlerini en fazla `max_workers` scoped thread ile paralel yürütür.
/// Tek iş varsa thread açmadan doğrudan çağıran thread üzerinde çalıştırır.
fn run_jobs_bounded<J, C, R, MkCtx, F>(
    jobs: Vec<J>,
    max_workers: usize,
    mut make_ctx: MkCtx,
    exec: F,
) -> Vec<R>
where
    J: Send,
    C: Send,
    R: Send,
    MkCtx: FnMut() -> C,
    F: Fn(&C, J) -> R + Sync,
{
    let total = jobs.len();
    if total == 0 {
        return Vec::new();
    }
    let cap = max_workers.max(1).min(total);
    if cap == 1 {
        let ctx = make_ctx();
        return jobs.into_iter().map(|j| exec(&ctx, j)).collect();
    }
    let queue = std::sync::Mutex::new(jobs.into_iter().enumerate());
    let results: std::sync::Mutex<Vec<Option<R>>> =
        std::sync::Mutex::new((0..total).map(|_| None).collect());

    std::thread::scope(|s| {
        for _ in 0..cap {
            let ctx = make_ctx();
            let queue = &queue;
            let results = &results;
            let exec = &exec;
            s.spawn(move || loop {
                let item = {
                    let mut guard = queue.lock().unwrap();
                    guard.next()
                };
                let Some((pos, job)) = item else {
                    break;
                };
                let res = exec(&ctx, job);
                let mut out_guard = results.lock().unwrap();
                out_guard[pos] = Some(res);
            });
        }
    });

    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("her iş sonuç üretmeli"))
        .collect()
}

/// Bir ajan turunun araç çağrılarını üç aşamada yürütür:
/// 1) Plan (sıralı): seen_q/searches/fetched güncellenir, tekrar sorgular ve yerel araçlar çözülür.
/// 2) Paralel yürütme (en fazla 3 işçi): ağ araçları std::thread::scope ile paralel koşar.
/// 3) Sıralı işleme: evidence (<10), steps, AgentProgress ve tool mesajları özgün sırada yazılır.
#[allow(clippy::too_many_arguments)]
fn execute_desktop_turn<C, MkCtx, ExecNet, OpenTab, EmitProg>(
    tool_calls: &[nim::ToolCall],
    harvest_on: bool,
    seen_q: &mut std::collections::HashSet<String>,
    searches: &mut u32,
    fetched: &mut bool,
    evidence: &mut Vec<String>,
    steps: &mut Vec<serde_json::Value>,
    messages: &mut Vec<nim::Msg>,
    make_ctx: MkCtx,
    exec_net: ExecNet,
    mut open_tab: OpenTab,
    mut emit_progress: EmitProg,
) where
    C: Send,
    MkCtx: FnMut() -> C,
    ExecNet: Fn(&C, DesktopNetJob) -> ToolOutcome + Sync,
    OpenTab: FnMut(&str),
    EmitProg: FnMut(String),
{
    let mut slots: Vec<Option<ToolOutcome>> = (0..tool_calls.len()).map(|_| None).collect();
    let mut net_jobs: Vec<(usize, DesktopNetJob)> = Vec::new();

    // 1) Plan aşaması: sıralı durum güncellemesi, tekrar reddi ve hızlı yerel araçlar.
    for (idx, tc) in tool_calls.iter().enumerate() {
        match tc.name.as_str() {
            "web_search" => {
                let q = tc.args.get("query").and_then(|x| x.as_str()).unwrap_or("");
                let qn = q.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
                if !seen_q.insert(qn) {
                    // AYNI sorgu tekrarı → çalıştırmadan geri çevir, modele yol göster.
                    slots[idx] = Some(ToolOutcome {
                        out: serde_json::json!({"error": "bu sorguyu zaten aradın (sonuçlar yukarıda). TEKRAR ARAMA YAPMA; fetch_page ile adayları oku ya da tamamen farklı bir açı dene."}).to_string(),
                        evidence: Vec::new(),
                    });
                } else {
                    *searches += 1;
                    net_jobs.push((idx, DesktopNetJob::WebSearch { query: q.to_string() }));
                }
            }
            "fetch_page" => {
                *fetched = true;
                let u = tc.args.get("url").and_then(|x| x.as_str()).unwrap_or("");
                net_jobs.push((idx, DesktopNetJob::FetchPage { url: u.to_string() }));
            }
            "open_tabs" => {
                let arr = tc.args.get("urls").and_then(|x| x.as_array());
                let mut opened = Vec::new();
                if let Some(arr) = arr {
                    for it in arr.iter().take(5) {
                        if let Some(u) = it.as_str() {
                            // Yalnızca http/https/about:blank açılır, gerisi elenir.
                            if url_izinli(u) {
                                open_tab(u);
                                opened.push(u.to_string());
                            }
                        }
                    }
                }
                slots[idx] = Some(ToolOutcome {
                    out: serde_json::json!({"opened": opened, "count": opened.len()}).to_string(),
                    evidence: Vec::new(),
                });
            }
            // Deneysel hasat: gizli gerçek-tarayıcıda ekran verisini çeker.
            "harvest" => {
                if !harvest_on {
                    slots[idx] = Some(ToolOutcome {
                        out: serde_json::json!({"error": "deneysel hasat kapalı — ayarlardan aç"}).to_string(),
                        evidence: Vec::new(),
                    });
                } else {
                    let u = tc.args.get("url").and_then(|x| x.as_str()).unwrap_or("");
                    if !(u.starts_with("http://") || u.starts_with("https://")) {
                        slots[idx] = Some(ToolOutcome {
                            out: serde_json::json!({"error": "geçersiz url"}).to_string(),
                            evidence: Vec::new(),
                        });
                    } else {
                        net_jobs.push((idx, DesktopNetJob::Harvest { url: u.to_string() }));
                    }
                }
            }
            "open_tab" => {
                let u = tc.args.get("url").and_then(|x| x.as_str()).unwrap_or("");
                let out = if url_izinli(u) {
                    open_tab(u);
                    serde_json::json!({"opened": u}).to_string()
                } else {
                    serde_json::json!({"error": "geçersiz url"}).to_string()
                };
                slots[idx] = Some(ToolOutcome {
                    out,
                    evidence: Vec::new(),
                });
            }
            other => {
                slots[idx] = Some(ToolOutcome {
                    out: serde_json::json!({"error": format!("bilinmeyen araç: {}", other)}).to_string(),
                    evidence: Vec::new(),
                });
            }
        }
    }

    // 2) Sınırlı paralel yürütme aşaması (en fazla MAX_TOOL_WORKERS = 3 işçi).
    let net_outcomes = run_jobs_bounded(net_jobs, MAX_TOOL_WORKERS, make_ctx, |ctx, (idx, job)| {
        (idx, exec_net(ctx, job))
    });
    for (idx, outcome) in net_outcomes {
        slots[idx] = Some(outcome);
    }

    // 3) Sıralı işleme aşaması: özgün tool_calls sırası korunur.
    for (tc, slot) in tool_calls.iter().zip(slots.into_iter()) {
        let outcome = slot.expect("her araç çağrısı sonuç üretmeli");
        for ev in outcome.evidence {
            if evidence.len() < 10 {
                evidence.push(ev);
            }
        }
        let arg_snip = tc.args.to_string().chars().take(120).collect::<String>();
        steps.push(serde_json::json!({"tool": tc.name, "args": arg_snip, "ok": !outcome.out.contains("error")}));
        let prog = serde_json::json!({"step": steps.len(), "tool": tc.name, "args": arg_snip});
        if let Ok(j) = serde_json::to_string(&prog) {
            emit_progress(j);
        }
        messages.push(nim::Msg {
            role: "tool".into(),
            content: outcome.out.chars().take(4000).collect(),
            tool_calls: None,
            tool_call_id: Some(tc.id.clone()),
        });
    }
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

fn dispatch_queued_harvests(
    harvest_pool: &mut HarvestPool<HarvestSlot, WindowId>,
    event_loop: &EventLoopWindowTarget<UserEvent>,
    proxy_loop: &EventLoopProxy<UserEvent>,
    now: Instant,
) {
    harvest_pool.dispatch_ready(now, |id, url| {
        let win = WindowBuilder::new()
            .with_title("noral-hasat")
            .with_visible(false)
            .with_inner_size(LogicalSize::new(1280.0, 900.0))
            .build(event_loop)
            .map_err(|_| "{\"error\":\"pencere açılamadı\"}")?;
        let window_id = win.id();
        let px = proxy_loop.clone();
        // Google URL'sinde çerez aşısı + hasat birlikte koşar.
        let init = if url.contains("google.") {
            format!("{GOOGLE_INIT}{HARVEST_JS}")
        } else {
            HARVEST_JS.to_string()
        };
        let view = WebViewBuilder::new()
            .with_url(url)
            .with_navigation_handler(|nav_url| fetch::validate_public_url(&nav_url).is_ok())
            .with_initialization_script(&init)
            .with_ipc_handler(move |req: wry::http::Request<String>| {
                let body = req.body().clone();
                if body.contains("\"title\"") || body.contains("\"error\"") {
                    let _ = px.send_event(UserEvent::HarvestDone { id, json: body });
                }
            })
            .build(&win)
            .map_err(|_| "{\"error\":\"görünüm açılamadı\"}")?;
        Ok((HarvestSlot { _view: view, _win: win }, window_id))
    });
}

fn main() {
    // Açılışta model: kayıtlı varsa yüklenir, yoksa gömülü setle eğitilir.
    let state = Arc::new(Mutex::new(neural::load_or_train()));
    let session = Arc::new(Mutex::new(SessionStore::default()));
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy: EventLoopProxy<UserEvent> = event_loop.create_proxy();
    // Deneysel hasat yuvaları + sınırlı FIFO kuyruk (ana döngüde yaşar, iş bitince düşer).
    let mut harvest_pool: HarvestPool<HarvestSlot, WindowId> =
        HarvestPool::new(HARVEST_MAX_ACTIVE, HARVEST_MAX_QUEUE);

    let window = WindowBuilder::new()
        .with_title("Nöral Web")
        .with_inner_size(LogicalSize::new(1360.0, 880.0))
        .build(&event_loop)
        .expect("pencere açılamadı");
    let main_window_id = window.id();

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
                let client_net_version = r.net_version;
                std::thread::spawn(move || {
                    let s = st.lock().map(|g| g.clone()).unwrap_or_else(|_| neural::load_or_train());
                    let payload = build_testmode_payload(&s, client_net_version);
                    if let Ok(json) = serde_json::to_string(&payload) {
                        let _ = proxy.send_event(UserEvent::TestResult(json));
                    }
                });
                return;
            }
            if r.cmd == "research_page" {
                let sess = session.clone();
                let proxy = proxy.clone();
                let search_id = r.search_id;
                let mode = r.mode.clone();
                let offset = r.offset.unwrap_or(0);
                let limit = r.limit.unwrap_or(research::DEFAULT_PAGE_SIZE);
                if let Ok(store) = sess.lock() {
                    if let Some(page) = store.page(search_id, &mode, offset, limit) {
                        if let Ok(json) = serde_json::to_string(&page) {
                            let _ = proxy.send_event(UserEvent::ResearchPage(json));
                        }
                    }
                }
                return;
            }
            if r.cmd == "research" && !r.query.trim().is_empty() {
                let proxy = proxy.clone();
                let st = state.clone();
                let sess = session.clone();
                let query = r.query.clone();
                let mode = r.mode.clone();
                let client_net_version = r.net_version;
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
                    let total_results = results.len();
                    let norm_mode = if mode == "noral" { "noral" } else { "klasik" };
                    let (page_results, has_more) = research::slice_page(
                        &results,
                        norm_mode,
                        0,
                        research::DEFAULT_PAGE_SIZE,
                    );
                    let search_id = sess
                        .lock()
                        .map(|mut s| s.store(query.clone(), results))
                        .unwrap_or(0);
                    let net_viz = if client_net_version == Some(model.version) {
                        None
                    } else {
                        Some(neural::NetViz::from_spec(&snap_net, model.version))
                    };
                    let report = research::Report {
                        candidates: total_results,
                        sources: srcs,
                        elapsed_ms: t0.elapsed().as_millis(),
                        engine: "mlp-8-16-8-1 + bm25/cos".to_string(),
                        net: net_viz,
                        model,
                        depth: if deep { 1 } else { 0 },
                        silent,
                        cost_usd: (cost * 100000.0).round() / 100000.0,
                        cached: was_cached,
                        search_id,
                        offset: 0,
                        limit: research::DEFAULT_PAGE_SIZE,
                        total_results,
                        has_more,
                        results: page_results,
                        query,
                    };
                    if let Ok(json) = serde_json::to_string(&report) {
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
        if *control_flow != ControlFlow::Exit {
            *control_flow = ControlFlow::Wait;
        }
        match event {
            Event::NewEvents(StartCause::Init) => (),
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => (),
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if window_id == main_window_id {
                    *control_flow = ControlFlow::Exit;
                } else if harvest_pool.close_window(window_id) {
                    dispatch_queued_harvests(&mut harvest_pool, event_loop, &proxy_loop, Instant::now());
                }
            }
            Event::UserEvent(UserEvent::ResearchResult(json)) => {
                if let Some(js) = js_json_call("window.__noralPush", &json) {
                    eval_if_shell(&webview, &js);
                }
            }
            Event::UserEvent(UserEvent::ResearchPage(json)) => {
                if let Some(js) = js_json_call("window.__noralPage", &json) {
                    eval_if_shell(&webview, &js);
                }
            }
            Event::UserEvent(UserEvent::TestResult(json)) => {
                if let Some(js) = js_json_call("window.__noralTest", &json) {
                    eval_if_shell(&webview, &js);
                }
            }
            Event::UserEvent(UserEvent::KeyStatus(json)) => {
                if let Some(js) = js_json_call("window.__noralKeys", &json) {
                    eval_if_shell(&webview, &js);
                }
            }
            Event::UserEvent(UserEvent::AgentProgress(json)) => {
                if let Some(js) = js_json_call("window.__noralAgentProgress", &json) {
                    eval_if_shell(&webview, &js);
                }
            }
            Event::UserEvent(UserEvent::AgentResult(json)) => {
                if let Some(js) = js_json_call("window.__noralAgentResult", &json) {
                    eval_if_shell(&webview, &js);
                }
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
            // Deneysel hasatçı: sınırlı FIFO kuyruk + en fazla 3 gizli pencere.
            Event::UserEvent(UserEvent::HarvestReq {
                id,
                url,
                tx,
                exec_timeout,
                overall_deadline,
            }) => {
                if fetch::validate_public_url(&url).is_err() {
                    let _ = tx.send("{\"error\":\"geçersiz url\"}".to_string());
                } else {
                    let now = Instant::now();
                    harvest_pool.expire_due(now);
                    let req = PendingHarvest {
                        id,
                        url,
                        tx,
                        exec_timeout,
                        overall_deadline,
                    };
                    if harvest_pool.enqueue(req, now) {
                        dispatch_queued_harvests(&mut harvest_pool, event_loop, &proxy_loop, now);
                    }
                }
            }
            Event::UserEvent(UserEvent::HarvestDone { id, json }) => {
                if harvest_pool.complete(id, json) {
                    dispatch_queued_harvests(&mut harvest_pool, event_loop, &proxy_loop, Instant::now());
                }
            }
            Event::UserEvent(UserEvent::HarvestTimeout { id }) => {
                if harvest_pool.timeout(id) {
                    dispatch_queued_harvests(&mut harvest_pool, event_loop, &proxy_loop, Instant::now());
                }
            }
            _ => (),
        }
        if *control_flow != ControlFlow::Exit {
            let now = Instant::now();
            if harvest_pool.expire_due(now) > 0 {
                dispatch_queued_harvests(&mut harvest_pool, event_loop, &proxy_loop, now);
            }
            *control_flow = match harvest_pool.next_deadline() {
                Some(deadline) => ControlFlow::WaitUntil(deadline),
                None => ControlFlow::Wait,
            };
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
    fn oturum_sayfalama_ve_mod_sirasi() {
        let spec = neural::net();
        let cands: Vec<research::Candidate> = (0..75)
            .map(|i| research::Candidate {
                title: format!("Örnek sonuç {}", i),
                url: format!("https://site{}.example.com/{}", i, i),
                snippet: format!("açıklama metni {}", i),
                source: if i % 2 == 0 { "github".into() } else { "ddg".into() },
                depth: 0,
                page: String::new(),
            })
            .collect();
        let ranked = research::rank(&research::NeuralRank, &spec, "ornek sonuc", cands);
        let mut store = SessionStore::default();
        let sid1 = store.store("ornek sonuc".into(), ranked.clone());
        assert_eq!(sid1, 1);

        // İlk sayfa + sonraki sayfa
        let p0 = store.page(Some(sid1), "klasik", 0, 30).unwrap();
        assert_eq!(p0.results.len(), 30);
        assert!(p0.has_more);
        assert_eq!(p0.total_results, 75);

        let p1 = store.page(Some(sid1), "klasik", 30, 30).unwrap();
        assert_eq!(p1.results.len(), 30);
        assert!(p1.has_more);

        let p2 = store.page(Some(sid1), "klasik", 60, 30).unwrap();
        assert_eq!(p2.results.len(), 15);
        assert!(!p2.has_more);

        // Mod değişimi: nöral sıralama azalan olmalı
        let pn = store.page(Some(sid1), "noral", 0, 30).unwrap();
        assert_eq!(pn.mode, "noral");
        for w in pn.results.windows(2) {
            assert!(
                research::mode_key(&w[0], "noral") >= research::mode_key(&w[1], "noral")
            );
        }

        // Eski search_id reddedilir
        let sid2 = store.store("yeni sorgu".into(), ranked);
        assert_eq!(sid2, 2);
        assert!(store.page(Some(sid1), "klasik", 0, 30).is_none());
    }

    #[test]
    fn testmode_surum_kapisi_ve_click_sonrasi_yenileme() {
        let mut st = neural::TrainState {
            net: neural::net(),
            version: 1,
            clicks: 0,
        };
        // İlk istekte istemcide sürüm yok → NetViz gönderilir
        let first = build_testmode_payload(&st, None);
        assert!(first.net.is_some());
        let first_json = serde_json::to_string(&first).unwrap();
        assert!(first_json.contains("\"net\":{"));
        assert!(!first_json.contains("\"b1\""));

        // Aynı sürümle tekrar → net tamamen atlanır (0 bayt ağırlık)
        let cached = build_testmode_payload(&st, Some(1));
        assert!(cached.net.is_none());
        let cached_json = serde_json::to_string(&cached).unwrap();
        assert!(!cached_json.contains("\"net\""));

        // Tıklama öğrenmesi sürümü artırınca yeni NetViz gönderilir
        neural::learn_click(&mut st.net, neural::BASE_PAIRS[0].0, &[neural::BASE_PAIRS[0].1]);
        st.clicks += 1;
        st.version += 1;
        let updated = build_testmode_payload(&st, Some(1));
        assert_eq!(updated.net.as_ref().map(|n| n.version), Some(2));
    }

    #[test]
    fn js_json_call_guvenli_kacis() {
        let raw = "{\"q\":\"a\\\"b\\n\u{2028}\u{2029}</script>\"}";
        let js = js_json_call("window.__noralPush", raw).unwrap();
        assert!(js.starts_with("window.__noralPush(JSON.parse(\""));
        assert!(js.ends_with("\"))"));
        assert!(!js.contains('\u{2028}'));
        assert!(!js.contains('\u{2029}'));
    }
}

#[cfg(test)]
mod agent_batch_tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    fn mk_tc(id: &str, name: &str, args: serde_json::Value) -> nim::ToolCall {
        nim::ToolCall {
            id: id.to_string(),
            name: name.to_string(),
            args,
        }
    }

    #[test]
    fn ordered_commit_mixed_tools_and_caps() {
        let long_payload = "x".repeat(4500);
        let tool_calls = vec![
            mk_tc("tc-1", "web_search", serde_json::json!({"query": "  Rust   Async "})),
            mk_tc("tc-2", "open_tabs", serde_json::json!({"urls": ["https://a.example", "javascript:alert(1)", "https://b.example"]})),
            mk_tc("tc-3", "web_search", serde_json::json!({"query": "rust async"})), // intra-turn dup
            mk_tc("tc-4", "fetch_page", serde_json::json!({"url": "https://a.example"})),
            mk_tc("tc-5", "harvest", serde_json::json!({"url": "https://c.example"})), // disabled
            mk_tc("tc-6", "open_tab", serde_json::json!({"url": "https://d.example"})),
            mk_tc("tc-7", "unknown_tool", serde_json::json!({})),
        ];

        let mut seen_q = HashSet::new();
        let mut searches = 0u32;
        let mut fetched = false;
        let mut evidence = Vec::new();
        let mut steps = Vec::new();
        let mut messages = Vec::new();
        let mut opened_tabs = Vec::new();
        let mut progress = Vec::new();
        let net_calls = AtomicUsize::new(0);

        execute_desktop_turn(
            &tool_calls,
            false,
            &mut seen_q,
            &mut searches,
            &mut fetched,
            &mut evidence,
            &mut steps,
            &mut messages,
            || (),
            |_, job| {
                net_calls.fetch_add(1, Ordering::SeqCst);
                match job {
                    DesktopNetJob::WebSearch { query } => {
                        // Slower than fetch_page to ensure commit order != completion order.
                        std::thread::sleep(Duration::from_millis(60));
                        ToolOutcome {
                            out: serde_json::json!({"q": query, "pad": long_payload}).to_string(),
                            evidence: (0..8).map(|i| format!("• WS-{i}")).collect(),
                        }
                    }
                    DesktopNetJob::FetchPage { url } => ToolOutcome {
                        out: serde_json::json!({"url": url}).to_string(),
                        evidence: (0..5).map(|i| format!("• FP-{i}")).collect(),
                    },
                    DesktopNetJob::Harvest { .. } => unreachable!("harvest is disabled"),
                }
            },
            |u| opened_tabs.push(u.to_string()),
            |p| progress.push(p),
        );

        // Only 2 network jobs ran (duplicate web_search and local tools never hit exec_net).
        assert_eq!(net_calls.load(Ordering::SeqCst), 2);
        assert_eq!(searches, 1);
        assert!(fetched);
        assert!(seen_q.contains("rust async"));
        assert_eq!(opened_tabs, vec!["https://a.example", "https://b.example", "https://d.example"]);

        // Messages preserve exact tool_calls order, tool_call_id, and 4000-char truncation.
        assert_eq!(messages.len(), 7);
        let ids: Vec<&str> = messages.iter().map(|m| m.tool_call_id.as_deref().unwrap()).collect();
        assert_eq!(ids, vec!["tc-1", "tc-2", "tc-3", "tc-4", "tc-5", "tc-6", "tc-7"]);
        assert!(messages.iter().all(|m| m.role == "tool"));
        assert_eq!(messages[0].content.chars().count(), 4000);
        assert!(messages[2].content.contains("bu sorguyu zaten aradın"));
        assert!(messages[4].content.contains("deneysel hasat kapalı"));
        assert!(messages[6].content.contains("bilinmeyen araç: unknown_tool"));

        // Evidence preserves tool-call order (WS first, then FP) and never exceeds 10.
        assert_eq!(evidence.len(), 10);
        assert_eq!(evidence[0], "• WS-0");
        assert_eq!(evidence[7], "• WS-7");
        assert_eq!(evidence[8], "• FP-0");
        assert_eq!(evidence[9], "• FP-1");

        // Steps and AgentProgress report sequential 1-based step numbers in original order.
        assert_eq!(steps.len(), 7);
        assert_eq!(progress.len(), 7);
        for (i, p) in progress.iter().enumerate() {
            let v: serde_json::Value = serde_json::from_str(p).unwrap();
            assert_eq!(v["step"], i + 1);
            assert_eq!(v["tool"], tool_calls[i].name);
        }

        // Cross-turn duplicate web_search is rejected without invoking network runner.
        let turn2 = vec![mk_tc("tc-8", "web_search", serde_json::json!({"query": "RUST async"}))];
        execute_desktop_turn(
            &turn2,
            false,
            &mut seen_q,
            &mut searches,
            &mut fetched,
            &mut evidence,
            &mut steps,
            &mut messages,
            || (),
            |_, _| panic!("duplicate query must not invoke network runner"),
            |_| {},
            |p| progress.push(p),
        );
        assert_eq!(net_calls.load(Ordering::SeqCst), 2);
        assert_eq!(searches, 1);
        assert_eq!(messages.last().unwrap().tool_call_id.as_deref(), Some("tc-8"));
        assert!(messages.last().unwrap().content.contains("bu sorguyu zaten aradın"));
        let last_prog: serde_json::Value = serde_json::from_str(progress.last().unwrap()).unwrap();
        assert_eq!(last_prog["step"], 8);
    }

    #[test]
    fn single_network_call_runs_on_calling_thread() {
        let caller = std::thread::current().id();
        let tool_calls = vec![mk_tc("tc-1", "fetch_page", serde_json::json!({"url": "https://example.com"}))];
        let mut seen_q = HashSet::new();
        let mut searches = 0u32;
        let mut fetched = false;
        let mut evidence = Vec::new();
        let mut steps = Vec::new();
        let mut messages = Vec::new();

        execute_desktop_turn(
            &tool_calls,
            false,
            &mut seen_q,
            &mut searches,
            &mut fetched,
            &mut evidence,
            &mut steps,
            &mut messages,
            || (),
            |_, _| {
                assert_eq!(std::thread::current().id(), caller);
                ToolOutcome {
                    out: "{}".to_string(),
                    evidence: Vec::new(),
                }
            },
            |_| {},
            |_| {},
        );
        assert_eq!(messages.len(), 1);
    }

    #[test]
    fn bounded_worker_cap_never_exceeds_three() {
        let tool_calls: Vec<nim::ToolCall> = (0..6)
            .map(|i| mk_tc(&format!("tc-{i}"), "fetch_page", serde_json::json!({"url": format!("https://example.com/{i}")})))
            .collect();
        let in_flight = AtomicUsize::new(0);
        let max_in_flight = AtomicUsize::new(0);
        let mut seen_q = HashSet::new();
        let mut searches = 0u32;
        let mut fetched = false;
        let mut evidence = Vec::new();
        let mut steps = Vec::new();
        let mut messages = Vec::new();

        execute_desktop_turn(
            &tool_calls,
            false,
            &mut seen_q,
            &mut searches,
            &mut fetched,
            &mut evidence,
            &mut steps,
            &mut messages,
            || (),
            |_, _| {
                let cur = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                max_in_flight.fetch_max(cur, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(80));
                in_flight.fetch_sub(1, Ordering::SeqCst);
                ToolOutcome {
                    out: "{}".to_string(),
                    evidence: Vec::new(),
                }
            },
            |_| {},
            |_| {},
        );

        let peak = max_in_flight.load(Ordering::SeqCst);
        assert!(peak >= 2, "expected concurrent execution, got peak={peak}");
        assert!(peak <= MAX_TOOL_WORKERS, "exceeded worker cap: peak={peak}");
        assert_eq!(messages.len(), 6);
    }

    #[test]
    fn benchmark_parallel_vs_serial_speedup() {
        let latency = Duration::from_millis(250);

        // 3-call batch (fills all 3 workers): ~250ms parallel vs ~750ms serial (>= 2.5x speedup, < 400ms).
        let three_calls: Vec<nim::ToolCall> = (0..3)
            .map(|i| mk_tc(&format!("s3-{i}"), "web_search", serde_json::json!({"query": format!("query three {i}")})))
            .collect();
        let t_serial_3 = Instant::now();
        for _ in 0..3 {
            std::thread::sleep(latency);
        }
        let serial_3 = t_serial_3.elapsed();

        let mut seen_q = HashSet::new();
        let mut searches = 0u32;
        let mut fetched = false;
        let mut evidence = Vec::new();
        let mut steps = Vec::new();
        let mut messages = Vec::new();
        let t_par_3 = Instant::now();
        execute_desktop_turn(
            &three_calls,
            false,
            &mut seen_q,
            &mut searches,
            &mut fetched,
            &mut evidence,
            &mut steps,
            &mut messages,
            || (),
            |_, _| {
                std::thread::sleep(latency);
                ToolOutcome { out: "{}".to_string(), evidence: Vec::new() }
            },
            |_| {},
            |_| {},
        );
        let par_3 = t_par_3.elapsed();
        let speedup_3 = serial_3.as_secs_f64() / par_3.as_secs_f64();
        eprintln!("desktop 3x250ms: serial={:?} parallel={:?} speedup={:.2}x", serial_3, par_3, speedup_3);
        assert!(par_3 < Duration::from_millis(400), "3-call batch too slow: {par_3:?}");
        assert!(speedup_3 >= 2.5, "expected >=2.5x speedup on 3-call batch, got {speedup_3:.2}x");

        // 4-call batch under worker cap=3: 2 waves -> ~500ms parallel vs ~1000ms serial (~2x speedup).
        let four_calls: Vec<nim::ToolCall> = (0..4)
            .map(|i| mk_tc(&format!("s4-{i}"), "web_search", serde_json::json!({"query": format!("query four {i}")})))
            .collect();
        let serial_4 = latency * 4;
        let t_par_4 = Instant::now();
        execute_desktop_turn(
            &four_calls,
            false,
            &mut seen_q,
            &mut searches,
            &mut fetched,
            &mut evidence,
            &mut steps,
            &mut messages,
            || (),
            |_, _| {
                std::thread::sleep(latency);
                ToolOutcome { out: "{}".to_string(), evidence: Vec::new() }
            },
            |_| {},
            |_| {},
        );
        let par_4 = t_par_4.elapsed();
        let speedup_4 = serial_4.as_secs_f64() / par_4.as_secs_f64();
        eprintln!("desktop 4x250ms (cap=3): serial={:?} parallel={:?} speedup={:.2}x", serial_4, par_4, speedup_4);
        assert!(par_4 < Duration::from_millis(700), "4-call batch appears sequential: {par_4:?}");
        assert!(speedup_4 >= 1.7, "expected clear parallel speedup on 4-call batch, got {speedup_4:.2}x");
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
