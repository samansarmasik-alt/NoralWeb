//! NoralWeb CLI — çekirdeğin terminal cephesi (Windows + Linux).
//!
//! Çekirdek (fetch/research/neural/nim) masaüstünden #[path] ile alınır:
//! kopya YOK, masaüstü gelişince CLI otomatik güncellenir.
//! GUI bağımlılığı yok (ureq-only) — her yerde derlenir.
//!
//! Kullanım:
//!   noral-cli "sorgu" [--fast] [--apx0|--apx1|--apx2] [--limit N] [--json]
//!   noral-cli --agent "soru" [--osint]
//!   noral-cli --testmode
//!   noral-cli --help

#[path = "../../src/fetch.rs"]
mod fetch;
#[path = "../../src/research.rs"]
mod research;
#[path = "../../src/neural.rs"]
mod neural;
#[path = "../../src/nim.rs"]
mod nim;

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

// ---------- renkli terminal sahne (sıfır bağımlılık, ANSI) ----------
const C_RST: &str = "\x1b[0m";
const C_B: &str = "\x1b[1m";
const C_CY: &str = "\x1b[36m";
const C_MG: &str = "\x1b[35m";
const C_YL: &str = "\x1b[33m";
const C_DM: &str = "\x1b[90m";
const C_GN: &str = "\x1b[32m";
const C_RD: &str = "\x1b[31m";

const SURUM: &str = "0.37.0";

/// Renk kararı (çalışma-anı): boru/NO_COLOR/dumb uçta ANSI kapat.
fn renk_acik() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        use std::io::IsTerminal;
        std::env::var_os("NO_COLOR").is_none()
            && std::env::var("TERM").map(|t| t != "dumb").unwrap_or(true)
            && std::io::stdout().is_terminal()
    })
}

struct Pal {
    b: &'static str,
    cy: &'static str,
    mg: &'static str,
    yl: &'static str,
    dm: &'static str,
    gn: &'static str,
    rd: &'static str,
    rst: &'static str,
}

fn pal() -> Pal {
    if renk_acik() {
        Pal { b: C_B, cy: C_CY, mg: C_MG, yl: C_YL, dm: C_DM, gn: C_GN, rd: C_RD, rst: C_RST }
    } else {
        Pal { b: "", cy: "", mg: "", yl: "", dm: "", gn: "", rd: "", rst: "" }
    }
}

/// Terminal genişliği (COLUMNS yoksa 80), kartlar buna göre dizilir.
fn term_w() -> usize {
    std::env::var("COLUMNS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(80).clamp(64, 110)
}

fn kar_say(s: &str) -> usize {
    s.chars().count()
}

/// Uzunsa … ile kırp (Türkçe-güvenli: karakter sayar).
fn kisalt(s: &str, n: usize) -> String {
    if kar_say(s) <= n {
        return s.to_string();
    }
    let mut k: String = s.chars().take(n.saturating_sub(1)).collect();
    k.push('…');
    k
}

/// Kelime-bazlı satırlara böl (uzun tek kelimeyi kırpar).
fn wrap(s: &str, w: usize) -> Vec<String> {
    let mut sat = Vec::new();
    let mut cur = String::new();
    let mut n = 0usize;
    for kel in s.split_whitespace() {
        let kl = kar_say(kel);
        if kl >= w {
            if !cur.is_empty() {
                sat.push(std::mem::take(&mut cur));
                n = 0;
            }
            sat.push(kisalt(kel, w));
            continue;
        }
        if n > 0 && n + 1 + kl > w {
            sat.push(std::mem::take(&mut cur));
            n = 0;
        }
        if n > 0 {
            cur.push(' ');
            n += 1;
        }
        cur.push_str(kel);
        n += kl;
    }
    if !cur.is_empty() {
        sat.push(cur);
    }
    sat
}

/// 10 hücreli skor çubuğu: ████████░░
fn skor_bar(s: f64) -> String {
    let dolu = (s.clamp(0.0, 1.0) * 10.0).round() as usize;
    "█".repeat(dolu) + &"░".repeat(10usize.saturating_sub(dolu))
}

fn skor_renk(p: &Pal, s: f64) -> &'static str {
    if s >= 0.7 {
        p.gn
    } else if s >= 0.4 {
        p.yl
    } else {
        p.rd
    }
}

/// Kutu gövde satırı: `│ içerik (sağa boşluklu) │`. `duz` renksiz uzunluktur.
fn kutu_satir(p: &Pal, ic: usize, duz: usize, renkli: &str) {
    let bos = " ".repeat(ic.saturating_sub(1 + duz));
    println!("{}│{} {}{}{}│{}", p.b, p.rst, renkli, bos, p.b, p.rst);
}

/// Başlıklı kutu: üstte `╭─ başlık ──╮`, altta `╰──╯`.
fn panel(p: &Pal, w: usize, baslik: &str, satirlar: &[String]) {
    let ic = w.saturating_sub(2);
    let b = kisalt(baslik, ic.saturating_sub(4));
    let duz = format!("╭─ {} ", b);
    let dolgu = "─".repeat(ic.saturating_sub(kar_say(&duz)));
    println!("{}╭─ {}{}{} {}{}╮{}", p.b, p.cy, b, p.b, dolgu, p.rst, p.rst);
    for s in satirlar {
        kutu_satir(p, ic, kar_say(s), s);
    }
    println!("{}╰{}╯{}", p.b, "─".repeat(ic), p.rst);
}

/// Virgüllü liste kutusuz yazılır (en_cok satırı aşarsa toplamı söyler).
fn liste(p: &Pal, w: usize, etiket: &str, items: &[String], en_cok: usize) {
    if items.is_empty() {
        return;
    }
    let girinti = " ".repeat(kar_say(etiket) + 2);
    let satirlar = wrap(&items.join(" · "), w.saturating_sub(kar_say(etiket) + 4));
    for (i, s) in satirlar.iter().take(en_cok).enumerate() {
        if i == 0 {
            println!("{}{}:{} {}", p.dm, etiket, p.rst, s);
        } else {
            println!("{}{}", girinti, s);
        }
    }
    if satirlar.len() > en_cok {
        println!("{}{}… (toplam {})", girinti, p.dm, items.len());
    }
}

fn banner() {
    let p = pal();
    println!("{mg}{b}  ███╗   ██╗{cy} ██████╗ ██████╗  █████╗ ██╗     {rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{mg}{b}  ████╗  ██║{cy}██╔═══██╗██╔══██╗██╔══██╗██║     {rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{mg}{b}  ██╔██╗ ██║{cy}██║   ██║██████╔╝███████║██║     {rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{mg}{b}  ██║╚██╗██║{cy}██║   ██║██╔══██╗██╔══██║██║     {rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{mg}{b}  ██║ ╚████║{cy}╚██████╔╝██║  ██║██║  ██║███████╗{rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{mg}{b}  ╚═╝  ╚═══╝{cy} ╚═════╝ ╚═╝  ╚═╝╚═╝  ╚═╝╚══════╝{rst}", mg = p.mg, b = p.b, cy = p.cy, rst = p.rst);
    println!("{dm}  ── nöral araştırma motoru · 70+ canlı kaynak · MLP sıralayıcı · v{SURUM} ──{rst}", dm = p.dm, rst = p.rst);
}

/// Animasyonlu bekleme imleci (süre sayaçlı). Dönen handle + durdurma bayrağı verir.
fn spin(mesaj: &str) -> (std::thread::JoinHandle<()>, Arc<AtomicBool>) {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let m = mesaj.to_string();
    let h = std::thread::spawn(move || {
        let p = pal();
        let t0 = std::time::Instant::now();
        let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let mut i = 0usize;
        while !s2.load(Ordering::Relaxed) {
            print!(
                "\r{cy}{frm}{rst} {msg} {dm}{sn}sn{rst}",
                cy = p.cy,
                frm = frames[i % frames.len()],
                rst = p.rst,
                msg = m,
                dm = p.dm,
                sn = t0.elapsed().as_secs()
            );
            let _ = std::io::Write::flush(&mut std::io::stdout());
            std::thread::sleep(Duration::from_millis(80));
            i += 1;
        }
        print!("\r\x1b[2K");
        let _ = std::io::Write::flush(&mut std::io::stdout());
    });
    (h, stop)
}

fn open_url(u: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("cmd").args(["/C", "start", "", u]).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(u).spawn();
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(u).spawn();
    }
}

/// Tek sonuç kartı: başlıklı üst çizgi + başlık + url/kaynak + 3 satıra kadar özet.
fn kart(p: &Pal, no: usize, r: &research::Ranked, w: usize) {
    let ic = w.saturating_sub(2);
    let skor = format!("{:.2}", r.score);
    let bar = skor_bar(r.score);
    let rk = skor_renk(p, r.score);
    let duz = format!("╭─ {} ─ [{}] {} ", no, skor, bar);
    let dolgu = "─".repeat(ic.saturating_sub(kar_say(&duz)));
    println!(
        "{b}╭─ {yl}{b}{no}{rst}{b} ─ [{rk}{skor}{rst}{b}] {rk}{bar}{rst}{b} {dolgu}╮{rst}",
        b = p.b, yl = p.yl, no = no, rst = p.rst, rk = rk, skor = skor, bar = bar, dolgu = dolgu
    );
    let baslik = kisalt(&r.title, ic.saturating_sub(1));
    kutu_satir(p, ic, kar_say(&baslik), &format!("{}{}{}{}", p.b, p.cy, baslik, p.rst));
    let url_duz = kisalt(&r.url, ic.saturating_sub(kar_say(&r.source) + 6));
    let url_renkli = format!("{}{}{} · {}{}{}", p.dm, url_duz, p.rst, p.mg, r.source, p.rst);
    kutu_satir(p, ic, kar_say(&format!("{} · {}", url_duz, r.source)), &url_renkli);
    for s in wrap(&r.snippet, ic.saturating_sub(1)).into_iter().take(3) {
        kutu_satir(p, ic, kar_say(&s), &s);
    }
    println!("{}╰{}╯{}", p.b, "─".repeat(ic), p.rst);
}

/// Sonuç açma istemi: numara → tarayıcıda aç, Enter/q → geri.
fn open_prompt(results: &[research::Ranked]) {
    use std::io::{BufRead, IsTerminal};
    if results.is_empty() || !std::io::stdin().is_terminal() {
        return;
    }
    let p = pal();
    loop {
        print!("{yl}❯{rst} no ile aç · Enter ile kapat: ", yl = p.yl, rst = p.rst);
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let t = line.trim();
        if t.is_empty() || t == "q" {
            return;
        }
        match t.parse::<usize>() {
            Ok(n) if n >= 1 && n <= results.len() => {
                open_url(&results[n - 1].url);
                println!("{gn}✓ açıldı:{rst} {}", results[n - 1].url, gn = p.gn, rst = p.rst);
            }
            _ => println!("{rd}1-{len} arası bir numara yaz{rst}", rd = p.rd, len = results.len(), rst = p.rst),
        }
    }
}

fn yardim() {
    let p = pal();
    println!("{mg}{b}noral-cli{rst} {dm}v{SURUM} — nöral araştırma motoru (terminal){rst}", mg = p.mg, b = p.b, rst = p.rst, dm = p.dm);
    panel(&p, 72, "kullanım", &[
        "noral \"sorgu\" [--fast] [--apx0|--apx1|--apx2] [--limit N] [--json]".to_string(),
        "noral --agent \"soru\" [--osint]".to_string(),
        "noral --testmode".to_string(),
    ]);
    panel(&p, 72, "notlar", &[
        "Araştırma: 70+ canlı kaynak → MLP sıralama → kartlar.".to_string(),
        "Ajan: NIM anahtarı gerekir (NIM_KEY env veya anahtar dosyası).".to_string(),
    ]);
}

fn arastir(query: &str, deep: bool, apx: u8, limit: usize, json: bool) {
    use std::time::Instant;
    let t0 = Instant::now();
    let (spin_h, spin_stop) = if json {
        // JSON pipedir — animasyon yok.
        let h = std::thread::spawn(|| {});
        (h, Arc::new(AtomicBool::new(true)))
    } else {
        spin("kaynaklar taranıyor…")
    };
    let snap = neural::load_or_train();
    let (cands, sources, silent, cost) = fetch::live_search(query, deep, apx);
    let results = research::rank(&research::NeuralRank, &snap.net, query, cands);
    spin_stop.store(true, Ordering::Relaxed);
    let _ = spin_h.join();
    if json {
        let rep = serde_json::json!({
            "query": query,
            "candidates": results.len(),
            "sources": sources,
            "silent": silent,
            "elapsed_ms": t0.elapsed().as_millis(),
            "cost_usd": cost,
            "results": results.iter().take(limit).map(|r| serde_json::json!({
                "title": r.title, "url": r.url, "snippet": r.snippet,
                "source": r.source, "score": r.score,
                "neural": r.detail.neural, "classic": r.detail.classic_norm,
            })).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
        return;
    }
    let p = pal();
    let w = term_w();
    let gosteren = results.len().min(limit);
    let ms = t0.elapsed().as_millis();
    let sure = if ms < 1000 {
        format!("{}ms", ms)
    } else {
        format!("{:.1}sn", ms as f64 / 1000.0)
    };
    let ucret = if cost > 0.0 { format!("~${:.4}", cost) } else { "ücretsiz".to_string() };
    panel(&p, w, &format!("\"{}\"", kisalt(query, w / 2)), &[format!(
        "{} sonuç · {} aday · {} kaynak · {} · {}",
        results.len(),
        results.len(),
        sources.len(),
        sure,
        ucret
    )]);
    liste(&p, w, "kaynaklar", &sources, 2);
    if !silent.is_empty() {
        liste(&p, w, "suskun", &silent, 1);
    }
    println!();
    for (i, r) in results.iter().take(limit).enumerate() {
        kart(&p, i + 1, r, w);
    }
    if gosteren > 0 {
        println!(
            "{dm}gösteriliyor: {g}/{t}{rst}",
            dm = p.dm,
            g = gosteren,
            t = results.len(),
            rst = p.rst
        );
    }
    open_prompt(&results[..gosteren]);
}

fn testmodu() {
    let p = pal();
    let s = neural::load_or_train();
    let probes = neural::self_test(&s.net);
    let pass = probes.iter().filter(|pr| pr.pass).count();
    panel(&p, 64, "çekirdek testi", &[
        format!("{} · {} parametre · prob {}/{}", s.net.arch, s.net.params, pass, probes.len()),
        format!("eğitim: {} çift · model v{} · {} tıklama", neural::BASE_PAIRS.len(), s.version, s.clicks),
    ]);
    for pr in &probes {
        let isaret = if pr.pass {
            format!("{}✓{}", p.gn, p.rst)
        } else {
            format!("{}✗{}", p.rd, p.rst)
        };
        println!("  {} {} → {} ({})", isaret, pr.name, pr.output, pr.expect);
    }
}

const MAX_TOOL_WORKERS: usize = 3;

#[derive(Debug, Default)]
struct ToolOutcome {
    out: String,
    evidence: Vec<String>,
}

enum CliNetJob {
    WebSearch { query: String },
    FetchPage { url: String },
}

/// Bağımsız ağ işlerini en fazla `max_workers` scoped thread ile paralel yürütür.
/// Tek iş varsa thread açmadan doğrudan çağıran thread üzerinde çalıştırır.
fn run_jobs_bounded<J, R, F>(jobs: Vec<J>, max_workers: usize, exec: F) -> Vec<R>
where
    J: Send,
    R: Send,
    F: Fn(J) -> R + Sync,
{
    let total = jobs.len();
    if total == 0 {
        return Vec::new();
    }
    let cap = max_workers.max(1).min(total);
    if cap == 1 {
        return jobs.into_iter().map(exec).collect();
    }
    let queue = std::sync::Mutex::new(jobs.into_iter().enumerate());
    let results: std::sync::Mutex<Vec<Option<R>>> =
        std::sync::Mutex::new((0..total).map(|_| None).collect());

    std::thread::scope(|s| {
        for _ in 0..cap {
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
                let res = exec(job);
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

/// Bir CLI ajan turunun araç çağrılarını üç aşamada yürütür:
/// 1) Plan (sıralı): seen_q güncellenir, tekrar sorgular ve desteklenmeyen yerel araçlar çözülür.
/// 2) Paralel yürütme (en fazla 3 işçi): web_search ve fetch_page paralel koşar.
/// 3) Sıralı işleme: evidence (<10) ve tool mesajları özgün sırada yazılır.
fn execute_cli_turn<ExecNet>(
    tool_calls: &[nim::ToolCall],
    seen_q: &mut std::collections::HashSet<String>,
    evidence: &mut Vec<String>,
    messages: &mut Vec<nim::Msg>,
    exec_net: ExecNet,
) where
    ExecNet: Fn(CliNetJob) -> ToolOutcome + Sync,
{
    let mut slots: Vec<Option<ToolOutcome>> = (0..tool_calls.len()).map(|_| None).collect();
    let mut net_jobs: Vec<(usize, CliNetJob)> = Vec::new();

    // 1) Plan aşaması.
    for (idx, tc) in tool_calls.iter().enumerate() {
        match tc.name.as_str() {
            "web_search" => {
                let q = tc.args.get("query").and_then(|x| x.as_str()).unwrap_or("");
                let qn = q.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
                if !seen_q.insert(qn) {
                    slots[idx] = Some(ToolOutcome {
                        out: serde_json::json!({"error": "bu sorguyu zaten aradın."}).to_string(),
                        evidence: Vec::new(),
                    });
                } else {
                    net_jobs.push((idx, CliNetJob::WebSearch { query: q.to_string() }));
                }
            }
            "fetch_page" => {
                let u = tc.args.get("url").and_then(|x| x.as_str()).unwrap_or("");
                net_jobs.push((idx, CliNetJob::FetchPage { url: u.to_string() }));
            }
            _ => {
                slots[idx] = Some(ToolOutcome {
                    out: serde_json::json!({"note": "CLI'de sekme/harvest yok; URL'leri yanıtta listele."}).to_string(),
                    evidence: Vec::new(),
                });
            }
        }
    }

    // 2) Sınırlı paralel yürütme aşaması (en fazla MAX_TOOL_WORKERS = 3 işçi).
    let net_outcomes = run_jobs_bounded(net_jobs, MAX_TOOL_WORKERS, |(idx, job)| {
        (idx, exec_net(job))
    });
    for (idx, outcome) in net_outcomes {
        slots[idx] = Some(outcome);
    }

    // 3) Sıralı işleme aşaması.
    for (tc, slot) in tool_calls.iter().zip(slots.into_iter()) {
        let outcome = slot.expect("her araç çağrısı sonuç üretmeli");
        for ev in outcome.evidence {
            if evidence.len() < 10 {
                evidence.push(ev);
            }
        }
        messages.push(nim::Msg {
            role: "tool".into(),
            content: outcome.out,
            tool_calls: None,
            tool_call_id: Some(tc.id.clone()),
        });
    }
}

fn ajan(message: &str, mode: &str) {
    let key = match nim::nim_key() {
        Some(k) => k,
        None => {
            eprintln!("NIM anahtarı yok: NIM_KEY env ver ya da masaüstünden kaydet.");
            std::process::exit(2);
        }
    };
    let snap = neural::load_or_train();
    let p = pal();
    let mut sys = nim::sys_prompt(mode);
    sys.push_str("\nCLI NOTU: harvest ve sekme araçları YOK; open_tab yerine URL'leri yanıtta KANIT LİNKLERİ olarak listele, fetch_page ile oku.");
    let mut messages = vec![nim::Msg {
        role: "system".into(),
        content: sys,
        tool_calls: None,
        tool_call_id: None,
    }];
    messages.push(nim::Msg {
        role: "user".into(),
        content: message.chars().take(2000).collect(),
        tool_calls: None,
        tool_call_id: None,
    });
    let tools = nim::tools_schema(false);
    let mut evidence: Vec<String> = Vec::new();
    let mut seen_q = std::collections::HashSet::new();
    let mut adim = 0usize;
    for _step in 0..6 {
        let (sh, ss) = spin("model düşünüyor…");
        let sonuc = nim::chat(&key, nim::DEFAULT_MODEL, &messages, &tools);
        ss.store(true, Ordering::Relaxed);
        let _ = sh.join();
        let reply = match sonuc {
            Ok(r) => r,
            Err(e) => {
                eprintln!("model hatası: {}", e);
                break;
            }
        };
        if reply.tool_calls.is_empty() {
            if reply.content.trim().is_empty() && !evidence.is_empty() {
                println!("{}{}── bulgular ──{}", p.b, p.cy, p.rst);
                println!("{}", evidence.join("\n"));
            } else {
                println!("{}", reply.content);
            }
            return;
        }
        adim += 1;
        eprintln!(
            "{}◆ adım {}:{} {}",
            p.cy,
            adim,
            p.rst,
            reply.tool_calls.iter().map(|t| t.name.clone()).collect::<Vec<_>>().join(" + ")
        );
        messages.push(nim::Msg {
            role: "assistant".into(),
            content: reply.content.clone(),
            tool_calls: Some(reply.tool_calls.iter().map(|t| t.to_out()).collect()),
            tool_call_id: None,
        });
        execute_cli_turn(
            &reply.tool_calls,
            &mut seen_q,
            &mut evidence,
            &mut messages,
            |job| match job {
                CliNetJob::WebSearch { query } => {
                    let (cands, _, _, _) = fetch::live_search(&query, false, 1);
                    let ranked = research::rank(&research::NeuralRank, &snap.net, &query, cands);
                    let ev: Vec<String> = ranked
                        .iter()
                        .take(5)
                        .map(|c| {
                            format!(
                                "- {} ({})",
                                c.title.chars().take(90).collect::<String>(),
                                c.url
                            )
                        })
                        .collect();
                    let top: Vec<serde_json::Value> = ranked
                        .into_iter()
                        .take(12)
                        .map(|c| {
                            serde_json::json!({
                                "title": c.title,
                                "url": c.url,
                                "snippet": c.snippet.chars().take(220).collect::<String>(),
                            })
                        })
                        .collect();
                    ToolOutcome {
                        out: serde_json::json!({ "results": top }).to_string(),
                        evidence: ev,
                    }
                }
                CliNetJob::FetchPage { url } => match fetch::fetch_page(&url) {
                    Some(p) => {
                        let ev = vec![format!(
                            "- SAYFA {}: {}",
                            p.title.chars().take(80).collect::<String>(),
                            p.text.chars().take(300).collect::<String>()
                        )];
                        let out = serde_json::json!({
                            "title": p.title.chars().take(200).collect::<String>(),
                            "text": p.text.chars().take(2500).collect::<String>(),
                        })
                        .to_string();
                        ToolOutcome { out, evidence: ev }
                    }
                    None => ToolOutcome {
                        out: serde_json::json!({"error": "sayfa çekilemedi"}).to_string(),
                        evidence: Vec::new(),
                    },
                },
            },
        );
    }
    if !evidence.is_empty() {
        println!("{}{}── bulgular ──{}", p.b, p.cy, p.rst);
        println!("{}", evidence.join("\n"));
    }
}

/// Etkileşimli menü: düz `noral` yazınca açılır (arama kutulu mini arayüz).
fn menu() {
    use std::io::{BufRead, IsTerminal};
    if !std::io::stdin().is_terminal() {
        yardim();
        return;
    }
    banner();
    let p = pal();
    panel(&p, 58, "noral", &[
        "[1] Araştır    70+ canlı kaynakta tara".to_string(),
        "[2] Ajan       NIM ile derin soru-cevap".to_string(),
        "[3] Ağ testi   model + çekirdek kontrolü".to_string(),
        "[q] Çık".to_string(),
    ]);
    loop {
        print!("{cy}noral{rst} ❯ ", cy = p.cy, rst = p.rst);
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        match line.trim() {
            "1" => {
                print!("{cy}sorgu{rst} ❯ ", cy = p.cy, rst = p.rst);
                let _ = std::io::Write::flush(&mut std::io::stdout());
                let mut q = String::new();
                if std::io::stdin().lock().read_line(&mut q).unwrap_or(0) == 0 {
                    return;
                }
                let q = q.trim();
                if !q.is_empty() {
                    arastir(q, true, 1, 10, false);
                }
            }
            "2" => {
                print!("{cy}soru{rst} ❯ ", cy = p.cy, rst = p.rst);
                let _ = std::io::Write::flush(&mut std::io::stdout());
                let mut m = String::new();
                if std::io::stdin().lock().read_line(&mut m).unwrap_or(0) == 0 {
                    return;
                }
                let m = m.trim();
                if !m.is_empty() {
                    ajan(m, "arastirma");
                }
            }
            "3" => testmodu(),
            "q" | "Q" | "quit" | "exit" => return,
            "" => {}
            diger => {
                // Sayı değilse direkt sorgu say (hızlı yol).
                arastir(diger, true, 1, 10, false);
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("noral-cli v{SURUM}");
        return;
    }
    if args.is_empty() {
        menu();
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        yardim();
        return;
    }
    if args.iter().any(|a| a == "--testmode") {
        testmodu();
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--agent") {
        let msg = args.get(i + 1).cloned().unwrap_or_default();
        if msg.trim().is_empty() || msg.starts_with("--") {
            eprintln!("kullanım: noral-cli --agent \"soru\" [--osint]");
            std::process::exit(2);
        }
        let mode = if args.iter().any(|a| a == "--osint") { "osint" } else { "arastirma" };
        ajan(&msg, mode);
        return;
    }
    // Araştırma: ilk bayrak-olmayan argüman sorgudur.
    let query = args.iter().find(|a| !a.starts_with("--")).cloned().unwrap_or_default();
    if query.trim().is_empty() {
        yardim();
        std::process::exit(2);
    }
    let deep = !args.iter().any(|a| a == "--fast");
    let apx = if args.iter().any(|a| a == "--apx0") {
        0
    } else if args.iter().any(|a| a == "--apx2") {
        2
    } else {
        1
    };
    let limit = args
        .iter()
        .position(|a| a == "--limit")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(10)
        .clamp(1, 50);
    let json = args.iter().any(|a| a == "--json");
    arastir(&query, deep, apx, limit, json);
}

#[cfg(test)]
mod cli_agent_batch_tests {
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
    fn cli_ordered_commit_duplicates_and_evidence_cap() {
        let tool_calls = vec![
            mk_tc("c-1", "web_search", serde_json::json!({"query": "  Noral  Web "})),
            mk_tc("c-2", "open_tab", serde_json::json!({"url": "https://example.com"})),
            mk_tc("c-3", "web_search", serde_json::json!({"query": "noral web"})), // intra-turn dup
            mk_tc("c-4", "fetch_page", serde_json::json!({"url": "https://example.com/1"})),
        ];

        let mut seen_q = HashSet::new();
        let mut evidence = Vec::new();
        let mut messages = Vec::new();
        let net_calls = AtomicUsize::new(0);

        execute_cli_turn(&tool_calls, &mut seen_q, &mut evidence, &mut messages, |job| {
            net_calls.fetch_add(1, Ordering::SeqCst);
            match job {
                CliNetJob::WebSearch { query } => {
                    std::thread::sleep(Duration::from_millis(60));
                    ToolOutcome {
                        out: serde_json::json!({"q": query}).to_string(),
                        evidence: (0..7).map(|i| format!("- WS-{i}")).collect(),
                    }
                }
                CliNetJob::FetchPage { url } => ToolOutcome {
                    out: serde_json::json!({"url": url}).to_string(),
                    evidence: (0..6).map(|i| format!("- FP-{i}")).collect(),
                },
            }
        });

        assert_eq!(net_calls.load(Ordering::SeqCst), 2);
        assert_eq!(messages.len(), 4);
        let ids: Vec<&str> = messages.iter().map(|m| m.tool_call_id.as_deref().unwrap()).collect();
        assert_eq!(ids, vec!["c-1", "c-2", "c-3", "c-4"]);
        assert!(messages[1].content.contains("CLI'de sekme/harvest yok"));
        assert_eq!(
            messages[2].content,
            serde_json::json!({"error": "bu sorguyu zaten aradın."}).to_string()
        );
        assert_eq!(evidence.len(), 10);
        assert_eq!(evidence[6], "- WS-6");
        assert_eq!(evidence[7], "- FP-0");
        assert_eq!(evidence[9], "- FP-2");

        // Cross-turn duplicate must not invoke network runner.
        let turn2 = vec![mk_tc("c-5", "web_search", serde_json::json!({"query": "NORAL web"}))];
        execute_cli_turn(&turn2, &mut seen_q, &mut evidence, &mut messages, |_| {
            panic!("duplicate query must not invoke network runner")
        });
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[4].tool_call_id.as_deref(), Some("c-5"));
        assert!(messages[4].content.contains("bu sorguyu zaten aradın."));
    }

    #[test]
    fn cli_single_network_call_runs_on_calling_thread() {
        let caller = std::thread::current().id();
        let tool_calls = vec![mk_tc("c-1", "fetch_page", serde_json::json!({"url": "https://example.com"}))];
        let mut seen_q = HashSet::new();
        let mut evidence = Vec::new();
        let mut messages = Vec::new();

        execute_cli_turn(&tool_calls, &mut seen_q, &mut evidence, &mut messages, |_| {
            assert_eq!(std::thread::current().id(), caller);
            ToolOutcome { out: "{}".to_string(), evidence: Vec::new() }
        });
        assert_eq!(messages.len(), 1);
    }

    #[test]
    fn cli_bounded_worker_cap_and_speedup() {
        let tool_calls: Vec<nim::ToolCall> = (0..6)
            .map(|i| mk_tc(&format!("c-{i}"), "web_search", serde_json::json!({"query": format!("cli q {i}")})))
            .collect();
        let in_flight = AtomicUsize::new(0);
        let max_in_flight = AtomicUsize::new(0);
        let mut seen_q = HashSet::new();
        let mut evidence = Vec::new();
        let mut messages = Vec::new();
        let latency = Duration::from_millis(250);

        let t0 = Instant::now();
        execute_cli_turn(&tool_calls, &mut seen_q, &mut evidence, &mut messages, |_| {
            let cur = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            max_in_flight.fetch_max(cur, Ordering::SeqCst);
            std::thread::sleep(latency);
            in_flight.fetch_sub(1, Ordering::SeqCst);
            ToolOutcome { out: "{}".to_string(), evidence: Vec::new() }
        });
        let elapsed = t0.elapsed();
        let serial = latency * 6;
        let speedup = serial.as_secs_f64() / elapsed.as_secs_f64();
        let peak = max_in_flight.load(Ordering::SeqCst);

        eprintln!("cli 6x250ms (cap=3): serial={:?} parallel={:?} speedup={:.2}x peak={}", serial, elapsed, speedup, peak);
        assert!(peak >= 2 && peak <= MAX_TOOL_WORKERS, "unexpected peak workers: {peak}");
        assert!(speedup >= 2.5, "expected >=2.5x speedup on 6-call batch, got {speedup:.2}x");
        assert_eq!(messages.len(), 6);
    }
}
