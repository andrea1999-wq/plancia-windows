//! Finds the folder in which the marker has appeared. In two ways, because each has its gaps: the disks tell which files
//! are being created, but not every shared folder does; and the windows of Explorer say what they show, but something can
//! be dropped on a folder inside.
use super::{Marker, Markers};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Sender, channel},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{
            Com::*,
            Diagnostics::Debug::*,
            IO::*,
            Threading::*,
            Variant::VARIANT,
            WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE},
        },
        UI::Shell::*,
    },
    core::*,
};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: it is ours and nobody uses it any more.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The disks, and whether each is here or somewhere on the network.
fn disks() -> Vec<(PathBuf, bool)> {
    // SAFETY: calls that only read, with a text that outlives them.
    unsafe {
        let there = GetLogicalDrives();
        let kind = |c: u8| {
            let root = format!("{}:\\", c as char);
            match GetDriveTypeW(&HSTRING::from(&root)) {
                DRIVE_REMOVABLE | DRIVE_FIXED | DRIVE_RAMDISK => Some((root.into(), true)),
                DRIVE_REMOTE => Some((root.into(), false)),
                _ => None,
            }
        };
        (b'A'..=b'Z').filter(|c| there >> (c - b'A') & 1 == 1).filter_map(kind).collect()
    }
}

/// From when it returns until the marker is found, whatever is created on this PC is looked at, and in the shared folders
/// that are on the screen too. Only the name of the marker counts, nothing else is kept.
pub fn listen(marker: &Arc<Marker>, open: &[PathBuf]) {
    let begin = |roots: Vec<(PathBuf, bool)>| {
        let (tx, rx) = channel();
        for (root, _) in roots {
            let (marker, tx) = (marker.clone(), tx.clone());
            std::thread::spawn(move || follow(&root, &marker, tx));
        }
        rx
    };
    let shared = open.iter().filter(|d| d.to_string_lossy().starts_with(r"\\")).map(|d| (d.clone(), false));
    let (here, far) = disks().into_iter().chain(shared).partition(|d| d.1);
    // Until this returns Explorer creates nothing. On a PC with a lot to do the own disks take a moment too, and they must
    // not be missed. A server that is off is not waited for: the windows of Explorer may know as well.
    for (rx, patience) in [(begin(here), 5000), (begin(far), 500)] {
        let until = Instant::now() + Duration::from_millis(patience);
        while rx.recv_timeout(until.saturating_duration_since(Instant::now())).is_ok() {}
    }
}
/// Dropping `ready` says that this one listens, or never will.
fn follow(root: &Path, marker: &Marker, ready: Sender<()>) {
    const FILES: u32 = 64 << 10;
    // SAFETY: the buffer and the structure outlive every request: none is left behind, also when we give up.
    unsafe {
        // A card reader without a card must not open a window.
        let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, None);
        let dir = CreateFileW(
            &HSTRING::from(root),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        );
        let (Ok(dir), Ok(event)) = (dir.map(Handle), CreateEventW(None, true, false, None).map(Handle)) else { return };
        let mut buffer = vec![0u32; FILES as usize / 4];
        let mut ready = Some(ready);
        loop {
            let mut asked = OVERLAPPED { hEvent: event.0, ..Default::default() };
            let into = buffer.as_mut_ptr().cast();
            let what = FILE_NOTIFY_CHANGE_FILE_NAME;
            if ReadDirectoryChangesW(dir.0, into, FILES, true, what, None, Some(&mut asked), None).is_err() {
                return;
            }
            drop(ready.take());
            let mut got = 0;
            while WaitForSingleObject(event.0, 50) == WAIT_TIMEOUT {
                if marker.settled() {
                    let _ = CancelIoEx(dir.0, Some(&asked));
                    let _ = GetOverlappedResult(dir.0, &asked, &mut got, true);
                    return;
                }
            }
            if GetOverlappedResult(dir.0, &asked, &mut got, true).is_err() {
                return;
            }
            // Nothing: too much has happened at once, and some of it is lost. The windows of Explorer may still know.
            let bytes = std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), got.min(FILES) as usize);
            if let Some(f) = created(bytes, root, &marker.name) {
                return marker.found(root.join(f));
            }
        }
    }
}
/// The path, from the folder that is being watched, of a new file with this name.
fn created(mut list: &[u8], root: &Path, name: &str) -> Option<PathBuf> {
    let number = |b: &[u8], at: usize| b.get(at..at + 4).map(|n| u32::from_le_bytes(n.try_into().unwrap()));
    loop {
        let (next, what, len) = (number(list, 0)?, number(list, 4)?, number(list, 8)? as usize);
        let text: Vec<u16> =
            list.get(12..12 + len)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let path = String::from_utf16_lossy(&text);
        if what == FILE_ACTION_ADDED.0 || what == FILE_ACTION_RENAMED_NEW_NAME.0 {
            let last = path.rsplit('\\').next().unwrap_or_default();
            if last == name {
                return Some(path.into());
            }
            // Windows doesn't promise to give the long name. In that case the folder has to be asked.
            if last.contains('~') {
                let long = root.join(&path[..path.len() - last.len()]).join(name);
                if long.symlink_metadata().is_ok() {
                    return Some(long);
                }
            }
        }
        if next == 0 {
            return None;
        }
        list = list.get(next as usize..)?
    }
}

/// The desktop and the folders on the screen in Explorer. It is asked from a thread of its own, because it may be busy.
pub fn open_folders(patience: Duration) -> Vec<PathBuf> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        // SAFETY: COM is there for this thread as long as its objects are, and what the system hands over is given back.
        unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return;
            }
            if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) {
                let _ = p.to_string().map(|d| tx.send(PathBuf::from(d)));
                CoTaskMemFree(Some(p.0.cast()))
            }
            let _ = windows(&tx);
            CoUninitialize()
        }
    });
    let until = Instant::now() + patience;
    std::iter::from_fn(|| rx.recv_timeout(until.saturating_duration_since(Instant::now())).ok()).collect()
}
/// Also its tabs: each counts as a window.
unsafe fn windows(tx: &Sender<PathBuf>) -> Result<()> {
    // SAFETY: as in `open_folders`; the buffer is as long as it is said to be.
    unsafe {
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        for i in 0..all.Count()? {
            let Ok(url) = all.Item(&VARIANT::from(i)).and_then(|w| w.cast::<IWebBrowser2>()?.LocationURL()) else {
                continue;
            };
            let mut path = [0u16; 2048];
            let mut len = path.len() as u32;
            // Anything that isn't a folder on a disk has no such address.
            if PathCreateFromUrlW(&HSTRING::from(url.to_string()), PWSTR(path.as_mut_ptr()), &mut len, 0).is_ok() {
                let _ = tx.send(PathBuf::from(String::from_utf16_lossy(&path[..len as usize])));
            }
        }
        Ok(())
    }
}
/// The folders inside these, one step down: something can be dropped on them too.
fn below(open: &[PathBuf]) -> impl Iterator<Item = PathBuf> {
    let all = open.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten();
    all.filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path())
}
/// Looks for the markers in the folders on the screen, until one is found or nobody waits any more. Also for those that
/// have taken so long that they weren't expected any more.
pub fn look(markers: Arc<Markers>, patience: Duration) {
    std::thread::spawn(move || {
        let until = Instant::now() + patience;
        while Instant::now() < until {
            let all = markers.all.lock().unwrap().clone();
            let missing: Vec<_> = all.iter().filter(|m| m.spot.lock().unwrap().is_none()).collect();
            if missing.is_empty() {
                return;
            }
            let open = open_folders(patience);
            for m in missing {
                let places = open.iter().cloned().chain(below(&open)).take_while(|_| Instant::now() < until);
                let file = places.map(|d| d.join(&m.name)).find(|f| f.symlink_metadata().is_ok());
                if let Some(f) = file.filter(|_| m.write_down(open.clone()).is_ok()) {
                    return m.found(f);
                }
            }
            std::thread::sleep(Duration::from_millis(100))
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fake::Dir, pending::Pending};
    fn marker(dir: &Dir) -> Arc<Marker> {
        let pending = Pending::new(&dir.0);
        let m = Marker::new(&pending, &Arc::default()).unwrap();
        *m.op.lock().unwrap() = Some(pending.open_marker(m.id.clone(), vec![]).unwrap());
        m
    }
    #[test]
    fn a_new_file_anywhere_below() {
        let (dir, own) = (Dir::new(), Dir::new());
        let below = dir.0.join("uno\\due ünö");
        std::fs::create_dir_all(&below).unwrap();
        let m = marker(&own);
        let (tx, rx) = channel();
        let (root, n) = (dir.0.clone(), m.clone());
        let t = std::thread::spawn(move || follow(&root, &n, tx));
        // It hangs up as soon as it listens.
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_err());
        for i in 0..50 {
            std::fs::write(below.join(format!("altro{i}")), "x").unwrap()
        }
        std::fs::write(below.join("x".to_string() + &m.name), "x").unwrap();
        std::fs::write(below.join(&m.name), "x").unwrap();
        t.join().unwrap();
        assert_eq!(m.take(), Some(below))
    }
    /// What the windows of Explorer say is enough, also for a folder inside.
    #[test]
    fn one_step_down() {
        let dir = Dir::new();
        std::fs::create_dir_all(dir.0.join("uno\\due")).unwrap();
        std::fs::write(dir.0.join("tre"), "x").unwrap();
        let open = [dir.0.clone(), dir.0.join("non c'è")];
        assert_eq!(below(&open).collect::<Vec<_>>(), [dir.0.join("uno")])
    }
    #[test]
    fn it_can_be_given_up() {
        let (dir, own) = (Dir::new(), Dir::new());
        let m = marker(&own);
        let (tx, rx) = channel();
        let (root, n) = (dir.0.clone(), m.clone());
        let t = std::thread::spawn(move || follow(&root, &n, tx));
        let _ = rx.recv();
        m.op.lock().unwrap().take().unwrap().finish();
        t.join().unwrap()
    }
    #[test]
    fn what_cannot_be_read() {
        for b in [&[][..], &[0; 5], &[0; 12], &[9, 0, 0, 0, 1, 0, 0, 0, 200, 0, 0, 0, 1]] {
            assert_eq!(created(b, Path::new("C:\\"), "x"), None)
        }
        assert!(disks().contains(&(PathBuf::from("C:\\"), true)));
    }
}
