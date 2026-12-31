//! Server status (processor, memory, disks, temperatures, network), read inside the same SSH connection. Nothing is
//! installed or written on the server.
use crate::{app::App, ssh::Link, term::Tab};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use russh::ChannelMsg;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const LINUX: &str = include_str!("../../engine/data/linux.sh");
const WINDOWS: &str = include_str!("../../engine/data/windows.ps1");
/// `Base` feeds the bar; `Detail` (processes and services) runs only with the dashboard open.
#[derive(Clone, Copy, PartialEq)]
pub enum What {
    Base,
    Detail,
}
/// Reads that are on for a tab.
#[derive(Default)]
pub struct Mons {
    jobs: Mutex<[Option<CancellationToken>; 2]>,
    sample: Mutex<Option<(std::time::Instant, Value)>>,
}
impl Mons {
    pub fn stop(&self, w: What) {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(t) = jobs[w as usize].take() {
            t.cancel()
        }
        if w == What::Base {
            self.sample.lock().unwrap().take();
        }
    }
    pub fn status(&self) -> Option<Value> {
        self.sample
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(30))
            .map(|(_, v)| v.clone())
    }
}
/// Without data (network device, unknown system) the interface receives `none` and hides the bar.
pub fn start(app: &'static App, tab: &Arc<Tab>, w: What) {
    let Some(link) = tab.link.clone() else { return };
    let stop = CancellationToken::new();
    {
        let mut jobs = tab.mons.jobs.lock().unwrap();
        if let Some(old) = jobs[w as usize].replace(stop.clone()) {
            old.cancel()
        }
        if w == What::Base {
            tab.mons.sample.lock().unwrap().take();
        }
    }
    let (id, h, weak_tab) = (tab.id.clone(), Arc::downgrade(&link), Arc::downgrade(tab));
    tokio::spawn(async move {
        let show = |mut v: Value| {
            if w == What::Base
                && let Some(tab) = weak_tab.upgrade()
            {
                let jobs = tab.mons.jobs.lock().unwrap();
                if stop.is_cancelled() || jobs[What::Base as usize].is_none() {
                    return;
                }
                let mut sample = tab.mons.sample.lock().unwrap();
                *sample = v["cpu"].as_f64().map(|cpu| {
                    (
                        std::time::Instant::now(),
                        json!({
                            "cpu_percent": cpu, "memory_used_bytes": v["mem"]["used"].as_f64(),
                            "memory_total_bytes": v["mem"]["total"].as_f64(), "uptime_seconds": v["up"].as_f64(),
                        }),
                    )
                });
            }
            v["id"] = json!(id);
            app.send("main", if w == What::Base { "mon" } else { "mon-detail" }, v)
        };
        let r = async {
            loop {
                let mut end = follow(&h, "sh", Some(linux(LINUX, w)), w, &show).await;
                // Windows: no "sh". The processes already arrive with the basic data.
                if w == What::Base && matches!(end, End::Nothing | End::Windows) {
                    let c = windows();
                    loop {
                        end = follow(&h, &c, None, w, &show).await;
                        if !matches!(end, End::Again) {
                            break;
                        }
                    }
                }
                // The data was there and stopped: if the connection holds it resumes, if it dropped it doesn't mean the
                // server has none.
                if !matches!(end, End::Lost) {
                    return is_alive(&h);
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
                if !is_alive(&h) {
                    return false;
                }
            }
        };
        tokio::select! {
            none = r => if none && w == What::Base {
                show(json!({ "none": true }))
            },
            () = stop.cancelled() => {}
        }
    });
}
/// Whoever builds on Windows may have Windows' line endings in the file: `sh` doesn't accept them.
fn linux(t: &str, w: What) -> String {
    format!("{}\n{} < /dev/null\n", t.replace('\r', ""), if w == What::Base { "base" } else { "detail" })
}
fn windows() -> String {
    format!(
        "powershell -NoProfile -NonInteractive -EncodedCommand {}",
        B64.encode(
            WINDOWS
                .lines()
                .collect::<Vec<_>>()
                .join("\n")
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        )
    )
}
fn is_alive(h: &std::sync::Weak<Link>) -> bool {
    h.upgrade().is_some_and(|l| !l.h.is_closed())
}
/// `Lost`: the read was working and was interrupted.
enum End {
    Nothing,
    Windows,
    Again,
    Lost,
    Done,
}
/// Closes the channel even when the read is interrupted: on the server the program ends by itself.
pub struct Shut(pub Option<russh::ChannelWriteHalf<russh::client::Msg>>);
impl Drop for Shut {
    fn drop(&mut self) {
        if let Some(w) = self.0.take() {
            tauri::async_runtime::spawn(async move {
                let _ = w.close().await;
            });
        }
    }
}
async fn follow(
    link: &std::sync::Weak<Link>,
    cmd: &str,
    stdin: Option<String>,
    what: What,
    show: &(impl Fn(Value) + Sync),
) -> End {
    let Some(ch) = ({
        let h = link.upgrade().map(|l| l.h.clone());
        match h {
            Some(h) => h.channel_open_session().await.ok(),
            None => None,
        }
    }) else {
        return End::Done;
    };
    let (mut r, w) = ch.split();
    let w = Shut(Some(w));
    let o = w.0.as_ref().unwrap();
    if o.exec(false, cmd).await.is_err() {
        return End::Done;
    }
    // Only the command for Windows answers in JSON: those lines aren't listened to from the other servers.
    let script = stdin.is_none();
    if let Some(t) = stdin {
        let _ = o.data_bytes(t.into_bytes()).await;
        let _ = o.eof().await;
    }
    let (mut buf, mut p, mut seen) = (Vec::<u8>::new(), Reader::default(), false);
    loop {
        // The first answer may be late (PowerShell, slow disks); then one arrives every few seconds.
        let Ok(Some(m)) = tokio::time::timeout(Duration::from_secs(40), r.wait()).await else {
            return if seen { End::Lost } else { End::Nothing };
        };
        let ChannelMsg::Data { data } = m else {
            if matches!(m, ChannelMsg::Close) {
                return if seen { End::Lost } else { End::Nothing };
            }
            continue;
        };
        buf.extend_from_slice(&data);
        if buf.len() > 4 << 20 {
            return End::Done;
        }
        // Only what follows the last line break stays for the next time.
        let Some(end) = buf.iter().rposition(|&b| b == b'\n') else { continue };
        let rest = buf.split_off(end + 1);
        let lines = std::mem::replace(&mut buf, rest);
        for l in lines[..end].split(|&b| b == b'\n') {
            let l = String::from_utf8_lossy(l);
            let l = l.trim_end_matches('\r');
            match l {
                "@@win" => return End::Windows,
                "@@no" => return End::Done,
                "@@again" => return End::Again,
                _ => {}
            }
            if let Some(j) = l.strip_prefix("@@w") {
                if script && let Some(v) = serde_json::from_str::<Value>(j).ok().and_then(from_windows) {
                    seen = true;
                    show(v)
                }
            } else if l.len() > 8192 {
            } else if let Some(v) = p.line(l, what) {
                seen = true;
                show(v)
            }
        }
    }
}

/// The script's output, line by line. Percentages and speeds come from the comparison with the previous read.
#[derive(Default)]
struct Reader {
    on: bool,
    info: HashMap<String, String>,
    part: String,
    rows: HashMap<String, Vec<String>>,
    was: Was,
    keep: HashMap<&'static str, Value>,
}
#[derive(Default)]
struct Was {
    up: f64,
    cpu: Vec<(f64, f64)>,
    net: HashMap<String, (f64, f64)>,
    io: (f64, f64),
    proc: HashMap<u64, f64>,
}
fn number(t: Option<&&str>) -> f64 {
    t.and_then(|x| x.parse().ok()).filter(|x: &f64| x.is_finite()).unwrap_or(0.0)
}
/// Lines kept for each part of a read: the server must not be able to fill the memory.
const ROWS: usize = 20_000;
fn one_decimal(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}
const REAL: [&str; 14] = [
    "ext2", "ext3", "ext4", "xfs", "btrfs", "zfs", "ntfs", "ntfs3", "fuseblk", "f2fs", "exfat", "bcachefs", "jfs",
    "reiserfs",
];
/// Network cards of containers and virtual machines: counting them together with the real one would double the traffic.
fn is_virtual(i: &str) -> bool {
    i == "lo"
        || ["veth", "docker", "br-", "virbr", "tap", "fwbr", "fwpr", "fwln", "cali", "flannel", "cni", "ifb", "dummy"]
            .iter()
            .any(|p| i.starts_with(p))
}
impl Reader {
    fn line(&mut self, l: &str, w: What) -> Option<Value> {
        match l {
            "@@info" => {
                self.on = true;
                self.part = "info".into()
            }
            _ if !self.on => {}
            "@@tick" => {
                self.rows.clear();
                self.part.clear()
            }
            "@@end" => return if w == What::Base { self.base() } else { self.detail() },
            _ if self.part == "info" => {
                if let Some((k, v)) = l.split_once('=')
                    && self.info.len() < 64
                {
                    self.info.insert(k.into(), displayable(v));
                }
            }
            _ => match l.strip_prefix('@') {
                Some(x) if self.rows.len() < 64 || self.rows.contains_key(x.split(' ').next().unwrap_or("")) => {
                    let (k, v) = x.split_once(' ').unwrap_or((x, ""));
                    self.part = k.into();
                    let e = self.rows.entry(k.into()).or_default();
                    if !v.is_empty() && e.len() < ROWS {
                        e.push(v.into())
                    }
                }
                Some(_) => {}
                None => {
                    if let Some(v) = self.rows.get_mut(&self.part)
                        && v.len() < ROWS
                    {
                        v.push(l.into())
                    }
                }
            },
        }
        None
    }
    fn rows(&self, k: &str) -> impl Iterator<Item = Vec<&str>> {
        self.rows.get(k).into_iter().flatten().map(|l| l.split_whitespace().collect())
    }
    fn has(&self, k: &str) -> bool {
        self.rows.contains_key(k)
    }
    /// Seconds gone by on the server since the previous read. 0 = first read.
    fn step(&mut self) -> (f64, f64) {
        let up = number(self.rows("up").next().unwrap_or_default().first());
        let d = if self.was.up > 0.0 { (up - self.was.up).max(0.0) } else { 0.0 };
        self.was.up = up;
        (up, d)
    }
    fn base(&mut self) -> Option<Value> {
        let (up, dt) = self.step();
        let rate = |a: f64, b: f64| if dt > 0.0 { ((a - b) / dt).max(0.0).round() } else { 0.0 };
        let cpu: Vec<(f64, f64)> = self
            .rows("cpu")
            .map(|f| {
                let v: Vec<f64> = f.iter().skip(1).take(8).map(|x| number(Some(x))).collect();
                (v.iter().sum(), v.get(3).unwrap_or(&0.0) + v.get(4).unwrap_or(&0.0))
            })
            .collect();
        if cpu.is_empty() {
            return None;
        }
        let same = self.was.cpu.len() == cpu.len();
        let used: Vec<f64> = cpu
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let o = if same { self.was.cpu[i] } else { (0.0, 0.0) };
                let t = c.0 - o.0;
                if t > 0.0 { one_decimal((100.0 * (1.0 - (c.1 - o.1) / t)).clamp(0.0, 100.0)) } else { 0.0 }
            })
            .collect();
        self.was.cpu = cpu;
        let m: HashMap<&str, f64> = self
            .rows
            .get("mem")
            .into_iter()
            .flatten()
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k, number(v.split_whitespace().next().as_ref()) * 1024.0))
            .collect();
        let g = |k| m.get(k).copied().unwrap_or(0.0);
        let total = g("MemTotal");
        let free = m.get("MemAvailable").copied().unwrap_or_else(|| g("MemFree") + g("Buffers") + g("Cached"));
        let now: Vec<(String, f64, f64)> = self
            .rows
            .get("net")
            .into_iter()
            .flatten()
            .filter_map(|l| l.split_once(':'))
            .map(|(i, v)| {
                let f: Vec<&str> = v.split_whitespace().collect();
                (i.trim().to_string(), number(f.first()), number(f.get(8)))
            })
            .collect();
        let gw = self.rows("gw").next().and_then(|f| f.first().map(|x| x.to_string()));
        let nets: Vec<Value> = now
            .iter()
            .filter(|x| !is_virtual(&x.0) || gw.as_ref() == Some(&x.0))
            .map(|(i, a, b)| {
                let (oa, ob) = self.was.net.get(i).copied().unwrap_or((*a, *b));
                json!({ "name": i, "rx": rate(*a, oa), "tx": rate(*b, ob) })
            })
            .collect();
        self.was.net = now.into_iter().map(|(i, a, b)| (i, (a, b))).collect();
        let net = main_net(&nets, gw.as_deref());
        let io =
            self.rows("io").fold((0.0, 0.0), |s, f| (s.0 + number(f.get(5)) * 512.0, s.1 + number(f.get(9)) * 512.0));
        let old = std::mem::replace(&mut self.was.io, io);
        let temps: Vec<Value> = self
            .rows
            .get("temp")
            .into_iter()
            .flatten()
            .filter_map(|l| {
                let f: Vec<&str> = l.split('|').map(str::trim).collect();
                let c = f.get(2)?.parse::<f64>().ok()? / 1000.0;
                (c > 0.0 && c < 150.0).then(
                    || json!({ "name": f[0], "label": f[1], "c": one_decimal(c), "model": f.get(3).unwrap_or(&"") }),
                )
            })
            .collect();
        if self.has("df") {
            let mut seen = vec![];
            let d: Vec<Value> = self
                .rows("df")
                .filter(|f| f.len() >= 7 && number(f.get(2)) > 0.0)
                .filter_map(|f| {
                    let (src, kind, at) = (f[0], f[1], f[6..].join(" "));
                    if at != "/"
                        && (!REAL.contains(&kind)
                            || kind == "zfs" && src.contains('/')
                            || seen.contains(&src.to_string()))
                    {
                        return None;
                    }
                    seen.push(src.into());
                    let (used, free) = (number(f.get(3)) * 1024.0, number(f.get(4)) * 1024.0);
                    // Like df: the space reserved for the administrator doesn't count as free.
                    Some(json!({ "mount": at, "type": kind, "used": used, "total": used + free }))
                })
                .collect();
            self.keep.insert("disks", d.into());
        }
        if self.has("gpu") {
            let g: Vec<Value> = self.rows["gpu"]
                .iter()
                .filter_map(|l| {
                    let f: Vec<&str> = l.split(',').map(str::trim).collect();
                    (f.len() == 5).then(|| {
                        json!({
                            "name": f[0],
                            "use": number(f.get(1)),
                            "used": number(f.get(2)) * 1048576.0,
                            "total": number(f.get(3)) * 1048576.0,
                            "c": number(f.get(4)),
                        })
                    })
                })
                .collect();
            self.keep.insert("gpu", g.into());
        }
        let load: Vec<f64> =
            self.rows("load").next().unwrap_or_default().iter().take(3).map(|x| number(Some(x))).collect();
        let i = |k: &str| self.info.get(k).cloned().unwrap_or_default();
        Some(json!({
            "host": i("host"),
            "os": i("os"),
            "kernel": i("kernel"),
            "model": i("cpu"),
            "virt": i("virt"),
            "up": up,
            "load": load,
            "cpu": used[0],
            "per": used[1..],
            "mem": { "total": total, "used": (total - free).max(0.0) },
            "swap": { "total": g("SwapTotal"), "used": g("SwapTotal") - g("SwapFree") },
            "net": net,
            "nets": nets,
            "io": { "r": rate(io.0, old.0), "w": rate(io.1, old.1) },
            "temp": main_temperature(&temps),
            "temps": temps,
            "disks": self.keep.get("disks"),
            "gpu": self.keep.get("gpu"),
        }))
    }
    fn detail(&mut self) -> Option<Value> {
        let (_, dt) = self.step();
        let hz = self.info.get("hz").and_then(|x| x.parse().ok()).unwrap_or(100.0);
        let page: f64 = self.info.get("page").and_then(|x| x.parse().ok()).unwrap_or(4096.0);
        let l: Vec<(u64, f64, f64, String)> = self
            .rows
            .get("proc")
            .into_iter()
            .flatten()
            .filter_map(|l| {
                let mut f = l.splitn(4, ' ');
                Some((
                    f.next()?.parse().ok()?,
                    f.next()?.parse().ok()?,
                    f.next()?.parse::<f64>().ok()? * page,
                    f.next()?.to_string(),
                ))
            })
            .collect();
        let mut p: Vec<(f64, Value)> = l
            .iter()
            .map(|(pid, t, rss, name)| {
                let c = match self.was.proc.get(pid) {
                    Some(o) if dt > 0.0 => one_decimal(
                        ((t - o) / hz / dt * 100.0
                            / self.info.get("cores").and_then(|x| x.parse().ok()).unwrap_or(1.0))
                        .max(0.0),
                    ),
                    _ => 0.0,
                };
                (c, json!({ "pid": pid, "name": name, "cpu": c, "rss": rss }))
            })
            .collect();
        self.was.proc = l.iter().map(|x| (x.0, x.1)).collect();
        let first = |p: &[(f64, Value)]| p.iter().take(10).map(|x| x.1.clone()).collect::<Vec<_>>();
        p.sort_by(|a, b| b.1["rss"].as_f64().unwrap_or(0.0).total_cmp(&a.1["rss"].as_f64().unwrap_or(0.0)));
        let big = first(&p);
        p.sort_by(|a, b| b.0.total_cmp(&a.0));
        let top = first(&p);
        if self.has("fail") {
            self.keep.insert("failed", json!(self.rows["fail"]));
            self.keep.insert("reboot", json!(self.has("reboot")));
            let u = number(self.rows("users").next().unwrap_or_default().first());
            self.keep.insert("users", json!(u));
        }
        Some(json!({
            "top": top,
            "big": big,
            "count": l.len(),
            "failed": self.keep.get("failed"),
            "reboot": self.keep.get("reboot"),
            "users": self.keep.get("users"),
        }))
    }
}
/// The network card towards the Internet; if it isn't known which, the one that works the most. Adding them up would
/// count physical and virtual cards twice.
fn main_net(l: &[Value], gw: Option<&str>) -> Value {
    let sum = |x: &Value| x["rx"].as_f64().unwrap_or(0.0) + x["tx"].as_f64().unwrap_or(0.0);
    l.iter()
        .find(|x| gw.is_some_and(|g| x["name"] == g))
        .or_else(|| l.iter().reduce(|a, b| if sum(b) > sum(a) { b } else { a }))
        .cloned()
        .unwrap_or_else(|| json!({ "name": "", "rx": 0, "tx": 0 }))
}
/// The temperature to show in the bar: the processor's; if missing, the highest one.
fn main_temperature(l: &[Value]) -> Value {
    let cpu = |x: &&Value| {
        let k = x["name"].as_str().unwrap_or("").to_lowercase();
        ["coretemp", "k10temp", "zenpower", "x86_pkg_temp"].contains(&&*k) || k.contains("cpu") || k.contains("soc")
    };
    let top = |v: Vec<&Value>| {
        v.into_iter().max_by(|a, b| a["c"].as_f64().unwrap_or(0.0).total_cmp(&b["c"].as_f64().unwrap_or(0.0))).cloned()
    };
    top(l.iter().filter(cpu).collect()).or_else(|| top(l.iter().collect())).map_or(Value::Null, |x| x["c"].clone())
}
/// A text written by the server, to be shown: one line, no hidden characters, short.
fn displayable(t: &str) -> String {
    t.trim().chars().filter(|c| !crate::risk::hidden(&c.to_string())).take(200).collect()
}
/// PowerShell already sends percentages and speeds. Plancia decides the shape, not the server: the interface always
/// receives all the fields, of the right type and in a limited number, whatever arrives.
fn from_windows(v: Value) -> Option<Value> {
    if !v["mem"].is_object() {
        return None;
    }
    let num = |v: &Value, k: &str| {
        v[k].as_f64()
            .or_else(|| v[k].as_str().and_then(|t| t.trim().parse().ok()))
            .filter(|x| x.is_finite())
            .unwrap_or(0.0)
            .max(0.0)
    };
    let txt = |v: &Value, k: &str| displayable(v[k].as_str().unwrap_or(""));
    // PowerShell writes a list with a single entry without brackets.
    let list = |k: &str, max: usize| -> Vec<Value> {
        match &v[k] {
            Value::Array(a) => a.iter().take(max).cloned().collect(),
            Value::Null => vec![],
            x => vec![x.clone()],
        }
    };
    let rows = |k: &str, max: usize, f: &dyn Fn(&Value) -> Value| -> Vec<Value> {
        list(k, max).iter().filter(|x| x.is_object()).map(f).collect()
    };
    let two = |k: &str, a: &str, b: &str| json!({ a: num(&v[k], a), b: num(&v[k], b) });
    let procs = |k: &str| {
        rows(
            k,
            10,
            &|x| json!({ "pid": num(x, "pid"), "name": txt(x, "name"), "cpu": num(x, "cpu"), "rss": num(x, "rss") }),
        )
    };
    let nets = rows("nets", 64, &|x| json!({ "name": txt(x, "name"), "rx": num(x, "rx"), "tx": num(x, "tx") }));
    let temps: Vec<Value> = rows(
        "temps",
        64,
        &|x| json!({ "name": txt(x, "name"), "label": txt(x, "label"), "c": num(x, "c"), "model": txt(x, "model") }),
    )
    .into_iter()
    .filter(|x| x["c"].as_f64().is_some_and(|c| c > 0.0 && c < 150.0))
    .collect();
    let per: Vec<f64> = list("per", 1024).iter().map(|x| num(&json!({ "x": x }), "x").min(100.0)).collect();
    let disks = rows("disks", 64, &|x| {
        json!({
            "mount": txt(x, "mount"),
            "type": txt(x, "type"),
            "used": num(x, "used"),
            "total": num(x, "total"),
        })
    });
    Some(json!({
        "host": txt(&v, "host"),
        "os": txt(&v, "os"),
        "kernel": txt(&v, "kernel"),
        "model": txt(&v, "model"),
        "up": num(&v, "up"),
        "cpu": num(&v, "cpu").min(100.0),
        "per": per,
        "mem": two("mem", "total", "used"),
        "swap": two("swap", "total", "used"),
        "net": main_net(&nets, None),
        "nets": nets,
        "io": two("io", "r", "w"),
        "temp": main_temperature(&temps),
        "temps": temps,
        "disks": disks,
        "top": procs("top"),
        "big": procs("big"),
        "windows": true,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn feed(p: &mut Reader, t: &str, w: What) -> Value {
        let mut r = Value::Null;
        for l in t.lines() {
            if let Some(v) = p.line(l, w) {
                r = v
            }
        }
        r
    }
    #[test]
    fn linux_reading() {
        let tick = |up: u32, busy: u32, idle: u32, rx: u32| {
            format!(
                "@@tick\n@up {up}.0 9\n@load 0.50 0.40 0.30 1/9 9\n@cpu\ncpu {busy} 0 0 {idle} 0 0 0 0 0 0\ncpu0 {busy} 0 0 {idle} 0 0 0 0 0 0\n@mem\nMemTotal: 1000 kB\nMemAvailable: 250 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n@gw vmbr0\n@net\nInter-| x\n    lo: 5 0 0 0 0 0 0 0 5 0\n vmbr0: {rx} 0 0 0 0 0 0 0 7 0\nveth1:99 0 0 0 0 0 0 0 9 0\n@io\n8 0 sda 1 0 {rx} 0 1 0 0 0 0 0 0\n@temp\nnvme|Composite|61850|SSD\ncoretemp|Package id 0|52000|\n@df\nFilesystem Type 1024-blocks Used Available Capacity Mounted on\nrpool/ROOT/pve-1 zfs 100 40 60 40% /\nrpool/data zfs 100 1 60 1% /rpool/data\ntmpfs tmpfs 9 1 8 1% /run\n/dev/sdb1 ext4 100 80 10 89% /mnt/con spazio\n/dev/sdb1 ext4 100 80 10 89% /altro\n@@end\n"
            )
        };
        let mut p = Reader::default();
        assert!(feed(&mut p, "benvenuto\n@@tick\n@@end", What::Base).is_null());
        feed(&mut p, &format!("@@info\nhost=pve\nos=Debian\n{}", tick(100, 10, 90, 1000)), What::Base);
        let v = feed(&mut p, &tick(110, 40, 160, 21000), What::Base);
        assert_eq!(
            (
                v["cpu"].as_f64(),
                v["per"][0].as_f64(),
                v["temp"].as_f64(),
                v["net"]["rx"].as_f64(),
                v["net"]["name"].as_str(),
                v["host"].as_str()
            ),
            (Some(30.0), Some(30.0), Some(52.0), Some(2000.0), Some("vmbr0"), Some("pve"))
        );
        assert_eq!(v["io"]["r"].as_f64(), Some(20000.0 * 512.0 / 10.0));
        assert_eq!(v["mem"]["used"].as_f64(), Some(750.0 * 1024.0));
        assert_eq!(v["nets"].as_array().unwrap().len(), 1);
        let d = v["disks"].as_array().unwrap();
        assert_eq!(d.iter().map(|x| x["mount"].as_str().unwrap()).collect::<Vec<_>>(), ["/", "/mnt/con spazio"]);
        assert_eq!(d[1]["total"].as_f64(), Some(90.0 * 1024.0));
    }
    #[test]
    fn processes() {
        let mut p = Reader::default();
        feed(
            &mut p,
            "@@info\npage=4096\nhz=100\n@@tick\n@up 10.0 1\n@proc\n7 100 2 a (b) c\n8 0 9 x\n@@end",
            What::Detail,
        );
        let v = feed(
            &mut p,
            "@@tick\n@up 14.0 1\n@proc\n7 300 2 a (b) c\n8 0 9 x\n@fail\nnginx.service\n@users 2\n@reboot\n@@end",
            What::Detail,
        );
        assert_eq!(
            (
                v["top"][0]["cpu"].as_f64(),
                v["top"][0]["name"].as_str(),
                v["big"][0]["pid"].as_u64(),
                v["failed"][0].as_str(),
                v["reboot"].as_bool(),
                v["users"].as_f64()
            ),
            (Some(50.0), Some("a (b) c"), Some(8), Some("nginx.service"), Some(true), Some(2.0))
        );
    }
    #[test]
    fn line_ends() {
        let t = LINUX.replace('\r', "");
        assert_eq!(linux(&t.replace('\n', "\r\n"), What::Base), linux(&t, What::Base));
        assert!(!linux(LINUX, What::Detail).contains('\r'));
    }
    #[test]
    fn windows_short() {
        assert!(windows().len() < 8000, "cmd.exe si ferma a 8191: {}", windows().len());
        for bad in [json!({}), json!([]), json!(1), json!({ "mem": 3 })] {
            assert!(from_windows(bad).is_none())
        }
        let odd = from_windows(json!({
            "mem": {},
            "nets": [1, { "name": { "a": 1 }, "rx": "x" }],
            "top": "x",
            "temps": { "c": 1e9 },
            "host": [],
            "per": [{}, "5"],
            "cpu": 1e300,
            "id": "altra",
            "none": true,
        }))
        .unwrap();
        assert_eq!(
            (
                &odd["mem"]["total"],
                odd["nets"].as_array().unwrap().len(),
                &odd["cpu"],
                &odd["host"],
                &odd["io"]["r"],
                &odd["temp"],
                &odd["id"],
                &odd["none"]
            ),
            (&json!(0.0), 1, &json!(100.0), &json!(""), &json!(0.0), &Value::Null, &Value::Null, &Value::Null)
        );
        let v = from_windows(json!({
            "mem": { "total": 5, "used": 1 },
            "disks": { "mount": "C:", "total": "100" },
            "temps": null,
            "cpu": "7",
            "nets": [{ "name": "e", "rx": "5", "tx": 1 }],
            "top": [],
            "big": [],
            "per": 7,
        }))
        .unwrap();
        assert_eq!(
            (
                v["disks"][0]["total"].as_f64(),
                v["cpu"].as_f64(),
                v["net"]["rx"].as_f64(),
                v["per"][0].as_f64(),
                v["temp"].is_null()
            ),
            (Some(100.0), Some(7.0), Some(5.0), Some(7.0), true)
        );
    }
}
