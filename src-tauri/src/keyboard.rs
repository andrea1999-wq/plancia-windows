//! The keyboard in use on this PC, as Windows' number: the remote desktop must read the keys in the same way.
//! It used to look at the interface's language: with Windows in Italian and a German keyboard, Z and Y were swapped on
//! the other side.

/// 0 = unknown: the interface's language decides.
#[cfg(windows)]
pub fn layout() -> u32 {
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::GetKeyboardLayout,
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    };
    // The keyboard is chosen window by window: the one in front counts, which is Plancia.
    unsafe {
        from_windows(
            GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut())) as usize as u32
        )
    }
}
/// Low half = language, high half = key layout. From 0xE000 up they are input methods and variants without a direct
/// number: the language counts.
#[cfg(any(windows, test))]
fn from_windows(h: u32) -> u32 {
    match h >> 16 {
        0 | 0xe000.. => h & 0xffff,
        keys => keys,
    }
}

#[cfg(not(windows))]
pub fn layout() -> u32 {
    use std::process::{Command, Stdio};
    let run = |p: &str, a: &[&str]| {
        Command::new(p)
            .args(a)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    };
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let field = |t: &str, k: &str| {
        t.lines()
            .find_map(|l| l.trim().strip_prefix(k).map(|v| v.trim_matches([' ', '"', '=', ':']).to_string()))
            .unwrap_or_default()
    };
    // With Wayland the desktop holds the keyboard: GNOME puts the one in use first. With X11 the display says it. Last
    // comes the one chosen at installation.
    let gnome = || {
        ["mru-sources", "sources"]
            .iter()
            .map(|k| from_gnome(&run("gsettings", &["get", "org.gnome.desktop.input-sources", k])))
            .find(|n| *n > 0)
            .unwrap_or(0)
    };
    let screen = || {
        let t = run("setxkbmap", &["-query"]);
        from_xkb(&field(&t, "layout"), &field(&t, "variant"))
    };
    let system = || {
        ["/etc/default/keyboard", "/etc/vconsole.conf"]
            .iter()
            .map(|p| {
                let t = std::fs::read_to_string(p).unwrap_or_default();
                from_xkb(&field(&t, "XKBLAYOUT"), &field(&t, "XKBVARIANT"))
            })
            .find(|n| *n > 0)
            .unwrap_or(0)
    };
    let first = if wayland { gnome() } else { screen() };
    if first > 0 { first } else { system() }
}
/// `[('xkb', 'de'), ('xkb', 'us+intl')]`: the first is the one in use.
#[cfg(any(not(windows), test))]
fn from_gnome(t: &str) -> u32 {
    let k = t.split("('xkb', '").nth(1).and_then(|r| r.split('\'').next()).unwrap_or("");
    let (l, v) = k.split_once('+').unwrap_or((k, ""));
    from_xkb(l, v)
}
/// The keyboard's name on Linux; if there is more than one the first counts.
#[cfg(any(not(windows), test))]
fn from_xkb(layout: &str, variant: &str) -> u32 {
    let one = |t: &str| t.split(',').next().unwrap_or("").trim().to_string();
    let variant = one(variant);
    match one(layout).as_str() {
        "it" => 0x410,
        "de" | "at" => 0x407,
        "us" if variant.contains("intl") => 0x20409,
        "us" => 0x409,
        "gb" | "uk" => 0x809,
        "fr" => 0x40c,
        "es" => 0x40a,
        "latam" => 0x80a,
        "pt" => 0x816,
        "br" => 0x416,
        "be" => 0x80c,
        "nl" => 0x413,
        "ch" if variant.starts_with("fr") => 0x100c,
        "ch" => 0x807,
        "dk" => 0x406,
        "se" => 0x41d,
        "no" => 0x414,
        "fi" => 0x40b,
        "pl" => 0x415,
        "cz" => 0x405,
        "sk" => 0x41b,
        "hu" => 0x40e,
        "si" => 0x424,
        "hr" => 0x41a,
        "ro" => 0x418,
        "gr" => 0x408,
        "tr" => 0x41f,
        "ru" => 0x419,
        "ua" => 0x422,
        _ => 0,
    }
}

#[cfg(test)]
#[test]
fn keyboards() {
    for (h, k) in [
        (0x0410_0410, 0x410),
        (0x0407_0410, 0x407),
        (0x0409_0407, 0x409),
        (0xf0c2_0407, 0x407),
        (0xe001_0411, 0x411),
        (0x0410, 0x410),
    ] {
        assert_eq!(from_windows(h), k)
    }
    for (l, v, k) in [
        ("it", "", 0x410),
        ("de,us", "nodeadkeys,", 0x407),
        ("us", "altgr-intl", 0x20409),
        ("ch", "fr_nodeadkeys", 0x100c),
        ("ch", "", 0x807),
        ("", "", 0),
        ("marte", "", 0),
    ] {
        assert_eq!(from_xkb(l, v), k)
    }
    assert_eq!(
        (
            from_gnome("[('xkb', 'de'), ('xkb', 'us')]\n"),
            from_gnome("[('xkb', 'us+intl')]"),
            from_gnome("@a(ss) []"),
            from_gnome("[('ibus', 'anthy')]"),
            from_gnome("")
        ),
        (0x407, 0x20409, 0, 0, 0)
    );
}
