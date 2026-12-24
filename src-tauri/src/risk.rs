//! Quanto è rischioso un comando e quali segreti nascondere. Le regole stanno in src/shared/risk.ts: qui si leggono e basta.
use fancy_regex::Regex;
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Rules { danger: Vec<String>, read: String, writes: String, secrets: Vec<(String, String)>, #[cfg(test)] esempi: Vec<(String, String, bool, String)> }
struct Compiled { danger: Vec<Regex>, read: Regex, writes: Regex, secrets: Vec<(Regex, String)> }
fn rules() -> Rules { serde_json::from_str(include_str!("../gen/rischi.json")).expect("regole") }
static R: LazyLock<Compiled> = LazyLock::new(|| { let c = |s: &str| Regex::new(s).expect("regola"); let r = rules(); Compiled { danger: r.danger.iter().map(|x| c(x)).collect(), read: c(&r.read), writes: c(&r.writes), secrets: r.secrets.into_iter().map(|(x, to)| (c(&x), to.replace("$1", "${1}"))).collect() } });
static QUIET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d?>\s*/dev/null|\d>&\d|&>\s*/dev/null").unwrap());
static SUDO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^sudo\s+(-n\s+)?").unwrap());
/// Un errore di calcolo vale sempre come il caso più rischioso.
fn hit(r: &Regex, t: &str, doubt: bool) -> bool { r.is_match(t).unwrap_or(doubt) }

/// Classificazione prudente: aiuta chi approva, non sostituisce la lettura del comando.
pub fn classify(command: &str) -> &'static str {
    // Le regole ragionano in ASCII: una lettera accentata non deve poter nascondere un comando.
    let c: String = command.trim().chars().map(|c| if c.is_ascii() { c } else if c.is_whitespace() { ' ' } else { '\u{1}' }).collect();
    if R.danger.iter().any(|r| hit(r, &c, true)) { return "pericoloso" } if c.contains("$(") || c.contains('`') || c.contains("<(") { return "modifica" }
    let q = QUIET.replace_all(&c, ""); if q.contains('>') { return "modifica" }
    let mut parts = q.split(['|', '&', ';', '\n']).map(str::trim).map(|p| SUDO.replace(p, "").into_owned()).filter(|p| !p.is_empty()).peekable();
    if parts.peek().is_some() && parts.all(|p| hit(&R.read, &p, false) && !hit(&R.writes, &p, true)) { "lettura" } else { "modifica" }
}
/// Caratteri che potrebbero nascondere a chi approva quello che parte davvero.
pub fn hidden(t: &str) -> bool { t.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\n') || matches!(c as u32, 0xad | 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x2069 | 0xfeff)) }
/// Il terminale interattivo sostituisce !x (e ^a^b a inizio riga) con pezzi della cronologia: partirebbe altro rispetto a quello che si legge.
pub fn recalls(t: &str) -> bool {
    let (c, mut quote, mut first): (Vec<char>, bool, bool) = (t.chars().collect(), false, true); let mut i = 0; let mut double = false;
    while i < c.len() {
        match c[i] {
            '\n' => { first = true; i += 1; continue } '^' if first && !quote => return true, '\'' if !double => quote = !quote, '"' if !quote => double = !double, '\\' if !quote => i += 1,
            '!' if !quote && !(i > 0 && matches!(c[i - 1], '$' | '[' | '{')) && c.get(i + 1).is_some_and(|n| !n.is_whitespace() && !matches!(n, '=' | '(' | '"')) => return true, _ => {}
        }
        first = false; i += 1
    } false
}
/// Toglie i segreti più riconoscibili prima di dare il testo all'AI. Non può trovarli tutti.
pub fn redact(t: &str) -> String { R.secrets.iter().fold(t.to_string(), |t, (r, to)| r.try_replacen(&t, 0, to.as_str()).map_or_else(|_| "[testo non controllabile]".into(), |x| x.into_owned())) }

#[cfg(test)]
mod tests { use super::*;
    #[test] fn cronologia() { for c in ["echo ciao!rm", "!!", "ls; !cur", "echo \"a !x\"", "^ls^rm", "ls\n^a^b"] { assert!(recalls(c), "{c}") } for c in ["[ ! -f x ]", "a != b", "echo 'x!y'", "echo \"ciao!\"", "echo ok!", "wait $!; ls", "ls [!a]*", "echo a\\!b", "grep ^a x", "find . ! -name x"] { assert!(!recalls(c), "{c}") } }
    #[test] fn come_la_versione_electron() { let l = rules().esempi; assert!(l.len() > 100); for (c, risk, h, red) in l { assert_eq!((classify(&c), hidden(&c), redact(&c)), (&*risk, h, red), "{c:?}") } }
}
