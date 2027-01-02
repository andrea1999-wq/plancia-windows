//! Windows of the remote desktops: each can cover one or more screens and remembers where it was.
use crate::{
    app::{App, test},
    ssh::s,
    tr,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
use tauri::{Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

/// One of the PC's screens in real pixels, as the remote desktop sees them.
#[derive(Clone, Copy, Deserialize, Debug, PartialEq)]
pub struct Rect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}
#[derive(Clone, Deserialize)]
struct Monitor {
    id: u64,
    #[serde(flatten)]
    r: Rect,
    scale: f64,
    primary: bool,
}
#[derive(Default)]
struct Desk {
    normal: Option<Rect>,
    full: Option<Vec<u64>>,
}
#[derive(Default)]
pub struct Desks(Mutex<HashMap<String, Desk>>);

/// Sizes of the monitors relative to the main one, which for RDP is always at 0,0.
fn layout(l: &[&Monitor]) -> Value {
    let p = l.iter().find(|m| m.primary).or_else(|| l.iter().min_by_key(|m| (m.r.x, m.r.y))).unwrap();
    let o = p.r;
    l.iter()
        .map(|m| {
            json!({
                "left": m.r.x - o.x,
                "top": m.r.y - o.y,
                "right": m.r.x - o.x + m.r.width - 1,
                "bottom": m.r.y - o.y + m.r.height - 1,
                "primary": m.id == p.id,
            })
        })
        .collect()
}
fn union(l: &[&Monitor]) -> Rect {
    let f = |g: fn(&Rect) -> i32| l.iter().map(move |m| g(&m.r));
    let (x, y) = (f(|r| r.x).min().unwrap(), f(|r| r.y).min().unwrap());
    Rect { x, y, width: f(|r| r.x + r.width).max().unwrap() - x, height: f(|r| r.y + r.height).max().unwrap() - y }
}
fn monitors(w: &WebviewWindow) -> Vec<Monitor> {
    if let Some(l) = test("PLANCIA_SCHERMI").and_then(|t| serde_json::from_str(&t).ok()) {
        return l;
    }
    let main = w.primary_monitor().ok().flatten().map(|m| *m.position());
    let even = |n: u32| (n as i32 + 1) / 2 * 2;
    w.available_monitors()
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(i, m)| Monitor {
            id: i as u64,
            r: Rect {
                x: m.position().x,
                y: m.position().y,
                width: even(m.size().width),
                height: even(m.size().height),
            },
            scale: m.scale_factor(),
            primary: main == Some(*m.position()),
        })
        .collect()
}
fn current_rect(w: &WebviewWindow) -> Option<Rect> {
    let (p, z) = (w.outer_position().ok()?, w.inner_size().ok()?);
    Some(Rect { x: p.x, y: p.y, width: z.width as i32, height: z.height as i32 })
}
fn set_rect(w: &WebviewWindow, r: Rect) {
    let _ = w.set_position(PhysicalPosition::new(r.x, r.y));
    let _ = w.set_size(PhysicalSize::new(r.width.max(1) as u32, r.height.max(1) as u32));
}
async fn sleep_ms(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await
}
/// In full screen there is no resize border: it would take the mouse at the top of the screen and the bar would never
/// come back. Windows' shadow steals a few pixels at the sides. On Linux GTK would shrink the window: there the bar
/// takes care of it (desk.tsx).
fn edges(w: &WebviewWindow, on: bool) {
    if cfg!(windows) {
        let _ = w.set_shadow(on);
        let _ = w.set_resizable(on);
    }
}
/// With screens at different scales Windows touches up the size after the move: it is repeated until it is right.
async fn cover(w: &WebviewWindow, r: Rect) -> bool {
    for _ in 0..4 {
        set_rect(w, r);
        sleep_ms(200).await;
        if current_rect(w)
            .is_none_or(|b| [b.x - r.x, b.y - r.y, b.width - r.width, b.height - r.height].iter().all(|d| d.abs() < 3))
        {
            return true;
        }
    }
    false
}
fn get(id: &str) -> Result<WebviewWindow, String> {
    crate::app().h.get_webview_window(&format!("desk-{id}")).ok_or_else(|| tr!("Sessione non trovata"))
}

/// On Windows the page of a minimised window still thinks it is visible: the program tells it, so the remote desktop
/// stops sending images.
pub fn tell_minimised(a: &App, w: &WebviewWindow, was: &AtomicBool) {
    if !cfg!(windows) {
        return;
    }
    let is = w.is_minimized().unwrap_or(false);
    if is != was.swap(is, SeqCst) {
        a.send(w.label(), "lowered", json!(is))
    }
}

pub fn open(a: &'static App, id: &str) -> Result<(), String> {
    let x = a
        .store
        .get_as(id, "session")
        .filter(|x| ["rdp", "vnc"].contains(&s(x, "kind")))
        .ok_or_else(|| tr!("Sessione non trovata"))?;
    let label = format!("desk-{id}");
    if let Some(w) = a.h.get_webview_window(&label) {
        let _ = w.unminimize();
        let _ = w.set_focus();
        return Ok(());
    }
    let b = WebviewWindowBuilder::new(&a.h, &label, WebviewUrl::App(format!("index.html#desktop={id}").into()))
        .title(format!("{} – {}", s(&x, "name"), crate::vaults::title(a)))
        .inner_size(1300., 820.)
        .min_inner_size(640., 420.)
        .decorations(false)
        .background_color(crate::app::paper(&a.settings()))
        .disable_drag_drop_handler()
        .on_navigation(crate::at_home);
    // On Windows WebView2 would ask for permission to use the clipboard at the first connection.
    #[cfg(windows)]
    let b = b.enable_clipboard_access();
    let b = match a.places.webview() {
        Some(d) => b.data_directory(d),
        None => b,
    };
    let w = b.build().map_err(|e| e.to_string())?;
    crate::vaults::mark(a, &w);
    a.desks.0.lock().unwrap().insert(id.into(), Desk::default());
    // The saved position counts only if it still falls on a screen that is on.
    if let Ok(b) = serde_json::from_value::<Rect>(a.settings()["desks"][id]["bounds"].clone())
        && monitors(&w).iter().any(|m| {
            b.x < m.r.x + m.r.width - 80
                && b.x + b.width > m.r.x + 80
                && b.y >= m.r.y - 20
                && b.y < m.r.y + m.r.height - 80
        })
    {
        set_rect(&w, b)
    }
    let (l, me, key) = (label, w.clone(), id.to_string());
    let (max, low) = (AtomicBool::new(false), AtomicBool::new(false));
    let full = move |a: &App| a.desks.0.lock().unwrap().get(&key).and_then(|d| d.full.clone());
    let id = id.to_string();
    w.on_window_event(move |e| {
        let a = crate::app();
        match e {
            WindowEvent::CloseRequested { .. } => {
                let d = a.desks.0.lock().unwrap().remove(&id).unwrap_or_default();
                let b = d.normal.or_else(|| current_rect(&me));
                let _ = a.set(|o| {
                    if !o["desks"].is_object() {
                        o["desks"] = json!({})
                    }
                    o["desks"][&id] = json!({
                        "bounds": b.map(|r| json!({ "x": r.x, "y": r.y, "width": r.width, "height": r.height })),
                        "full": d.full,
                    });
                });
            }
            WindowEvent::Destroyed => {
                a.desks.0.lock().unwrap().remove(&id);
                a.drop_asks(Some(&l));
                a.push()
            }
            WindowEvent::Resized(_) => {
                let m = me.is_maximized().unwrap_or(false);
                if m != max.swap(m, SeqCst) {
                    a.send(&l, "desk-max", json!(m))
                }
                tell_minimised(a, &me, &low)
            }
            WindowEvent::Focused(on) => {
                // On several screens the window stays above the taskbar only while it is being used.
                if full(a).is_some_and(|f| f.len() > 1) {
                    let _ = me.set_always_on_top(*on);
                }
                if *on {
                    crate::vaults::ahead(a, &me)
                }
            }
            _ => {}
        }
    });
    a.push();
    Ok(())
}
pub fn info(a: &App, id: &str) -> Result<Value, String> {
    let w = get(id)?;
    let l = monitors(&w);
    let b = current_rect(&w).unwrap_or(Rect { x: 0, y: 0, width: 1, height: 1 });
    let over = |r: &Rect| {
        ((b.x + b.width).min(r.x + r.width) - b.x.max(r.x)).max(0) as i64
            * ((b.y + b.height).min(r.y + r.height) - b.y.max(r.y)).max(0) as i64
    };
    let here = l.iter().rev().max_by_key(|m| over(&m.r)).map(|m| m.id);
    let full = a.desks.0.lock().unwrap().get(id).and_then(|d| d.full.clone());
    Ok(json!({
        "monitors": l.iter().map(|m| json!({
            "id": m.id,
            "x": m.r.x,
            "y": m.r.y,
            "width": m.r.width,
            "height": m.r.height,
            "scale": m.scale,
            "primary": m.primary,
        })).collect::<Vec<_>>(),
        "here": here,
        "full": full,
        "saved": a.settings()["desks"][id]["full"],
    }))
}
pub fn command(id: &str, c: &str) -> Result<(), String> {
    let w = get(id)?;
    let _ = match c {
        "riduci" => w.minimize(),
        "ingrandisci" => {
            if w.is_maximized().unwrap_or(false) {
                w.unmaximize()
            } else {
                w.maximize()
            }
        }
        "chiudi" => w.close(),
        _ => Ok(()),
    };
    Ok(())
}
/// Screens to cover (null = window). Returns the monitors to ask the server for when there is more than one.
pub async fn full(a: &App, id: &str, want: &Value) -> Result<Value, String> {
    let w = get(id)?;
    let all = monitors(&w);
    let ids: Option<Vec<u64>> = want.as_array().map(|l| l.iter().filter_map(Value::as_u64).collect());
    let list: Vec<&Monitor> = all.iter().filter(|m| ids.as_ref().is_some_and(|i| i.contains(&m.id))).collect();
    let was = a.desks.0.lock().unwrap().get(id).and_then(|d| d.full.clone());
    if ids.is_some() && list.is_empty() {
        return Ok(json!({ "full": was, "layout": null }));
    }
    let set = |f: &dyn Fn(&mut Desk)| {
        if let Some(d) = a.desks.0.lock().unwrap().get_mut(id) {
            f(d)
        }
    };
    let alone = w.is_fullscreen().unwrap_or(false);
    if was.is_none() && !alone {
        let b = current_rect(&w);
        set(&|d| d.normal = b)
    }
    if alone {
        let _ = w.set_fullscreen(false);
        tokio::time::sleep(Duration::from_millis(350)).await
    }
    if list.is_empty() {
        let _ = w.set_always_on_top(false);
        let b = a.desks.0.lock().unwrap().get_mut(id).and_then(|d| {
            d.full = None;
            d.normal.take()
        });
        edges(&w, true);
        if let Some(b) = b {
            set_rect(&w, b)
        }
        return Ok(json!({ "full": null, "layout": null }));
    }
    if w.is_maximized().unwrap_or(false) {
        let _ = w.unmaximize();
    }
    let now: Vec<u64> = list.iter().map(|m| m.id).collect();
    set(&|d| d.full = Some(now.clone()));
    let r = union(&list);
    // The full screen page is needed to receive Alt+Tab and the Windows key too; the size of the window is decided by
    // this file.
    let page = || {
        if cfg!(windows) {
            let _ = w.eval(
                "document.documentElement.requestFullscreen().then(() => navigator.keyboard?.lock?.()).catch(() => {})",
            );
        }
    };
    edges(&w, false);
    if list.len() == 1 {
        cover(&w, r).await;
        let _ = w.set_fullscreen(true);
        page()
    } else {
        // On Windows Tauri answers the full screen page by putting the window on a single monitor: it waits for that to
        // happen, removes it and widens the window.
        page();
        if cfg!(windows) {
            for _ in 0..12 {
                if w.is_fullscreen().unwrap_or(false) {
                    break;
                }
                sleep_ms(50).await
            }
        }
        for _ in 0..4 {
            if w.is_fullscreen().unwrap_or(false) {
                sleep_ms(100).await;
                let _ = w.set_fullscreen(false);
                sleep_ms(250).await
            }
            let good = cover(&w, r).await;
            sleep_ms(150).await;
            if good && !w.is_fullscreen().unwrap_or(false) {
                break;
            }
        }
        let _ = w.set_always_on_top(true);
    }
    Ok(json!({ "full": now, "layout": if list.len() > 1 { layout(&list) } else { Value::Null } }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn screens() {
        let m = |id, x, y, width, height, primary| Monitor { id, r: Rect { x, y, width, height }, scale: 1., primary };
        let (a, b) = (m(1, -1280, 0, 1280, 1024, false), m(2, 0, 0, 1920, 1080, true));
        assert_eq!(union(&[&a, &b]), Rect { x: -1280, y: 0, width: 3200, height: 1080 });
        assert_eq!(
            layout(&[&a, &b])[0],
            json!({ "left": -1280, "top": 0, "right": -1, "bottom": 1023, "primary": false })
        );
        assert_eq!(layout(&[&a])[0]["left"], 0)
    }
}
