//! Where Plancia keeps its files on this PC. Every name is written here and nowhere else.
//! `program` is the folder of this user's Plancia, `vault` that of the vault that is open: for the first vault they are
//! the same, the others are inside `archivi`.
use std::path::{Path, PathBuf};

/// Plancia's identifier, the same as in `tauri.conf.json`: the system's folder is named after it.
const ID: &str = "it.plancia.app";

#[derive(Clone, Debug)]
pub struct Places {
    program: PathBuf,
    vault: PathBuf,
    id: String,
}
impl Places {
    pub fn new(dir: PathBuf) -> Self {
        Self { program: dir.clone(), vault: dir, id: String::new() }
    }
    /// This user's folder. None = the system doesn't say where settings go.
    pub fn of_user() -> Option<Self> {
        crate::app::test("PLANCIA_DATA")
            .map(PathBuf::from)
            .or_else(|| dirs::config_dir().map(|d| d.join(ID)))
            .map(Self::new)
    }
    /// The same user's folder with another vault. Empty = the first one. The id must be one of `vaults`.
    pub fn beside(&self, id: &str) -> Self {
        let vault = if id.is_empty() { self.program.clone() } else { self.others().join(id) };
        Self { program: self.program.clone(), vault, id: id.into() }
    }
    /// Which vault this is. Empty = the first one.
    pub fn id(&self) -> &str {
        &self.id
    }
    /// The program's identifier. Each vault has its own: that is how the system knows one Plancia per vault.
    pub fn identifier(&self) -> String {
        if self.id.is_empty() { ID.into() } else { format!("{ID}.v{}", self.id) }
    }
    pub fn create(&self) -> std::io::Result<()> {
        for d in [&self.program, &self.vault] {
            std::fs::create_dir_all(d)?;
            // The names of servers and files are nobody else's business. On Windows the folder is the user's already.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
            }
        }
        Ok(())
    }

    // ---------- the program ----------
    pub fn program_dir(&self) -> &Path {
        &self.program
    }
    /// The vaults after the first.
    pub fn others(&self) -> PathBuf {
        self.program.join("archivi")
    }
    /// Names of the vaults and the settings they have in common.
    pub fn registry(&self) -> PathBuf {
        self.program.join(REGISTRY)
    }
    pub fn registry_lock(&self) -> PathBuf {
        self.program.join("archivi.lock")
    }

    /// Whoever chooses a file on a drive takes this one: looking at a drive can take long.
    pub fn claim_lock(&self) -> PathBuf {
        self.program.join("archivi-drive.lock")
    }
    /// What the window of a further vault remembers. The first one's is where the system puts it. Next to it, so that
    /// whoever uninstalls Plancia with its data removes this too.
    pub fn webview(&self) -> Option<PathBuf> {
        let d = dirs::data_local_dir().filter(|_| !self.id.is_empty())?;
        Some(d.join(ID).join("archivi").join(&self.id))
    }

    // ---------- the vault ----------
    /// The folder given to the engine, which puts the vault and its daily copies in it.
    pub fn vault_dir(&self) -> &Path {
        &self.vault
    }
    /// The name is the engine's: see `Store::new`.
    pub fn vault_file(&self) -> PathBuf {
        self.vault.join(VAULT)
    }
    /// The copy made before an update. The engine knows this name too: it follows a change of password.
    pub fn before_update(&self) -> PathBuf {
        self.vault.join("archivio.prima-dell-aggiornamento.plancia")
    }
    pub fn before_update_tmp(&self) -> PathBuf {
        self.vault.join("archivio.prima-dell-aggiornamento.tmp")
    }
    /// The daily copies. The name is the engine's too.
    pub fn backups(&self) -> PathBuf {
        self.vault.join("backup")
    }
    /// Locked as long as an OpenVPN of this vault is on.
    pub fn openvpn_on(&self) -> PathBuf {
        self.vault.join("openvpn-accesa")
    }
    /// Locked by the Plancia that has this vault open.
    pub fn in_use(&self) -> PathBuf {
        self.vault.join("in-uso")
    }
    /// Where the Plancia of this vault downloads a new version.
    pub fn updates(&self) -> PathBuf {
        self.vault.join("aggiornamenti")
    }
    /// The version expected after the restart.
    pub fn expected_update(&self) -> PathBuf {
        self.vault.join("aggiornamento-atteso")
    }
    /// What is under way with the files. The name is the one in `pending`.
    #[cfg(test)]
    pub fn pending(&self) -> PathBuf {
        self.vault.join(crate::pending::LIST)
    }
    pub fn settings(&self) -> PathBuf {
        self.vault.join("impostazioni.json")
    }
    pub fn hello(&self) -> PathBuf {
        self.vault.join("sblocco-hello.json")
    }
    pub fn audit(&self) -> PathBuf {
        self.vault.join("registro-ai.jsonl")
    }
    /// What the seal of the assistants' log calls this PC.
    pub fn pc_id(&self) -> PathBuf {
        self.vault.join("pc-id")
    }
    pub fn log(&self) -> PathBuf {
        self.vault.join("log.txt")
    }
    /// Port and token for the programs outside Plancia.
    pub fn mcp(&self) -> PathBuf {
        self.vault.join("mcp.json")
    }
    pub fn claude_mcp(&self) -> PathBuf {
        self.vault.join("claude-mcp.json")
    }
    /// Where the assistants work, unless the settings say otherwise.
    pub fn ai_work(&self) -> PathBuf {
        self.vault.join("lavoro-ai")
    }
    /// The browser profile of a web session.
    pub fn browser(&self, session: &str) -> PathBuf {
        self.vault.join("browser").join(session)
    }
    /// This device's identity in a Headscale network.
    pub fn headscale(&self, vpn: &str) -> PathBuf {
        let id: String = vpn.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        self.vault.join(format!("headscale-{id}"))
    }

    // ---------- files that live as long as a connection: `vpn::clean` removes the forgotten ones ----------
    pub fn vpn_conf(&self, mark: &str) -> PathBuf {
        self.vault.join(format!("vpn-{mark}.conf"))
    }
    pub fn vpn_pid(&self, pid: u32) -> PathBuf {
        self.vault.join(format!("vpn-{pid}.pid"))
    }
    pub fn x11_auth(&self, mark: &str) -> PathBuf {
        self.vault.join(format!("x11-{mark}"))
    }
}
/// The vault's name, in this folder and on the drives.
pub const VAULT: &str = "archivio.plancia";
/// The list of the vaults.
pub const REGISTRY: &str = "archivi.json";

#[cfg(test)]
mod tests {
    use super::*;
    /// Whoever updates must find everything where it was: these names never change.
    #[test]
    fn names_stay() {
        let p = Places::new("d".into());
        for (is, was) in [
            (p.updates(), "aggiornamenti"),
            (p.expected_update(), "aggiornamento-atteso"),
            (p.vault_file(), "archivio.plancia"),
            (p.before_update(), "archivio.prima-dell-aggiornamento.plancia"),
            (p.before_update_tmp(), "archivio.prima-dell-aggiornamento.tmp"),
            (p.settings(), "impostazioni.json"),
            (p.pending(), "in-corso.json"),
            (p.beside("0a").pending(), "archivi/0a/in-corso.json"),
            (p.hello(), "sblocco-hello.json"),
            (p.audit(), "registro-ai.jsonl"),
            (p.pc_id(), "pc-id"),
            (p.log(), "log.txt"),
            (p.mcp(), "mcp.json"),
            (p.claude_mcp(), "claude-mcp.json"),
            (p.ai_work(), "lavoro-ai"),
            (p.browser("a"), "browser/a"),
            (p.headscale("a-1/../b"), "headscale-a-1b"),
            (p.vpn_conf("0a"), "vpn-0a.conf"),
            (p.vpn_pid(7), "vpn-7.pid"),
            (p.x11_auth("0a"), "x11-0a"),
            (p.backups(), "backup"),
            (p.registry(), "archivi.json"),
            (p.beside("0a").vault_file(), "archivi/0a/archivio.plancia"),
            (p.beside("0a").registry(), "archivi.json"),
            (p.beside("0a").beside("").settings(), "impostazioni.json"),
        ] {
            assert_eq!(is, Path::new("d").join(was))
        }
    }
    #[test]
    fn same_identifier() {
        let c: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let p = Places::new("d".into());
        assert_eq!(c["identifier"], p.identifier());
        assert_ne!(p.beside("0a").identifier(), p.identifier())
    }
    #[test]
    fn same_vault_as_the_engine() {
        let d = std::env::temp_dir().join(format!("plancia-posti-{}", uuid::Uuid::new_v4()));
        let p = Places::new(d.clone());
        p.create().unwrap();
        crate::store::Store::new(p.vault_dir()).unwrap().create("cavallo blu tranquillo").unwrap();
        assert!(p.vault_file().is_file() && p.backups().is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let q = p.beside("0a");
            q.create().unwrap();
            for d in [q.program_dir(), q.vault_dir()] {
                assert_eq!(std::fs::metadata(d).unwrap().permissions().mode() & 0o777, 0o700)
            }
        }
        std::fs::remove_dir_all(d).unwrap()
    }
}
