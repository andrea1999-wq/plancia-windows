//! What Explorer sees of us: the object behind the clipboard and behind a drag.
use super::{Held, Kept, Markers, drag::go, land, reachable, watch};
use crate::{app, tr};
use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::c_void,
    mem::ManuallyDrop,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst},
        mpsc::channel,
    },
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::{FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN},
        System::{
            Com::*,
            DataExchange::*,
            LibraryLoader::GetModuleHandleW,
            Memory::*,
            Ole::*,
            Rpc::{I_RpcBindingInqLocalClientPID, RPC_S_OK},
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

type Work = Box<dyn FnOnce() + Send>;
static WORK: Mutex<VecDeque<Work>> = Mutex::new(VecDeque::new());
static WINDOW: OnceLock<usize> = OnceLock::new();
const LOOK: u32 = WM_APP;
/// Counts what we have put in the clipboard.
static LAST: AtomicU64 = AtomicU64::new(0);
thread_local! {
    /// The last of these, with its number and the text in it.
    static OURS: RefCell<Option<(u64, IDataObject, String)>> = const { RefCell::new(None) };
}

/// Clipboard and drags belong to the thread of the main window. They get there as a message to a window of our own, and
/// not through Tauri: that would hold back everything else, the text of the terminals too, as long as a drag lasts.
pub fn start() {
    // SAFETY: called once, on the thread that handles the messages. The class and its procedure last as long as the program.
    unsafe {
        let Ok(here) = GetModuleHandleW(None) else { return };
        let name = w!("PlanciaExplorer");
        let class =
            WNDCLASSW { lpfnWndProc: Some(obey), hInstance: here.into(), lpszClassName: name, ..Default::default() };
        if OleInitialize(None).is_err() || RegisterClassW(&class) == 0 {
            return;
        }
        let (style, none) = (WINDOW_STYLE(0), WINDOW_EX_STYLE(0));
        if let Ok(w) =
            CreateWindowExW(none, name, None, style, 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(here.into()), None)
        {
            let _ = WINDOW.set(w.0 as usize);
        }
    }
}
unsafe extern "system" fn obey(w: HWND, message: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    if message == LOOK {
        // Anybody can send a message: it only says that there may be something in the list.
        loop {
            let next = WORK.lock().unwrap().pop_front();
            let Some(f) = next else { break };
            f()
        }
        return LRESULT(0);
    }
    // SAFETY: what Windows has given is handed on.
    unsafe { DefWindowProcW(w, message, a, b) }
}
/// Without this window files stay inside Plancia.
pub fn ready() -> bool {
    WINDOW.get().is_some()
}
fn on_main(f: impl FnOnce() + Send + 'static) -> bool {
    let Some(w) = WINDOW.get() else { return false };
    WORK.lock().unwrap().push_back(Box::new(f));
    // SAFETY: no pointers; the window lives as long as the program.
    unsafe { PostMessageW(Some(HWND(*w as *mut c_void)), LOOK, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// Does something with the clipboard, again and again if another program has it open in this very moment. False: it
/// didn't work, and nothing is done later either.
fn insist(f: impl Fn() -> bool + Send + Sync + 'static) -> bool {
    let (f, late) = (Arc::new(f), Arc::new(AtomicBool::new(false)));
    for _ in 0..20 {
        let (tx, rx) = channel();
        let (g, l) = (f.clone(), late.clone());
        let sent = on_main(move || {
            let _ = tx.send(!l.load(SeqCst) && g());
        });
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(true) => return true,
            Ok(false) if sent => std::thread::sleep(Duration::from_millis(50)),
            _ => break,
        }
    }
    late.store(true, SeqCst);
    false
}
/// Puts in the clipboard what was just copied in a panel: for Explorer, and as text. False: it didn't work.
pub fn offer(held: Held) -> bool {
    let Some(text) = held.text.clone() else { return false };
    let (kept, number) = (Kept::new(held), LAST.fetch_add(1, SeqCst) + 1);
    insist(move || {
        let data: IDataObject = Data::new(Some(text.clone()), Goods::Copied(kept.clone())).into();
        // SAFETY: on the thread that has initialised OLE; the object stays alive as long as the clipboard has it.
        let done = unsafe { OleSetClipboard(&data) }.is_ok();
        if done {
            OURS.set(Some((number, data, text.clone())))
        }
        done
    })
}
/// Something else has been copied since, also if it looks the same: another vault can have the same path, and there it is
/// another file. Only if that is certain.
pub fn taken() -> bool {
    let (tx, rx) = channel();
    let sent = on_main(move || {
        // SAFETY: on the thread that has initialised OLE, with an object that is still ours.
        let current =
            |d: &IDataObject| unsafe { windows_sys::Win32::System::Ole::OleIsCurrentClipboard(d.as_raw()) == S_OK.0 };
        let _ = tx.send(OURS.with_borrow(|ours| ours.as_ref().is_some_and(|o| !current(&o.1))));
    });
    sent && rx.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
}
/// What was copied can't be pasted any more, or Plancia closes: only the text stays, if nothing else has been copied.
pub fn withdraw() -> std::thread::JoinHandle<bool> {
    let number = LAST.load(SeqCst);
    std::thread::spawn(move || {
        insist(move || {
            OURS.with_borrow_mut(|ours| {
                let Some((_, data, text)) = ours.as_ref().filter(|o| o.0 <= number) else { return true };
                // SAFETY: as above. Asked directly, because `windows` makes the same of yes and no.
                let still = unsafe { windows_sys::Win32::System::Ole::OleIsCurrentClipboard(data.as_raw()) } == S_OK.0;
                if still {
                    let plain: IDataObject = Data::new(Some(text.clone()), Goods::Nothing).into();
                    // SAFETY: as above.
                    if unsafe { OleSetClipboard(&plain).and_then(|()| OleFlushClipboard()) }.is_err() {
                        return false;
                    }
                }
                *ours = None;
                true
            })
        })
    })
}
/// A drag out of a panel, for as long as the button is held down. Says where it has ended: `inside` one of our windows or
/// `outside`. `None`: nowhere.
pub async fn drag(held: Held, picture: Option<Vec<u8>>) -> Option<&'static str> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let sent = on_main(move || {
        let _ = tx.send(go(held, picture));
    });
    if sent { rx.await.ok()? } else { None }
}

/// What the object stands for.
pub enum Goods {
    /// Only its text.
    Nothing,
    Copied(Kept),
    Dragged(Kept),
}
struct Formats {
    list: u16,
    content: u16,
    effect: u16,
    hint: u16,
}
fn formats() -> &'static Formats {
    static ALL: OnceLock<Formats> = OnceLock::new();
    // SAFETY: fixed texts.
    let number = |name| unsafe { RegisterClipboardFormatW(name) as u16 };
    ALL.get_or_init(|| Formats {
        list: number(CFSTR_FILEDESCRIPTORW),
        content: number(CFSTR_FILECONTENTS),
        effect: number(CFSTR_PREFERREDDROPEFFECT),
        hint: number(CFSTR_DROPDESCRIPTION),
    })
}
/// Something handed over between programs. It is given back when dropped.
struct Medium(STGMEDIUM);
impl Drop for Medium {
    fn drop(&mut self) {
        // SAFETY: it is ours.
        unsafe { ReleaseStgMedium(&mut self.0) }
    }
}
impl Medium {
    fn bytes(b: &[u8]) -> Result<Self> {
        // SAFETY: as much memory as is written into it.
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, b.len())?;
            let p = GlobalLock(h);
            if p.is_null() {
                let _ = GlobalFree(Some(h));
                return Err(E_OUTOFMEMORY.into());
            }
            std::ptr::copy_nonoverlapping(b.as_ptr(), p.cast(), b.len());
            let _ = GlobalUnlock(h);
            Ok(Self::new(TYMED_HGLOBAL, STGMEDIUM_0 { hGlobal: h }))
        }
    }
    fn stream(s: IStream) -> Self {
        Self::new(TYMED_ISTREAM, STGMEDIUM_0 { pstm: ManuallyDrop::new(Some(s)) })
    }
    fn new(kind: TYMED, u: STGMEDIUM_0) -> Self {
        Self(STGMEDIUM { tymed: kind.0 as u32, u, pUnkForRelease: ManuallyDrop::new(None) })
    }
    fn copy(format: u16, m: &STGMEDIUM) -> Result<Self> {
        // SAFETY: `tymed` says which part of the union counts.
        unsafe {
            match TYMED(m.tymed as i32) {
                TYMED_HGLOBAL => {
                    let h = OleDuplicateData(HANDLE(m.u.hGlobal.0), CLIPBOARD_FORMAT(format), GMEM_MOVEABLE);
                    if h.0.is_null() {
                        return Err(E_OUTOFMEMORY.into());
                    }
                    Ok(Self::new(TYMED_HGLOBAL, STGMEDIUM_0 { hGlobal: HGLOBAL(h.0) }))
                }
                TYMED_ISTREAM => m.u.pstm.as_ref().map(|s| Self::stream(s.clone())).ok_or_else(|| E_POINTER.into()),
                _ => Err(DV_E_TYMED.into()),
            }
        }
    }
    /// To whoever has asked.
    fn hand_over(self) -> STGMEDIUM {
        // SAFETY: it is moved out, and not given back here.
        unsafe { std::ptr::read(&ManuallyDrop::new(self).0) }
    }
}
fn kind(format: u16, tymed: u32) -> FORMATETC {
    FORMATETC { cfFormat: format, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed }
}

/// Explorer calls it from its own threads, and so the calls arrive on others than the one of the window.
#[implement(IDataObject, IDataObjectAsyncCapability)]
pub struct Data {
    text: Option<String>,
    goods: Goods,
    markers: Arc<Markers>,
    /// What Windows itself leaves here during a drag, for example its picture.
    notes: Mutex<Vec<(u16, Medium)>>,
    at_work: AtomicUsize,
}
impl Data {
    /// During a drag this is true until the button has been released.
    pub fn held_down(&self) -> Arc<AtomicBool> {
        self.markers.dragged.clone()
    }
    pub fn new(text: Option<String>, goods: Goods) -> Self {
        let data = Self { text, goods, markers: Arc::default(), notes: Mutex::default(), at_work: 0.into() };
        // Until a folder says what it would do with the files, nothing is written next to the picture. Without this there
        // would be an empty box.
        let silent = DROPDESCRIPTION { r#type: DROPIMAGE_INVALID, ..Default::default() };
        // SAFETY: the plain bytes of a structure without references.
        let silent = unsafe { std::slice::from_raw_parts((&raw const silent).cast::<u8>(), size_of_val(&silent)) };
        if let (Goods::Dragged(_), Ok(m)) = (&data.goods, Medium::bytes(silent)) {
            data.notes.lock().unwrap().push((formats().hint, m))
        }
        data
    }
    /// Only Explorer gets to see files. Others, like every browser and what is built with one, would make themselves files in
    /// the temporary folder, some of them as soon as the pointer passes over their window, and never remove them. The
    /// page inside our own window is one of these; it knows what is being dragged without that.
    fn hides(&self, format: u16) -> bool {
        let all = formats();
        [all.list, all.content, all.effect].contains(&format) && !explorer_asks()
    }
    fn list(&self) -> Result<Medium> {
        let prepare = |m: &Arc<super::Marker>| {
            let open = watch::open_folders(Duration::from_millis(300));
            m.write_down(open.clone())?;
            watch::listen(m, &open);
            Ok(())
        };
        let m = self.markers.next(&app().pending, prepare).map_err(|why| {
            app().notice(&why, true);
            E_FAIL
        })?;
        let mut name = [0; 260];
        for (to, from) in name.iter_mut().zip(m.name.encode_utf16()) {
            *to = from
        }
        let d = FILEDESCRIPTORW {
            dwFlags: (FD_ATTRIBUTES.0 | FD_FILESIZE.0 | FD_PROGRESSUI.0 | FD_UNICODE.0) as u32,
            dwFileAttributes: (FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_HIDDEN).0,
            // With nothing in it Explorer would have nothing to ask us for, and we no moment to tell it to give up.
            nFileSizeLow: 1,
            cFileName: name,
            ..Default::default()
        };
        // SAFETY: the plain bytes of a structure without references.
        let d = unsafe { std::slice::from_raw_parts((&raw const d).cast::<u8>(), size_of_val(&d)) };
        Medium::bytes(&[&1u32.to_le_bytes(), d].concat())
    }
    fn get(&self, f: &FORMATETC) -> Result<Medium> {
        let (format, all) = (f.cfFormat, formats());
        if let Some(t) = self.text.as_ref().filter(|_| format == CF_UNICODETEXT.0) {
            return Medium::bytes(&t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<_>>());
        }
        if !matches!(self.goods, Goods::Nothing) && !self.hides(format) {
            if format == all.list {
                return self.list();
            }
            if format == all.content {
                if f.lindex > 0 {
                    return Err(DV_E_LINDEX.into());
                }
                let (Goods::Copied(held) | Goods::Dragged(held)) = &self.goods else {
                    return Err(DV_E_FORMATETC.into());
                };
                let content = Content { markers: self.markers.clone(), held: held.clone(), asked: false.into() };
                return Ok(Medium::stream(content.into()));
            }
            if format == all.effect {
                return Medium::bytes(&DROPEFFECT_COPY.0.to_le_bytes());
            }
        }
        let notes = self.notes.lock().unwrap();
        let (_, m) = notes.iter().find(|n| n.0 == format).ok_or(DV_E_FORMATETC)?;
        Medium::copy(format, &m.0)
    }
    /// Windows asks for this only once, when a drag begins, and then tells every window the same.
    fn kinds(&self) -> Vec<FORMATETC> {
        let (all, hglobal) = (formats(), TYMED_HGLOBAL.0 as u32);
        let mut l = vec![];
        if !matches!(self.goods, Goods::Nothing) {
            l.push(kind(all.list, hglobal));
            l.push(kind(all.content, TYMED_ISTREAM.0 as u32));
            l.push(kind(all.effect, hglobal))
        }
        if self.text.is_some() {
            l.push(kind(CF_UNICODETEXT.0, hglobal))
        }
        l.extend(self.notes.lock().unwrap().iter().map(|(f, m)| kind(*f, m.0.tymed)));
        l
    }
}
/// Who is calling right now? Calls from our own process, which Windows makes too, aren't Explorer's.
fn explorer_asks() -> bool {
    // SAFETY: the buffer is as long as it is said to be, and the process is closed again.
    unsafe {
        let (mut who, mut path, mut len) = (0, [0u16; 1024], 1024);
        if I_RpcBindingInqLocalClientPID(std::ptr::null_mut(), &mut who) != RPC_S_OK {
            return false;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, who) else { return false };
        let known = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        let path = String::from_utf16_lossy(&path[..len as usize]);
        known.is_ok() && path.rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe"))
    }
}

impl IDataObject_Impl for Data_Impl {
    fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
        // SAFETY: whoever calls gives a valid structure; the same below.
        self.get(unsafe { f.as_ref() }.ok_or(E_POINTER)?).map(Medium::hand_over)
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
        match unsafe { f.as_ref() } {
            None => E_POINTER,
            Some(f) if self.hides(f.cfFormat) => DV_E_FORMATETC,
            Some(f) if self.kinds().iter().any(|k| k.cfFormat == f.cfFormat && k.tymed & f.tymed != 0) => S_OK,
            Some(_) => DV_E_FORMATETC,
        }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        if let Some(out) = unsafe { out.as_mut() } {
            out.ptd = std::ptr::null_mut()
        }
        E_NOTIMPL
    }
    fn SetData(&self, f: *const FORMATETC, m: *const STGMEDIUM, ours: BOOL) -> Result<()> {
        let (f, m) = unsafe { (f.as_ref().ok_or(E_POINTER)?, m.as_ref().ok_or(E_POINTER)?) };
        // Whether Explorer has moved, copied or thrown away what it got says nothing about the files on the server: those
        // are never touched because of a drag to this PC.
        let m = if ours.as_bool() { Medium(unsafe { std::ptr::read(m) }) } else { Medium::copy(f.cfFormat, m)? };
        let mut notes = self.notes.lock().unwrap();
        notes.retain(|n| n.0 != f.cfFormat);
        notes.push((f.cfFormat, m));
        Ok(())
    }
    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        unsafe { SHCreateStdEnumFmtEtc(&self.kinds()) }
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}
/// Explorer may fetch everything from a thread of its own: neither its window nor ours stands still meanwhile.
impl IDataObjectAsyncCapability_Impl for Data_Impl {
    fn SetAsyncMode(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn GetAsyncMode(&self) -> Result<BOOL> {
        Ok(true.into())
    }
    fn StartOperation(&self, _: Ref<IBindCtx>) -> Result<()> {
        self.at_work.fetch_add(1, SeqCst);
        Ok(())
    }
    fn InOperation(&self) -> Result<BOOL> {
        Ok((self.at_work.load(SeqCst) > 0).into())
    }
    fn EndOperation(&self, _: HRESULT, _: Ref<IBindCtx>, _: u32) -> Result<()> {
        let _ = self.at_work.try_update(SeqCst, SeqCst, |n| n.checked_sub(1));
        Ok(())
    }
}

/// How long the marker may take to appear once its content is asked for. Explorer creates the file before it asks.
const APPEARS: Duration = Duration::from_secs(3);
/// The content of the marker: there is none. But whoever asks for it has created the file.
#[implement(IStream)]
struct Content {
    markers: Arc<Markers>,
    held: Kept,
    asked: AtomicBool,
}
impl Content {
    /// Finds out where, hands the files over, and says that the user has given up: no other answer makes Explorer remove its
    /// file without telling the user about an error.
    fn answer(&self) -> HRESULT {
        if !self.asked.swap(true, SeqCst) {
            watch::look(self.markers.clone(), APPEARS);
            match self.markers.folder(APPEARS) {
                Some((m, f)) if reachable(&f, &m.open.lock().unwrap(), &temporary()) => land(app(), self.held.get(), f),
                _ => app().notice(
                    &tr!(
                        "Non ho trovato la cartella in cui hai messo i file, quindi non è arrivato niente: riprova. Si possono incollare o trascinare solo sul desktop e nelle cartelle di Esplora file"
                    ),
                    true,
                ),
            }
        }
        HRESULT::from_win32(ERROR_CANCELLED.0)
    }
}
fn temporary() -> Vec<PathBuf> {
    // Ours may have been started with another one than Explorer's.
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let usual = local.iter().flat_map(|d| [d.join("Temp"), d.join(r"Microsoft\Windows\INetCache")]);
    [std::env::temp_dir()].into_iter().chain(usual).collect()
}
impl ISequentialStream_Impl for Content_Impl {
    fn Read(&self, _: *mut c_void, _: u32, got: *mut u32) -> HRESULT {
        // SAFETY: whoever calls gives a valid number or none; the same below.
        if let Some(got) = unsafe { got.as_mut() } {
            *got = 0
        }
        self.answer()
    }
    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}
impl IStream_Impl for Content_Impl {
    fn Seek(&self, _: i64, _: STREAM_SEEK, now: *mut u64) -> Result<()> {
        if let Some(now) = unsafe { now.as_mut() } {
            *now = 0
        }
        Ok(())
    }
    fn SetSize(&self, _: u64) -> Result<()> {
        Err(STG_E_ACCESSDENIED.into())
    }
    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> {
        Err(self.answer().into())
    }
    fn Commit(&self, _: &STGC) -> Result<()> {
        Ok(())
    }
    fn Revert(&self) -> Result<()> {
        Ok(())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }
    fn Stat(&self, out: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        let out = unsafe { out.as_mut() }.ok_or(E_POINTER)?;
        *out = STATSTG { r#type: STGTY_STREAM.0 as u32, cbSize: 1, grfMode: STGM_READ, ..Default::default() };
        Ok(())
    }
    fn Clone(&self) -> Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}
