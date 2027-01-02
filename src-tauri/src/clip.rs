//! This PC's clipboard. The program reads and writes it, not the page: this way it doesn't depend on the internal
//! browser's permission, which can be denied forever.
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::{borrow::Cow, path::PathBuf, sync::Mutex};

static CLIP: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
pub fn with<T>(f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>) -> Option<T> {
    let mut c = CLIP.lock().unwrap();
    if c.is_none() {
        *c = arboard::Clipboard::new().ok()
    }
    f(c.as_mut()?).ok()
}

#[cfg(target_os = "linux")]
pub fn mark(text: String) {
    use arboard::{LinuxClipboardKind::Primary, SetExtLinux};
    with(|c| c.set().clipboard(Primary).text(text));
}
/// Marked last, here or in another program.
#[cfg(target_os = "linux")]
pub fn marked() -> Option<String> {
    use arboard::{GetExtLinux, LinuxClipboardKind::Primary};
    with(|c| c.get().clipboard(Primary).text())
}
#[cfg(not(target_os = "linux"))]
pub fn mark(_: String) {}
#[cfg(not(target_os = "linux"))]
pub fn marked() -> Option<String> {
    None
}

/// What there is to paste among files.
pub enum Pasted {
    /// Copied in the file manager. Empty: something that isn't a file on this PC (from an archive, from the network).
    Files(Vec<PathBuf>),
    Text(String),
    /// Something else, or nothing.
    Other,
    /// It can't be read, so it says nothing about what was copied last.
    Closed,
}
pub fn pasted() -> Pasted {
    use arboard::Error::ContentNotAvailable;
    let mut c = CLIP.lock().unwrap();
    if c.is_none() {
        *c = arboard::Clipboard::new().ok()
    }
    let Some(c) = c.as_mut() else { return Pasted::Closed };
    match c.get().file_list() {
        Ok(l) => return Pasted::Files(l.into_iter().filter(|f| f.is_absolute()).collect()),
        Err(ContentNotAvailable) => {}
        Err(_) => return Pasted::Closed,
    }
    match c.get_text() {
        Ok(t) => Pasted::Text(t),
        Err(ContentNotAvailable) => Pasted::Other,
        Err(_) => Pasted::Closed,
    }
}

const TEXT: usize = 5 << 20;
const PIXELS: usize = 40_000_000;
/// Windows counts the changes: if the number is the same there is no need to read anything.
#[cfg(windows)]
fn count() -> Option<String> {
    match unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() } {
        0 => None,
        n => Some(n.to_string()),
    }
}
#[cfg(not(windows))]
fn count() -> Option<String> {
    None
}
fn hash(b: &[u8]) -> String {
    use sha2::Digest;
    B64.encode(sha2::Sha256::digest(b))
}
/// Towards the remote desktop, lines always end the way Windows wants them.
fn crlf(t: &str) -> String {
    t.replace("\r\n", "\n").replace('\n', "\r\n")
}
fn local(t: &str) -> String {
    if cfg!(windows) { crlf(t) } else { t.replace("\r\n", "\n") }
}

fn to_png(i: &arboard::ImageData) -> Option<Vec<u8>> {
    let mut o = vec![];
    let mut e = png::Encoder::new(&mut o, i.width as u32, i.height as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    let mut w = e.write_header().ok()?;
    w.write_image_data(&i.bytes).ok()?;
    w.finish().ok()?;
    Some(o)
}
/// The image comes from the server: size and memory have a ceiling.
pub fn from_png(b: &[u8]) -> Option<arboard::ImageData<'static>> {
    let mut d = png::Decoder::new_with_limits(std::io::Cursor::new(b), png::Limits { bytes: 256 << 20 });
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = d.read_info().ok()?;
    let (w, h) = (r.info().width as usize, r.info().height as usize);
    if w.checked_mul(h)? > PIXELS {
        return None;
    }
    let mut o = vec![0; r.output_buffer_size()?];
    let f = r.next_frame(&mut o).ok()?;
    o.truncate(f.buffer_size());
    let o = match f.color_type {
        png::ColorType::Rgba => o,
        png::ColorType::GrayscaleAlpha => o.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        _ => return None,
    };
    (o.len() == w * h * 4).then_some(arboard::ImageData { width: w, height: h, bytes: Cow::Owned(o) })
}

/// Content of the clipboard, or null if it is the same as `known`.
pub fn read(known: &str) -> Value {
    let n = count();
    if n.as_deref() == Some(known) {
        return Value::Null;
    }
    let text = with(|c| c.get_text()).filter(|t| !t.is_empty());
    let (k, mut v) = if let Some(t) = text {
        if t.len() > TEXT {
            return Value::Null;
        }
        let html = with(|c| c.get().html()).filter(|h| !h.is_empty() && h.len() < TEXT);
        (hash(format!("{t}\0{}", html.as_deref().unwrap_or("")).as_bytes()), json!({ "text": crlf(&t), "html": html }))
    } else if let Some(i) = with(|c| c.get_image()).filter(|i| i.width * i.height <= PIXELS) {
        let k = hash(&i.bytes);
        if k == known {
            return Value::Null;
        }
        let Some(p) = to_png(&i) else { return Value::Null };
        (k, json!({ "png": B64.encode(p) }))
    } else {
        return Value::Null;
    };
    let k = n.unwrap_or(k);
    if k == known {
        return Value::Null;
    }
    v["key"] = json!(k);
    v
}
/// Puts in the clipboard what was copied in the remote desktop.
pub fn write(v: &Value) {
    let t = |k: &str| v[k].as_str().filter(|x| !x.is_empty() && x.len() < TEXT);
    if let Some(x) = t("text") {
        let x = local(x);
        with(|c| match t("html") {
            Some(h) => c.set_html(h.to_string(), Some(x)),
            None => c.set_text(x),
        });
    } else if let Some(i) = v["png"].as_str().and_then(|p| from_png(&B64.decode(p).ok()?)) {
        with(|c| c.set_image(i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn images_and_lines() {
        let i = arboard::ImageData { width: 2, height: 1, bytes: Cow::Owned(vec![1, 2, 3, 255, 4, 5, 6, 0]) };
        let p = to_png(&i).unwrap();
        let j = from_png(&p).unwrap();
        assert_eq!((j.width, j.height, &j.bytes), (2, 1, &i.bytes));
        assert!(from_png(b"no").is_none());
        assert!(from_png(&p[..p.len() / 2]).is_none());
        for (c, b, want) in [
            (png::ColorType::Rgb, &[9u8, 8, 7][..], [9u8, 8, 7, 255]),
            (png::ColorType::Grayscale, &[9][..], [9, 9, 9, 255]),
        ] {
            let mut o = vec![];
            let mut e = png::Encoder::new(&mut o, 1, 1);
            e.set_color(c);
            e.write_header().unwrap().write_image_data(b).unwrap();
            assert_eq!(&from_png(&o).unwrap().bytes[..], want)
        }
        assert_eq!(crlf("a\nb\r\nc"), "a\r\nb\r\nc")
    }
}
