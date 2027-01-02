//! A drag that can leave the window.
use super::{
    Held, Kept,
    shell::{Data, Goods},
};
use crate::{app, clip};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, Ole::*, Threading::GetCurrentThreadId},
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

/// Is the main button down right now? Windows counts here the buttons as they are on the mouse, before swapping them.
fn pressed() -> bool {
    // SAFETY: calls that only read.
    unsafe {
        let main = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        GetAsyncKeyState(main.0 as i32) < 0
    }
}

/// On the thread of the window. It returns when the button has been released or Esc pressed, and says where that was.
pub fn go(held: Held, picture: Option<Vec<u8>>) -> Option<&'static str> {
    // By the time the page's message arrives it may be over: Windows would drop everything where the pointer is now.
    if !pressed() {
        return None;
    }
    let data = Data::new(None, Goods::Dragged(Kept::new(held)));
    let down = data.held_down();
    down.store(true, SeqCst);
    let data: IDataObject = data.into();
    if let Some(p) = picture {
        let _ = show(&data, &p);
    }
    let over = Arc::new(AtomicBool::new(false));
    guard(over.clone());
    // Moving is for our own folders: what goes to the PC is always a copy, and Explorer refuses anything else.
    // SAFETY: on the thread that has initialised OLE.
    let r = unsafe { SHDoDragDrop(None, &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE) };
    let inside = over_us();
    down.store(false, SeqCst);
    over.store(true, SeqCst);
    r.ok().filter(|effect| *effect != DROPEFFECT_NONE).map(|_| if inside { "inside" } else { "outside" })
}
/// Is the pointer over one of our windows?
fn over_us() -> bool {
    // SAFETY: calls that only read.
    unsafe {
        let (mut p, mut whose) = (POINT::default(), 0);
        if GetCursorPos(&mut p).is_ok() {
            GetWindowThreadProcessId(GetAncestor(WindowFromPoint(p), GA_ROOT), Some(&mut whose));
        }
        whose == std::process::id()
    }
}
/// Windows looks for the keys in the window of the drag, but the keyboard is with the page, which belongs to another
/// process, and neither hears all of them. So Esc is handed on from here, and the page is told about Ctrl. And now and then it doesn't notice that the button was released, and the drag would go on for ever.
fn guard(over: Arc<AtomicBool>) {
    // SAFETY: a number of this thread.
    let window = unsafe { GetCurrentThreadId() };
    std::thread::spawn(move || {
        // Besides whether a key is down, Windows says whether it has been down since it was last asked.
        // SAFETY: calls that only read.
        let esc = || unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } != 0;
        let ctrl = || unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) } < 0;
        esc();
        let mut held = None;
        let mut since = Instant::now();
        while !over.load(SeqCst) {
            std::thread::sleep(Duration::from_millis(20));
            if pressed() {
                since = Instant::now()
            }
            if held != Some(ctrl()) {
                held = Some(ctrl());
                app().send("main", "dragCtrl", serde_json::json!(held))
            }
            // SAFETY: the structure says its own size; a window that is no longer there gets nothing.
            unsafe {
                if !esc() && since.elapsed() < Duration::from_secs(3) {
                    continue;
                }
                let mut now = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
                // Once something has been dropped, the mouse is free again.
                if GetGUIThreadInfo(window, &mut now).is_ok() && !now.hwndCapture.is_invalid() {
                    let key = WPARAM(VK_ESCAPE.0 as usize);
                    let _ = PostMessageW(Some(now.hwndCapture), WM_KEYDOWN, key, LPARAM(0));
                }
                since = Instant::now()
            }
        }
    });
}

/// The label under the pointer, drawn by the page.
fn show(data: &IDataObject, png: &[u8]) -> Result<()> {
    let image = clip::from_png(png).ok_or(E_INVALIDARG)?;
    let (width, height) = (image.width as i32, image.height as i32);
    // Windows wants blue first, and applies by itself how transparent they are.
    let pixels: Vec<u8> = image.bytes.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // From the top.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: the picture has room for exactly these pixels. Windows takes it over, unless it refuses.
    unsafe {
        let mut room = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut room, None, 0)?;
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), room.cast(), pixels.len());
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let scale = GetDpiForWindow(WindowFromPoint(at)).max(96) as i32;
        let drawn = SHDRAGIMAGE {
            sizeDragImage: SIZE { cx: width, cy: height },
            // The page has left the room for the pointer on its left. What Explorer writes comes below.
            ptOffset: POINT { x: 0, y: 21 * scale / 96 },
            hbmpDragImage: bitmap,
            crColorKey: COLORREF(u32::MAX),
        };
        let helper: Result<IDragSourceHelper2> = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER);
        helper
            .and_then(|h| {
                // Next to it Explorer writes what is going to happen, and where.
                let _ = h.SetFlags(DSH_ALLOWDROPDESCRIPTIONTEXT.0 as u32);
                h.InitializeFromBitmap(&drawn, data)
            })
            .inspect_err(|_| {
                let _ = DeleteObject(bitmap.into());
            })
    }
}
