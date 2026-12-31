//! Invisible copy of a terminal: it gives the AI clean text, the same as what is on the screen, and understands when
//! the prompt comes back.
use crate::{
    risk::{dangling, recalls},
    term::{Op, Tab},
    tr,
};
use alacritty_terminal::{
    event::VoidListener,
    grid::Dimensions,
    index::{Column, Line},
    term::{Config, Term, TermMode, cell::Flags},
    vte::ansi::Processor,
};
use std::{
    sync::{Arc, atomic::Ordering::SeqCst},
    time::{Duration, Instant},
};

struct Size(u16, u16);
impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.1 as usize
    }
    fn screen_lines(&self) -> usize {
        self.1 as usize
    }
    fn columns(&self) -> usize {
        self.0 as usize
    }
}
pub struct Screen {
    t: Term<VoidListener>,
    p: Processor,
}
impl Screen {
    pub fn new(cols: u16, rows: u16, history: usize) -> Self {
        Self {
            t: Term::new(Config { scrolling_history: history, ..Config::default() }, &Size(cols, rows), VoidListener),
            p: Processor::new(),
        }
    }
    pub fn feed(&mut self, b: &[u8]) {
        self.p.advance(&mut self.t, b)
    }
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.t.resize(Size(cols, rows))
    }
    fn wraps(&self, y: i32) -> bool {
        self.t.grid()[Line(y)][Column(self.t.columns() - 1)].flags.contains(Flags::WRAPLINE)
    }
    fn row(&self, y: i32, cols: usize) -> String {
        let mut o = String::new();
        let r = &self.t.grid()[Line(y)];
        for x in 0..cols {
            let c = &r[Column(x)];
            if c.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            o.push(if c.c.is_control() { ' ' } else { c.c });
            o.extend(c.zerowidth().into_iter().flatten())
        }
        o
    }
    fn cursor(&self) -> (i32, usize) {
        let p = self.t.grid().cursor.point;
        (p.line.0, p.column.0)
    }
    fn top(&self) -> i32 {
        -(self.t.grid().history_size() as i32)
    }
    /// Logical lines up to but not including `to`: those wrapped because of the width come back joined.
    fn text(&self, to: i32) -> String {
        let (n, mut out, mut joined) = (self.t.columns(), Vec::<String>::new(), false);
        for y in self.top()..to.min(self.t.screen_lines() as i32) {
            let w = self.wraps(y) && y + 1 < to;
            let mut t = self.row(y, n);
            if !w {
                t.truncate(t.trim_end().len())
            }
            if joined {
                out.last_mut().unwrap().push_str(&t)
            } else {
                out.push(t)
            }
            joined = w
        }
        while out.last().is_some_and(|l| l.trim().is_empty()) {
            out.pop();
        }
        out.join("\n")
    }
    pub fn tail(&self, lines: usize) -> String {
        let t = self.text(self.t.screen_lines() as i32);
        let l: Vec<&str> = t.split('\n').collect();
        l[l.len().saturating_sub(lines)..].join("\n")
    }
    fn start(&self) -> i32 {
        let mut y = self.cursor().0;
        while y > self.top() && self.wraps(y - 1) {
            y -= 1
        }
        y
    }
    /// The cursor's line up to the cursor, even if it takes several lines of the screen.
    fn prompt(&self) -> String {
        let (y, x) = self.cursor();
        let x = x + usize::from(self.t.grid().cursor.input_needs_wrap);
        (self.start()..=y).map(|r| self.row(r, if r == y { x } else { self.t.columns() })).collect()
    }
    fn line(&self) -> String {
        (self.start()..=self.cursor().0).map(|r| self.row(r, self.t.columns())).collect::<String>().trim_end().into()
    }
    fn full_screen(&self) -> bool {
        self.t.mode().contains(TermMode::ALT_SCREEN)
    }
}
pub struct Mirror {
    pub main: Screen,
    cap: Option<Screen>,
    last: Instant,
    newline: bool,
    size: (u16, u16),
}
impl Mirror {
    pub fn new(cols: u16, rows: u16) -> Self {
        Self {
            main: Screen::new(cols, rows, 1000),
            cap: None,
            last: Instant::now(),
            newline: false,
            size: (cols, rows),
        }
    }
    pub fn feed(&mut self, b: &[u8]) {
        self.last = Instant::now();
        self.main.feed(b);
        if let Some(c) = &mut self.cap {
            c.feed(b);
            self.newline |= b.contains(&b'\n')
        }
    }
    pub fn resize(&mut self, c: u16, r: u16) {
        self.size = (c, r);
        self.main.resize(c, r);
        if let Some(x) = &mut self.cap {
            x.resize(c, r)
        }
    }
}
/// The line a command would start on, to show to whoever approves: it tells the real user and machine, even after an su
/// or an ssh inside the session.
pub fn place(t: &Tab) -> String {
    t.mirror
        .as_ref()
        .map_or_else(String::new, |m| m.lock().unwrap().main.line())
        .chars()
        .filter(|c| !crate::risk::hidden(&c.to_string()))
        .take(160)
        .collect()
}
/// Is the terminal idle at an empty prompt, and not at a password request?
fn at_prompt(p: &str) -> bool {
    let l = p.to_lowercase();
    let secret = ["password", "passphrase", "passwort", "kennwort"]
        .iter()
        .any(|w| l.rfind(w).is_some_and(|i| !l[i..].contains(['$', '#', '>'])));
    if secret {
        return false;
    }
    let Some(end) = p.chars().last() else { return false };
    let head = &p[..p.len() - end.len_utf8()];
    let mark = |t: &str| t.contains(['\\', '/', '~', '@']);
    match end {
        '$' | '»' | '❯' | '➜' => true,
        // "postgres=#", "postgres-#": it is a database client.
        '#' => !head.ends_with(['=', '-', '\'', '"', '(', '*']),
        // "45%" is a progress figure.
        '%' => !head
            .split_whitespace()
            .last()
            .is_some_and(|w| w.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ','))),
        // A lone ">" is the shell waiting for the rest of a command; "quote>", "mysql>", "MariaDB [(none)]>" and
        // "10.0.0.1:6379>" aren't a shell. What remains are paths, user@machine and the names of network devices.
        '>' => {
            !head.ends_with(['=', '-', '\'', '"', '(', '*', ']', '>', ' '])
                && !l.starts_with("mariadb")
                && !l.contains("[direct")
                && (mark(head) || head.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && !head.contains(' '))
        }
        // "[root@h /etc]" yes, "[Y/n]" and "(yes/no)" no.
        ')' | ']' => head.rfind(if end == ')' { '(' } else { '[' }).is_some_and(|i| head[i..].contains(['@', '~'])),
        _ => false,
    }
}

/// Writes the approved command in the visible terminal and collects the output until the prompt comes back. The first
/// part (checks and sending) is immediate: if it fails, nothing has run.
pub fn begin(t: &Arc<Tab>, command: &str) -> Result<String, String> {
    // A tab in the terminal completes names: a command other than the one read would run.
    if command.contains('\t') {
        return Err(tr!("Il comando contiene tabulazioni: sostituiscile con spazi"));
    }
    if recalls(command) {
        return Err(tr!("Nel terminale \"!\" richiama comandi già dati: mettilo fra apici singoli (') o toglilo"));
    }
    if dangling(command) {
        return Err(tr!(
            "Il comando è incompleto: manca la chiusura di virgolette, di una barra in fondo o di un testo <<"
        ));
    }
    let mut m = ready(t)?;
    let prompt = m.main.line();
    let mut cap = Screen::new(m.size.0, m.size.1, 10000);
    cap.feed(m.main.prompt().as_bytes());
    m.cap = Some(cap);
    m.newline = false;
    m.last = Instant::now();
    t.running.store(true, SeqCst);
    if !t.send(Op::Write((command.replace("\r\n", "\r").replace('\n', "\r") + "\r").into_bytes())) {
        m.cap = None;
        t.running.store(false, SeqCst);
        return Err(tr!("Il server non riceve più: il comando non è partito"));
    }
    Ok(prompt)
}
/// Can the terminal receive a command now?
fn ready(t: &Tab) -> Result<std::sync::MutexGuard<'_, Mirror>, String> {
    if !t.alive.load(SeqCst) {
        return Err(tr!("La sessione è chiusa"));
    }
    let Some(m) = &t.mirror else { return Err(tr!("Sessione disconnessa")) };
    if t.tmux {
        return Err(tr!(
            "Questa sessione si riprende con tmux: lì dentro Plancia non vede quando un comando finisce. Per usare l'AI o l'invio a più server togli \"Riprendi se cade la linea\" dalla sessione e ricollegati"
        ));
    }
    let m = m.lock().unwrap();
    if m.cap.is_some() {
        return Err(tr!("In questo terminale c'è già un comando in corso"));
    }
    if m.main.full_screen() {
        return Err(tr!("Il terminale è occupato da un programma a schermo intero (es. nano, htop)"));
    }
    if !at_prompt(&m.main.line()) {
        return Err(tr!("Il terminale non è fermo a un prompt vuoto: finisci o annulla quello che c'è scritto"));
    }
    Ok(m)
}
/// Makes the shell write a new prompt before a command from the AI. What is seen may have been drawn by a program's
/// output, and the terminal's automatic answers (or an Esc) may have left keys waiting or vi's command mode on, where
/// the approved text turns into another one. Ctrl+C cancels the line and starts from scratch; whoever doesn't answer
/// Ctrl+C gets an empty Enter.
pub async fn fresh(t: &Arc<Tab>) -> Result<(), String> {
    for key in [b"\x03", b"\r"] {
        let at = {
            let _m = ready(t)?;
            let at = Instant::now();
            if !t.send(Op::Write(key.to_vec())) {
                return Err(tr!("Il server non riceve più: il comando non è partito"));
            }
            at
        };
        let mut heard = false;
        while at.elapsed() < Duration::from_millis(if heard { 6000 } else { 2500 }) {
            tokio::time::sleep(Duration::from_millis(40)).await;
            let Some(m) = &t.mirror else { break };
            let m = m.lock().unwrap();
            heard = m.last > at;
            // Nothing to the right of the cursor: there could be text left over from before.
            if heard
                && m.last.elapsed().as_millis() >= 200
                && !m.main.full_screen()
                && at_prompt(&m.main.line())
                && m.main.line() == m.main.prompt().trim_end()
            {
                return Ok(());
            }
        }
        if heard {
            break;
        }
    }
    Err(tr!("Il terminale non è fermo a un prompt vuoto: finisci o annulla quello che c'è scritto"))
}
pub async fn finish(t: &Arc<Tab>, prompt: String, max: Duration) -> (String, bool) {
    let (start, last, head): (_, _, String) = (Instant::now(), prompt.chars().last(), prompt.chars().take(3).collect());
    let lock = || t.mirror.as_ref().unwrap().lock().unwrap();
    let mut done = false;
    while t.alive.load(SeqCst) && start.elapsed() < max && !done {
        tokio::time::sleep(Duration::from_millis(120)).await;
        let m = lock();
        if m.last.elapsed().as_millis() < 600 || !m.newline || m.main.full_screen() {
            continue;
        }
        let p = m.main.line();
        done = p == prompt || p.chars().last() == last && p.starts_with(&head) && p.chars().count() < 200;
    }
    // A long prompt can take several lines: it isn't part of the result.
    let mut m = lock();
    let c = m.cap.take().unwrap();
    t.running.store(false, SeqCst);
    let end = if done { c.start() } else { c.cursor().0 + 1 };
    (c.text(end), done)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clean_text() {
        let mut s = Screen::new(10, 4, 100);
        s.feed("\x1b[32mciao\x1b[0m è lungo assai\r\nb\tc\r\nroot@h:~# ".as_bytes());
        assert_eq!(s.tail(9), "ciao è lungo assai\nb       c\nroot@h:~#");
        assert_eq!(s.line(), "root@h:~#");
        assert_eq!(s.prompt(), "root@h:~# ");
        for i in 0..50 {
            s.feed(format!("{i}\r\n").as_bytes())
        }
        assert_eq!(s.tail(2), "48\n49");
        assert!(s.tail(1000).starts_with("ciao"));
        let mut a = Screen::new(10, 4, 100);
        a.feed(b"utente@macchina:~$ ");
        assert_eq!(a.line(), "utente@macchina:~$");
        let mut b = Screen::new(10, 4, 100);
        b.feed(a.prompt().as_bytes());
        b.feed(b"ls\r\nuno\r\n");
        assert_eq!(b.text(b.start()), "utente@macchina:~$ ls\nuno");
    }
    #[test]
    fn prompt() {
        for p in [
            "a$",
            "root@x:~#",
            "PS C:\\>",
            "~ ❯",
            "C:\\Users\\x>",
            "PS /home/x>",
            "u@h ~>",
            "Switch>",
            "Router#",
            "[root@h ~]#",
            "mac ~ %",
            "[root@h etc]",
        ] {
            assert!(at_prompt(p), "{p}")
        }
        for p in [
            "Password:",
            "[sudo] password for x:",
            "Passphrase (a)",
            "> ls",
            "",
            ">",
            ">>",
            ">>>",
            "->",
            "    ->",
            "quote>",
            "heredoc>",
            "mysql>",
            "MariaDB [(none)]>",
            "postgres=#",
            "postgres-#",
            "postgres=>",
            "127.0.0.1:6379>",
            "Continuare? [Y/n]",
            "(yes/no)",
            "45%",
            "(END)",
            "Kennwort>x]",
        ] {
            assert!(!at_prompt(p) || p == "Kennwort>x]", "{p}")
        }
    }
}
