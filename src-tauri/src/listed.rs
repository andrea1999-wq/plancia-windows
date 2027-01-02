//! A source of files that isn't a server of ours: somebody else has made the list, and hands over the content of each
//! file when it is asked for. It is copied from as from a server, and nothing can be changed in it.
use crate::{
    files::{Dst, Entry, Remote, Src, Stuck, base, exists, join, missing, up},
    tr,
    transfer::Item,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

type E<T> = Result<T, String>;

/// A file or folder, with its path below the place where it was chosen. Folders come before what is in them.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Line {
    pub path: String,
    pub dir: bool,
    pub size: u64,
    pub mtime: i64,
    pub mode: u32,
}
#[async_trait]
pub trait Supplier: Send + Sync {
    /// Writes all of the n-th one, or says why not. Less than all of it is never a success.
    async fn hand(&self, n: usize, to: Dst<'_>) -> E<()>;
    async fn there(&self) -> bool;
}
pub struct Listed {
    all: HashMap<String, (usize, Entry)>,
    inside: HashMap<String, Vec<Entry>>,
    from: Box<dyn Supplier>,
}
impl Listed {
    /// The list comes from outside: what wouldn't be a name in its folder, or is there twice, is left out and told.
    pub fn new(lines: &[Line], from: impl Supplier + 'static) -> (Self, Vec<Item>, Vec<(String, String)>) {
        let mut me = Self { all: HashMap::new(), inside: HashMap::new(), from: Box::new(from) };
        let (mut tops, mut bad) = (vec![], vec![]);
        me.all.insert("/".into(), (usize::MAX, Entry { dir: true, ..Entry::default() }));
        for (n, l) in lines.iter().enumerate() {
            let (path, name) = (format!("/{}", l.path), base(&l.path));
            let odd = l.path.split('/').any(|p| matches!(p, "" | "." | "..")) || l.path.contains('\0');
            let home = me.all.get(up(&path)).is_some_and(|d| d.1.dir);
            if odd || !home || me.all.contains_key(&path) {
                let why = if odd || !home { tr!("Non è un nome valido") } else { exists() };
                bad.push((path, why));
                continue;
            }
            let Line { dir, size, mtime, mode, .. } = *l;
            let e = Entry { name: name.into(), dir, size, mtime, mode: mode & 0o777, ..Entry::default() };
            if up(&path) == "/" {
                tops.push(Item { path: path.clone(), dir })
            }
            me.inside.entry(up(&path).into()).or_default().push(e.clone());
            me.all.insert(path, (n, e));
        }
        (me, tops, bad)
    }
    fn find(&self, f: &str) -> Option<&(usize, Entry)> {
        self.all.get(if f == "/" { f } else { f.trim_end_matches('/') })
    }
}
fn no<T>() -> E<T> {
    Err(tr!("Da qui si può solo copiare"))
}
#[async_trait]
impl Remote for Listed {
    async fn home(&self) -> E<String> {
        if self.from.there().await { Ok("/".into()) } else { Err(tr!("Connessione interrotta")) }
    }
    async fn list(&self, dir: &str) -> E<Vec<Entry>> {
        match self.find(dir) {
            Some((_, e)) if e.dir => {
                Ok(self.inside.get(&join("/", dir.trim_matches('/')).replace("//", "/")).cloned().unwrap_or_default())
            }
            _ => Err(missing()),
        }
    }
    async fn stat(&self, f: &str) -> E<Option<Entry>> {
        Ok(self.find(f).map(|x| x.1.clone()))
    }
    async fn get(&self, f: &str, _: Option<&Entry>, to: Dst<'_>) -> E<()> {
        match self.find(f) {
            Some((n, e)) if !e.dir => self.from.hand(*n, to).await,
            _ => Err(missing()),
        }
    }
    async fn put(&self, _: &str, _: Src<'_>, _: u64, _: bool, _: Option<u32>) -> E<()> {
        no()
    }
    async fn mkdir(&self, _: &str) -> E<()> {
        no()
    }
    async fn rename(&self, _: &str, _: &str) -> Result<(), Stuck> {
        Ok(no()?)
    }
    async fn remove(&self, _: &str, _: bool) -> E<()> {
        no()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    pub fn line(path: &str, size: u64) -> Line {
        Line { path: path.trim_end_matches('/').into(), dir: path.ends_with('/'), size, mtime: 1000, mode: 0o640 }
    }
    struct Numbers;
    #[async_trait]
    impl Supplier for Numbers {
        async fn hand(&self, n: usize, to: Dst<'_>) -> E<()> {
            to.write_all(n.to_string().as_bytes()).await.map_err(|e| e.to_string())
        }
        async fn there(&self) -> bool {
            true
        }
    }
    #[tokio::test]
    async fn only_names_that_are_names() {
        let l = [
            "a/", "a/uno", "a/b/", "a/b/due", "tre", "tre", "../fuori", "/radice", "a//x", "niente/x", "tre/x",
            "a/./x", "",
        ];
        let (r, tops, bad) = Listed::new(&l.map(|p| line(p, 1)), Numbers);
        assert_eq!(tops.iter().map(|i| (&*i.path, i.dir)).collect::<Vec<_>>(), [("/a", true), ("/tre", false)]);
        assert_eq!(bad.len(), 8, "{bad:?}");
        let names = async |d: &str| r.list(d).await.unwrap().into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(
            (names("/").await, names("/a").await, names("/a/b/").await),
            (vec!["a".to_string(), "tre".into()], vec!["uno".to_string(), "b".into()], vec!["due".to_string()])
        );
        let mut got = vec![];
        r.get("/a/b/due", None, &mut got).await.unwrap();
        assert_eq!(got, b"3");
        assert!(r.get("/a", None, &mut got).await.is_err() && r.list("/tre").await.is_err());
        assert!(r.remove("/tre", false).await.is_err() && r.stat("/tre").await.unwrap().is_some())
    }
}
