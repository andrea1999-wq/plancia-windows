//! The vault's colour on the window's icon: in the taskbar and when switching windows two Plancias look the same otherwise.
use tauri::{WebviewWindow, image::Image};

/// The same as in `src/shared/colors.ts`.
const COLORS: [(&str, [u8; 3]); 8] = [
    ("rosso", [0xe5, 0x48, 0x4d]),
    ("arancio", [0xee, 0x7a, 0x2f]),
    ("giallo", [0xcf, 0x9a, 0x12]),
    ("verde", [0x3f, 0xa4, 0x5b]),
    ("acqua", [0x17, 0xa2, 0xa6]),
    ("blu", [0x3e, 0x7b, 0xfa]),
    ("viola", [0x8e, 0x5c, 0xf0]),
    ("rosa", [0xdc, 0x4f, 0x9b]),
];
/// A disc of this colour with a white edge, drawn over the picture. `at` and `radius` are in parts of the side.
fn disc(rgba: &mut [u8], side: u32, at: f32, radius: f32, color: [u8; 3]) {
    let (side, white) = (side as f32, [255; 3]);
    for (n, p) in rgba.chunks_exact_mut(4).enumerate() {
        let (x, y) = ((n as f32 % side).floor() + 0.5, (n as f32 / side).floor() + 0.5);
        let far = ((x / side - at).powi(2) + (y / side - at).powi(2)).sqrt();
        // How much of this point is inside, so that the edge isn't jagged.
        let inside = |r: f32| ((r - far) * side + 0.5).clamp(0., 1.);
        for (r, c) in [(radius, white), (radius * 0.78, color)] {
            let a = inside(r);
            for (k, c) in c.iter().enumerate() {
                p[k] = (p[k] as f32 * (1. - a) + *c as f32 * a) as u8
            }
            p[3] = (p[3] as f32).max(255. * a) as u8
        }
    }
}
/// A name of the list or the user's own, `#rrggbb`.
pub fn rgb(c: &str) -> Option<[u8; 3]> {
    if let Some(x) = COLORS.iter().find(|x| x.0 == c) {
        return Some(x.1);
    }
    let h = c.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let n = u32::from_str_radix(h, 16).ok()?.to_be_bytes();
    Some([n[1], n[2], n[3]])
}
/// As the interface writes it; empty = none.
pub fn valid(c: &str) -> bool {
    c.is_empty() || rgb(c).is_some()
}
/// The taskbar of Windows takes its picture from the program, and has a place of its own for this. It puts the windows
/// of all vaults behind one picture, where the last mark that was set wins: only for the window in front. Without any
/// mark the one of another window would come back, so a vault without a colour has a grey one.
#[cfg(windows)]
pub fn taskbar(w: &WebviewWindow, color: Option<&str>) {
    let mark = color.map(|c| rgb(c).unwrap_or([0x8d, 0x96, 0xaa])).map(|c| {
        let mut p = vec![0; 32 * 32 * 4];
        disc(&mut p, 32, 0.5, 0.48, c);
        Image::new_owned(p, 32, 32)
    });
    let _ = w.set_overlay_icon(mark);
}
/// `color` is the name in the list of the vaults; without one the icon is the usual one.
pub fn show(w: &WebviewWindow, color: Option<&str>) {
    use tauri::Manager;
    let Some(icon) = w.app_handle().default_window_icon().cloned() else { return };
    #[cfg(windows)]
    plain(w);
    let icon = match color.and_then(rgb) {
        Some(c) if icon.width() == icon.height() => {
            let mut p = icon.rgba().to_vec();
            disc(&mut p, icon.width(), 0.73, 0.26, c);
            Image::new_owned(p, icon.width(), icon.height())
        }
        _ => icon,
    };
    let _ = w.set_icon(icon);
}

#[cfg(windows)]
pub fn in_front(w: &WebviewWindow) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    // SAFETY: only asks for a number.
    w.hwnd().is_ok_and(|h| h.0 as usize == unsafe { GetForegroundWindow() } as usize)
}
/// This Plancia's window in front, 0 if it is somebody else's.
#[cfg(windows)]
pub fn front() -> usize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut p = 0;
    // SAFETY: asks for a number, and writes one here.
    let h = unsafe { GetForegroundWindow() };
    unsafe { GetWindowThreadProcessId(h, &mut p) };
    if p == std::process::id() { h as usize } else { 0 }
}
/// The window with this title, of another vault, comes to the front as soon as it is there. Windows leaves it behind if a
/// key is pressed in the meantime, and the password typed for it would go nowhere. The program in front may hand its
/// place over.
#[cfg(windows)]
pub fn bring(title: &str) {
    use std::time::Duration;
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetWindowTextW, IsIconic, IsWindowVisible, SetForegroundWindow,
        },
    };
    /// `at` = the title looked for, and then the window.
    unsafe extern "system" fn look(h: HWND, at: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: `bring` gives the address of its own pair, and waits for the end of the search.
        let at = unsafe { &mut *(at as *mut (String, HWND)) };
        let (mut text, mut class) = ([0u16; 128], [0u16; 32]);
        // SAFETY: Windows writes at most as many letters as there is room for, and says how many.
        let (n, m) = unsafe { (GetWindowTextW(h, text.as_mut_ptr(), 128), GetClassNameW(h, class.as_mut_ptr(), 32)) };
        let said = |t: &[u16], n: i32| String::from_utf16_lossy(&t[..n.max(0) as usize]);
        // Minimised it is brought back by its own Plancia first.
        let found = said(&class, m) == "Tauri Window"
            && said(&text, n) == at.0
            && unsafe { IsWindowVisible(h) != 0 && IsIconic(h) == 0 };
        if found {
            at.1 = h
        }
        !found as _
    }
    // Not if the user has gone to another program in the meantime.
    for _ in 0..600 {
        if front() == 0 {
            return;
        }
        let mut at: (String, HWND) = (title.into(), std::ptr::null_mut());
        // SAFETY: see `look`. The rest is a window's number, which Windows checks.
        unsafe {
            EnumWindows(Some(look), &raw mut at as LPARAM);
            if !at.1.is_null() {
                SetForegroundWindow(at.1);
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(30))
    }
}
/// A taskbar that shows every window by itself takes the window's big icon instead: without the colour, because the mark
/// is drawn over it.
#[cfg(windows)]
fn plain(w: &WebviewWindow) {
    use windows_sys::Win32::{
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            ICON_BIG, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadImageW, PostMessageW, WM_SETICON,
        },
    };
    let Ok(h) = w.hwnd() else { return };
    // SAFETY: the picture is the program's own, which `tauri-build` stores under this number, and shared: Windows frees
    // it with the program. Of the window only a number is passed on.
    unsafe {
        let i = LoadImageW(
            GetModuleHandleW(std::ptr::null()),
            IDI_APPLICATION,
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        );
        if !i.is_null() {
            PostMessageW(h.0 as _, WM_SETICON, ICON_BIG as usize, i as isize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_colours_as_the_interface() {
        let ts = include_str!("../../src/shared/colors.ts");
        let l: Vec<String> = ts.lines().filter(|l| l.contains(": '#")).map(|l| l.trim().into()).collect();
        let mine = COLORS.map(|(n, [r, g, b])| format!("{n}: '#{r:02x}{g:02x}{b:02x}',"));
        assert_eq!(l, mine)
    }
    #[test]
    fn own_colours() {
        assert_eq!((rgb("blu"), rgb("#3e7bfa"), rgb("#0A0b0c")), (rgb("#3E7BFA"), rgb("blu"), Some([10, 11, 12])));
        for c in ["", "#", "#12345", "#1234567", "#+12345", "123456", "#12345é", "red", "url(x)"] {
            assert!(rgb(c).is_none(), "{c}");
            assert_eq!(valid(c), c.is_empty())
        }
    }
    #[test]
    fn only_in_its_corner() {
        let mut p = [10, 20, 30, 0].repeat(64 * 64);
        disc(&mut p, 64, 0.73, 0.26, [1, 2, 3]);
        let at = |x: usize, y: usize| <[u8; 4]>::try_from(&p[(y * 64 + x) * 4..][..4]).unwrap();
        assert_eq!((at(5, 5), at(46, 46)), ([10, 20, 30, 0], [1, 2, 3, 255]));
        // The edge is white.
        assert_eq!(at(46, 32), [255, 255, 255, 255])
    }
}
