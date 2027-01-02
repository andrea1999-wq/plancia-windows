//! Moving on the same server. Normally the server only changes a name. On another disk the content has to be copied, and
//! there the order counts: the originals go only when the copy is complete, compared, and on the server's disk.
use crate::{
    clash::{Clash, Names, Side, Want, other_kind},
    files::{
        Entry, Home, Look, Remote, Stuck, base, changed, descend, exists, join, link, move_to, partial, sweep, up,
    },
    pending::{Books, Op, Place, Sealed, Step, barrier, disks, marker, shown, some},
    tr,
    transfer::{
        Item, Job, Node, Outcome, Question, Target, Tree, WEIGHING, chosen, copy, copy_into, inside, into_itself,
        mounted, needs_bucket, pipe, trim, unreadable, walk, weigh,
    },
};
use std::{
    collections::{BTreeMap, HashMap, hash_map::Entry::Vacant},
    sync::Arc,
    time::Instant,
};

type E<T> = Result<T, String>;

/// What became of one item.
enum Moved {
    Done,
    /// The same, but its content had to be copied to another disk.
    Carried,
    /// It stayed where it was.
    Not(String),
    /// The copy is complete, but these originals are still there.
    Left(Vec<(String, String)>),
    /// This server can't promise that the copy is on its disk: better a copy too many.
    Copy,
    /// The server has gone, or it isn't known what has happened: nothing more is touched.
    Broken(String),
}

/// Moves items into another folder of the same server. `ask`: also if nothing is replaced (dragging slips easily, and
/// on a server there is no undo). `left` starts with all the paths and loses those that are no longer to be moved:
/// however it ends, it says what is still where it was.
pub async fn relocate(
    job: &Job<'_>,
    books: &Books<'_>,
    r: &Arc<dyn Remote>,
    items: &[Item],
    dir: &str,
    ask: bool,
    left: &mut Vec<String>,
) -> E<Option<Outcome>> {
    let dir = trim(dir);
    needs_bucket(&**r, dir)?;
    let mut out = Outcome::default();
    let tops = chosen(job, &**r, items, &mut out.skipped).await?;
    // Links must show as links here: nothing is moved in place of one.
    let there = descend(&**r, dir).await?;
    let trades = r.trades().await;
    let mut todo: Vec<(Node<String>, Option<Entry>)> = vec![];
    // What is there already, first the folders and then the files.
    let mut taken: [Vec<(Node<String>, Entry, Option<String>)>; 2] = [vec![], vec![]];
    let mut names = Names::default();
    names.take(dir, there.iter().map(|e| &*e.name).chain(tops.iter().map(|n| &*n.rel)));
    for n in tops {
        if up(&n.from) == dir {
            out.named(&n.rel);
            continue;
        }
        let old = there.iter().find(|e| e.name == n.rel);
        let why = match old {
            _ if n.e.dir && !n.e.link && inside(dir, &n.from) => Some(into_itself()),
            _ if n.e.dir && r.whole() => {
                Some(tr!("S3 non sa rinominare le cartelle: creane una nuova e sposta i file"))
            }
            // Two chosen things with the same name, from two folders.
            None if todo.iter().any(|t| t.0.rel == n.rel) => Some(exists()),
            None => None,
            // A link in place of the file it leads to would only lead to itself, and the content would be gone.
            Some(o) if o.link || n.e.link => Some(link()),
            Some(o) if o.special || n.e.special => Some(exists()),
            Some(o) => {
                let no = if o.dir != n.e.dir {
                    Some(other_kind(n.e.dir))
                } else if o.dir {
                    None
                // After a move this would be the only one: without a server that replaces it in one step there would be a
                // moment in which neither of the two has its name.
                } else if !trades {
                    Some(tr!(
                        "Questo server non sa sostituirlo in un passo solo: per quello copialo invece di spostarlo"
                    ))
                } else {
                    let disk = (r.disk(up(&n.from)).await, r.disk(dir).await);
                    matches!(disk, (Some(a), Some(b)) if a != b)
                        .then(|| tr!("È su un altro disco: per sostituirlo copialo invece di spostarlo"))
                };
                taken[usize::from(!n.e.dir)].push((n, o.clone(), no));
                continue;
            }
        };
        match why {
            Some(w) => out.skipped.push((n.from, w)),
            None => todo.push((n, None)),
        }
    }
    let (asked, mut merge, until) = (taken.iter().any(|l| !l.is_empty()), vec![], Instant::now() + WEIGHING);
    for l in taken {
        let mut clash = vec![];
        for (n, o, no) in &l {
            let sides = if n.e.dir && o.dir {
                let at = join(dir, &o.name);
                [weigh(&**r, job, &n.from, &n.e, until).await, weigh(&**r, job, &at, o, until).await]
            } else {
                [Side::of(&n.e), Side::of(o)]
            };
            clash.push(Clash::new(o.name.clone(), n.e.dir, sides, names.next(dir, &n.rel, n.e.dir), no.clone()))
        }
        let Some(wants) = job.choose(dir, &clash).await? else { return Ok(None) };
        for (((mut n, o, _), c), want) in l.into_iter().zip(clash).zip(wants) {
            match want {
                Want::Skip => out.left += 1,
                Want::Both => {
                    n.rel = c.next;
                    todo.push((n, None))
                }
                Want::Replace if n.e.dir => merge.push(Item { path: n.from, dir: true }),
                Want::Replace => todo.push((n, Some(o))),
            }
        }
    }
    // Two folders become one only by copying, and the originals stay. That comes first: it asks about the files in them, and
    // until then nothing has happened.
    if !merge.is_empty() {
        match copy_into(job, books, r, &merge, r, dir, true).await? {
            None => return Ok(None),
            Some(copied) => {
                left.retain(|p| !merge.iter().any(|i| i.path == trim(p)));
                out.add(copied);
                out.note(tr!("Le cartelle unite sono state copiate: gli originali sono ancora al loro posto"))
            }
        }
    }
    if todo.is_empty() {
        return Ok(Some(out));
    }
    // While the question is open somebody may put a link in place of a folder: then other files have these names. And after
    // a restart of the server the disk of the originals may not be there yet.
    let mut homes = HashMap::new();
    for (n, _) in &todo {
        if let Vacant(v) = homes.entry(up(&n.from).to_string()) {
            let home = (Home::of(&**r, v.key()).await, r.disk(v.key()).await);
            v.insert(home);
        }
    }
    // Whoever has just said what is to become of the names doesn't have to say once more that he wants to move them.
    if ask && !asked {
        match job.front.either(question(&todo, dir), tr!("Copia")).await? {
            None => return Ok(None),
            Some(false) => {}
            Some(true) => {
                let done = copy(job, books, r, items, r, dir).await?;
                return Ok(done.map(|o| Outcome { copied: true, ..o }));
            }
        }
    }
    // The entries are prepared now, one per item, and written only if they are needed. Later Plancia may be locked.
    let folders = vec![dir.to_string()];
    let place = Place { disks: disks(&**r, &folders).await, folders, ..Place::default() };
    let mut plan = vec![];
    for (n, old) in todo {
        let to = join(dir, &n.rel);
        let (pair, origin) = (Some((n.from.clone(), to.clone())), homes[up(&n.from)].1);
        plan.push((books.seal(&**r, Place { pair, origin, ..place.clone() }).await?, n, to, old))
    }
    let of = plan.len();
    let mut carried = false;
    let mut to_copy = vec![];
    for (sealed, n, to, old) in plan {
        // Some servers copy to another disk by themselves, remove the original, and wait for no disk.
        let apart = matches!((homes[up(&n.from)].1, place.disks[0]), (Some(a), Some(b)) if a != b);
        let done = match job.check() {
            Ok(()) if let Err(e) = homes[up(&n.from)].0.check(&**r, up(&n.from)).await => failed(&**r, e.into()).await,
            Ok(()) if let Some(old) = &old => take_place(books, &**r, sealed, &n, &to, old, apart).await,
            Ok(()) => shift(job, books, &**r, sealed, &n, &to, apart).await,
            Err(e) => Moved::Broken(e),
        };
        let mut moved = |out: &mut Outcome| {
            left.retain(|p| trim(p) != n.from);
            out.done += 1;
            out.named(&n.rel)
        };
        match done {
            Moved::Done => moved(&mut out),
            Moved::Carried => {
                moved(&mut out);
                carried = true
            }
            Moved::Left(rest) => {
                moved(&mut out);
                out.skipped.extend(rest);
                out.note(tr!("{0} è stato copiato per intero, ma alcuni originali sono rimasti", n.rel))
            }
            Moved::Copy => to_copy.push(Item { path: n.from, dir: n.e.dir }),
            Moved::Not(why) => out.skipped.push((n.from, why)),
            Moved::Broken(why) => return out.stopped(job, why, of),
        }
    }
    if carried {
        out.hint =
            Some(tr!("Spostato su un altro disco. Attributi estesi, ACL e collegamenti fisici non passano via SFTP"))
    }
    if to_copy.is_empty() {
        return Ok(Some(out));
    }
    match copy(job, books, r, &to_copy, r, dir).await {
        Ok(Some(copied)) => {
            left.retain(|p| !to_copy.iter().any(|i| i.path == trim(p)));
            out.add(copied);
            out.note(tr!(
                "È un altro disco, e questo server non conferma la scrittura: ho copiato e lasciato gli originali al loro posto"
            ));
            Ok(Some(out))
        }
        Ok(None) => out.stopped(job, crate::transfer::stopped(), of),
        Err(e) => out.stopped(job, e, of),
    }
}
fn question(todo: &[(Node<String>, Option<Entry>)], dir: &str) -> Question {
    let title = if let [(n, _)] = todo {
        tr!("Spostare {0} in {1}?", shown(&n.rel), shown(dir))
    } else {
        tr!("Spostare {0} elementi in {1}?", todo.len(), shown(dir))
    };
    let names: Vec<_> = todo.iter().map(|t| t.0.rel.clone()).collect();
    // One name is already in the title.
    let text = if names.len() == 1 { String::new() } else { some(&names, 15) };
    Question { title, text, ok: tr!("Sposta"), danger: false }
}

/// After an error: is it only about this item?
async fn failed(r: &dyn Remote, e: Stuck) -> Moved {
    match e {
        Stuck::Refused { why, .. } if r.alive().await => Moved::Not(why),
        e => Moved::Broken(e.into()),
    }
}

/// To a free name.
async fn shift(
    job: &Job<'_>,
    books: &Books<'_>,
    r: &dyn Remote,
    s: Sealed,
    n: &Node<String>,
    to: &str,
    apart: bool,
) -> Moved {
    // Some servers replace without a word, and since the list somebody may have put something there.
    match r.finds(to).await {
        Ok(false) => {}
        Ok(true) => return Moved::Not(exists()),
        Err(e) => return failed(r, e.into()).await,
    }
    if r.whole() {
        // Here a new name means a copy, which can take minutes, and then a removal: stopped in between there are two.
        let op = match books.pending.open(r, Step::Copy, s) {
            Ok(op) => op,
            Err(e) => return Moved::Not(e),
        };
        let done = r.rename(&n.from, to).await;
        if matches!(done, Err(Stuck::Unknown(_))) {
            op.leave()
        }
        op.close(r, &[]).await;
        return match done {
            Ok(()) => Moved::Done,
            Err(e) => failed(r, e).await,
        };
    }
    if apart {
        return carry(job, books, r, s, n, to).await;
    }
    match move_to(r, &n.from, to).await {
        Ok(()) => Moved::Done,
        Err(Stuck::Refused { why, disk: true }) => {
            // The same answer comes for a name that is taken and for a disk that is full.
            match (r.lstat(to).await, r.lstat(&n.from).await) {
                (Ok(None), Ok(Some(_))) => carry(job, books, r, s, n, to).await,
                (Ok(_), Ok(_)) => Moved::Not(why),
                _ => Moved::Broken(why),
            }
        }
        Err(e) => failed(r, e).await,
    }
}

/// In place of a file that is there, on a server that does it in one step.
async fn take_place(
    books: &Books<'_>,
    r: &dyn Remote,
    s: Sealed,
    n: &Node<String>,
    to: &str,
    old: &Entry,
    apart: bool,
) -> Moved {
    let other = |why: &str| {
        tr!(
            "Il server non lo sostituisce, forse perché è su un altro disco ({0}). Elimina prima quello che c'è, o copia",
            why
        )
    };
    if apart {
        return Moved::Not(other("statvfs"));
    }
    let op = match books.pending.open(r, Step::Copy, s) {
        Ok(op) => op,
        Err(e) => return Moved::Not(e),
    };
    let done = async {
        if same_folder(r, &op, up(&n.from), up(to)).await? {
            return Ok(false);
        }
        one_disk(r, &op, up(&n.from), up(to)).await?;
        // The question may have been open for hours, and the other items took their time.
        if r.glance(to).await?.is_some_and(|now| now.link || !old.still(&now)) {
            return Err(changed().into());
        }
        r.replace(&n.from, to).await
    }
    .await;
    let done = match done {
        Err(Stuck::Refused { why, disk: true }) => Err(other(&why).into()),
        r => r,
    };
    if matches!(done, Err(Stuck::Unknown(_))) {
        op.leave()
    }
    op.close(r, &[up(to)]).await;
    match done {
        Ok(true) => Moved::Done,
        Ok(false) => Moved::Not(tr!("È lo stesso file, raggiunto da un'altra cartella: non c'è niente da spostare")),
        Err(e) => failed(r, e).await,
    }
}
/// Two paths can lead to the same folder (a link on the way, a folder mounted twice). Replacing a file with itself and
/// then removing the original would remove the only one. The paths don't show it, but a new file does: it is in both.
async fn same_folder(r: &dyn Remote, op: &Op, a: &str, b: &str) -> Result<bool, Stuck> {
    let marker = marker(op.id())?;
    let there = join(b, &marker);
    let made = r.put(&there, &mut &b""[..], 0, true, None).await;
    let seen = match &made {
        Ok(()) => r.lstat(&join(a, &marker)).await.map(|e| e.is_some()),
        Err(e) => Err(e.clone()),
    };
    if !sweep(r, &there).await {
        op.leave()
    }
    seen.map_err(|e| tr!("Non riesco a controllare se è lo stesso file, quindi non lo sostituisco: {0}", e).into())
}

/// To another disk Windows copies a file when it is asked to rename it in place of one that is there, and removes the
/// original without waiting for the disk. Its number for every disk is the same. But there a free name is a second one for
/// the same file, and that only the same disk can give.
async fn one_disk(r: &dyn Remote, op: &Op, a: &str, b: &str) -> Result<(), Stuck> {
    if !r.windows(b).await? {
        return Ok(());
    }
    let marker = marker(op.id())?;
    let (here, there) = (join(a, &marker), join(b, &marker));
    let done = match r.put(&there, &mut &b""[..], 0, true, None).await {
        Ok(()) => r.rename(&there, &here).await,
        Err(e) => Err(e.into()),
    };
    for f in [&there, &here] {
        if !sweep(r, f).await {
            op.leave()
        }
    }
    done
}

/// What must be the same in the copy and, before removing them, still in the originals.
#[derive(PartialEq, Debug)]
struct Mark {
    dir: bool,
    size: u64,
    mtime: i64,
    look: Option<(u32, u32, u32)>,
}
/// By path below the top. `copy`: times don't count, some disks round them. `look`: whose it is and who may do what.
fn marks(t: &Tree<String>, top: &str, copy: bool, look: bool) -> BTreeMap<String, Mark> {
    let one = |n: &Node<String>| {
        let dir = n.e.dir && !n.e.link;
        let mark = Mark {
            dir,
            size: if dir { 0 } else { n.e.size },
            mtime: if copy { 0 } else { n.e.mtime },
            look: n.e.ids.filter(|_| look).map(|(u, g)| (u, g, n.e.mode)),
        };
        (n.from[top.len()..].to_string(), mark)
    };
    t.folders.iter().chain(&t.leaves).map(one).collect()
}
async fn tree_of(job: &Job<'_>, r: &dyn Remote, path: &str) -> E<Tree<String>> {
    let e = r.lstat(path).await?.ok_or_else(crate::files::missing)?;
    walk(r, job, vec![Node { from: path.into(), rel: base(path).into(), e }]).await
}

/// To another disk. Until `Step::Delete` is written down, whatever happens leaves the originals as they are, and the
/// copy goes away; from there on the copy is the one that counts, and nothing of it is removed any more.
async fn carry(job: &Job<'_>, books: &Books<'_>, r: &dyn Remote, s: Sealed, n: &Node<String>, to: &str) -> Moved {
    let home = Home::of(r, up(&n.from)).await;
    let tree = match tree_of(job, r, &n.from).await {
        Ok(t) => t,
        Err(e) => return failed(r, e.into()).await,
    };
    if let Some(why) = refuse(r, &tree).await {
        return Moved::Not(why);
    }
    if !r.settles().await {
        return Moved::Copy;
    }
    let op = match books.pending.open(r, Step::Copy, s) {
        Ok(op) => op,
        Err(e) => return Moved::Not(e),
    };
    let tree = match quiet(job, r, &op, tree, &n.from, up(to)).await {
        Ok(t) => t,
        Err(e) => {
            op.close(r, &[up(to)]).await;
            return failed(r, e.into()).await;
        }
    };
    let draft = partial(to, op.id());
    let (mut placed, mut marked) = (false, false);
    let ready = async {
        build(job, r, &tree, &n.from, &draft).await?;
        // Two names that differ only in case, or a disk that knows no owners: it shows only now.
        // What Windows says of permissions comes from the folder a file is in.
        let look = !r.windows(up(to)).await?;
        if marks(&tree_of(job, r, &draft).await?, &draft, true, look) != marks(&tree, &n.from, true, look) {
            return Err(tr!(
                "La copia non è uguale all'originale (nomi, dimensioni, proprietario o permessi): annullata"
            )
            .into());
        }
        if marks(&tree_of(job, r, &n.from).await?, &n.from, false, true) != marks(&tree, &n.from, false, true) {
            return Err(tr!("L'originale è cambiato durante la copia: riprova").into());
        }
        job.check()?;
        if r.lstat(to).await?.is_some() {
            return Err(exists().into());
        }
        move_to(r, &draft, to).await?;
        placed = true;
        marked = barrier(r, up(to), op.id()).await?;
        Ok::<_, Stuck>(())
    }
    .await;
    if let Err(e) = ready {
        // Back to the temporary name: from there it can go without anybody taking it for the real one.
        let back = match (&e, placed) {
            (Stuck::Unknown(_), _) => false,
            (_, true) => r.rename(to, &draft).await.is_ok(),
            _ => true,
        };
        if !back || !sweep(r, &draft).await {
            op.leave()
        }
        // What was in it had been asked onto the server's disk, its removal hadn't.
        op.close(r, &[up(to)]).await;
        return failed(r, e).await;
    }
    if let Err(e) = op.step(Step::Delete, 0) {
        // It isn't certain which of the two steps is on the disk: both the copy and the originals stay.
        op.leave();
        return Moved::Left(vec![(n.from.clone(), e)]);
    }
    let rest = remove(r, &tree, &home).await;
    // Otherwise a power cut on the server could bring the originals back when nobody expects them any more. If the
    // server has gone the next opening of the session looks at what is there.
    let dirs = [up(&n.from), up(to)];
    op.close(r, if marked { &dirs } else { &dirs[..1] }).await;
    if rest.is_empty() { Moved::Carried } else { Moved::Left(rest) }
}
/// Times have only seconds: what is written again in the second of the last change looks the same afterwards. So the list
/// counts only when that second is over there, on the server's clock.
async fn quiet(
    job: &Job<'_>,
    r: &dyn Remote,
    op: &Op,
    mut tree: Tree<String>,
    top: &str,
    dir: &str,
) -> E<Tree<String>> {
    for _ in 0..5 {
        // What time is it there? A new file tells.
        let clock = join(dir, &marker(op.id())?);
        let seen = async {
            r.put(&clock, &mut &b""[..], 0, true, Some(0o600)).await?;
            r.lstat(&clock).await
        }
        .await;
        if !sweep(r, &clock).await {
            op.leave()
        }
        let now = seen?.map_or(0, |e| e.mtime);
        // A time in the future was set by somebody, and says nothing about when it was written.
        if tree.folders.iter().chain(&tree.leaves).all(|n| n.e.mtime < now || n.e.mtime > now + 1) {
            return Ok(tree);
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        job.check()?;
        tree = tree_of(job, r, top).await?
    }
    Err(tr!("L'originale è cambiato durante la copia: riprova"))
}
/// What can't be carried over exactly isn't carried over at all.
async fn refuse(r: &dyn Remote, tree: &Tree<String>) -> Option<String> {
    if let Some((path, why)) = tree.failed.first() {
        return Some(tr!("Non riesco a leggere {0}: {1}", path, why));
    }
    if let Some(n) = tree.leaves.iter().find(|n| n.e.link || n.e.special || unreadable(&n.e.name)) {
        return Some(tr!(
            "È un altro disco, e {0} non si può copiare tale e quale (collegamento o file speciale). Copia invece di spostare",
            n.from
        ));
    }
    // The server takes only 32 bits, and what doesn't fit would come out as another time.
    if let Some(n) = tree.leaves.iter().chain(&tree.folders).find(|n| n.e.mtime <= 0 || n.e.mtime >= 1 << 31) {
        return Some(tr!(
            "È un altro disco, e la data di {0} (prima del 1970 o dopo il 2038) non si può conservare. Copia invece di spostare",
            n.from
        ));
    }
    let mount = mounted(r, tree).await?;
    Some(tr!("In {0} è collegato un altro disco: si svuoterebbe. Scollegalo prima", mount))
}
/// The copy under its temporary name. Nothing in it may exist before: two names that become one would lose a file.
async fn build(job: &Job<'_>, r: &dyn Remote, tree: &Tree<String>, top: &str, draft: &str) -> Result<(), Stuck> {
    let at = |n: &Node<String>| format!("{draft}{}", &n.from[top.len()..]);
    let parent = r.lstat(up(top)).await?;
    for (i, f) in tree.folders.iter().enumerate() {
        r.mkdir(&at(f)).await?;
        if i == 0 {
            // Closed as long as it isn't finished: what is in it needs no protection of its own.
            r.dress(draft, &Look { mode: Some(0o700), ..Look::default() }).await?;
            removable(r, draft, tree, &parent).await?
        }
    }
    for (i, n) in tree.leaves.iter().enumerate() {
        job.check()?;
        let to = at(n);
        if !r.aside(&to, None, true).await? {
            return Err(tr!("Permesso negato").into());
        }
        if tree.folders.is_empty() {
            removable(r, draft, tree, &parent).await?
        }
        let gauge = job.gauge(&n.e.name, n.e.size, i + 1, tree.leaves.len());
        let fill = async {
            if !r.twin(&n.from, &n.e, &to, None, &|done| gauge.reach(done)).await? {
                pipe(r, n, n.e.size, &gauge, Target::File(r, &to)).await?;
            }
            Ok(())
        };
        job.unless_stopped(fill).await?;
        dress(r, &to, n).await?
    }
    for f in tree.folders.iter().rev() {
        dress(r, &at(f), f).await?
    }
    Ok(())
}
/// Will it be possible to remove the originals? Otherwise at the end everything would be there twice. Who we are on the
/// server shows from what we have just made there.
async fn removable(r: &dyn Remote, draft: &str, tree: &Tree<String>, parent: &Option<Entry>) -> E<()> {
    let Some((me, _)) = r.lstat(draft).await?.and_then(|e| e.ids).filter(|i| i.0 != 0) else { return Ok(()) };
    let closed = |e: &Entry| e.ids.is_some_and(|i| e.mode & if i.0 == me { 0o200 } else { 0o022 } == 0);
    let inner = tree.folders.iter().find(|f| closed(&f.e)).map(|f| f.from.clone());
    match inner.or_else(|| parent.as_ref().filter(|p| closed(p)).map(|p| p.name.clone())) {
        Some(d) => Err(tr!(
            "Nella cartella {0} non puoi scrivere, quindi gli originali non si potrebbero eliminare. Copia invece di spostare",
            d
        )),
        None => Ok(()),
    }
}
/// Everything the server can show of the original, and then on its disk.
async fn dress(r: &dyn Remote, to: &str, n: &Node<String>) -> Result<(), Stuck> {
    let cant =
        |e: String| tr!("Non riesco a mantenere proprietario e permessi di {0}, quindi resta dov'è: {1}", n.from, e);
    if r.lstat(to).await?.and_then(|e| e.ids) != n.e.ids {
        r.dress(to, &Look { ids: n.e.ids, ..Look::default() }).await.map_err(cant)?
    }
    // 0: the server doesn't say.
    let (mode, mtime) = (Some(n.e.mode).filter(|m| *m != 0), Some(n.e.mtime).filter(|t| *t > 0));
    let look = Look { mode, mtime, ..Look::default() };
    r.dress(to, &look).await.map_err(cant)?;
    match r.settle(to).await {
        // Not every server opens a folder for that. Its names go to the disk together with what is written at the end.
        Err(_) if n.e.dir && r.alive().await => Ok(()),
        r => Ok(r?),
    }
}
/// Removes exactly what was copied. Whatever is new, or has changed since, stays with its folder.
async fn remove(r: &dyn Remote, tree: &Tree<String>, home: &Home) -> Vec<(String, String)> {
    let mut left: Vec<(String, String)> = vec![];
    for (n, dir) in tree.leaves.iter().map(|n| (n, false)).chain(tree.folders.iter().rev().map(|n| (n, true))) {
        // What stays below says enough.
        if dir && left.iter().any(|(p, _)| inside(p, &n.from)) {
            continue;
        }
        // First where, then what: between looking at a file and removing it nothing else may take time.
        let seen = match home.check(r, up(&n.from)).await {
            Ok(()) => r.lstat(&n.from).await,
            Err(e) => Err(e),
        };
        let gone = match seen {
            Ok(None) => Ok(()),
            Ok(Some(e)) if !dir && (e.size, e.mtime, e.link, e.dir) != (n.e.size, n.e.mtime, false, false) => {
                Err(tr!("È cambiato durante lo spostamento"))
            }
            Ok(Some(_)) => match r.remove(&n.from, dir).await {
                // For Windows a file nobody may write is one nobody may remove either.
                Err(_) if !dir && n.e.mode & 0o200 == 0 && r.windows(up(&n.from)).await.unwrap_or(false) => {
                    let dress = async |mode| {
                        let _ = r.dress(&n.from, &Look { mode: Some(mode), last: true, ..Look::default() }).await;
                    };
                    dress(n.e.mode | 0o200).await;
                    let gone = r.remove(&n.from, false).await;
                    if gone.is_err() {
                        dress(n.e.mode).await
                    }
                    gone
                }
                r => r,
            },
            Err(e) => Err(e),
        };
        if let Err(e) = gone {
            left.push((n.from.clone(), e));
            if !r.alive().await {
                break;
            }
        }
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fake::{
            ALL, Can, Dir, Fake, WAYS, Way, What, Wish, World, Yes, every_stop, files, key, litter, once, opened,
            sound, work, world,
        },
        pending::Pending,
    };
    use futures_util::future::BoxFuture;
    type Any = for<'a> fn(&'a Job<'a>, &'a Books<'a>, &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>>;

    /// Moves "/a/sito" and "/a/uno" to `DIR`.
    async fn go(job: &Job<'_>, books: &Books<'_>, r: &Arc<dyn Remote>, dir: &str) -> E<String> {
        let items = [("/a/sito", true), ("/a/uno", false)].map(|(p, dir)| Item { path: p.into(), dir });
        let mut left: Vec<String> = items.iter().map(|i| i.path.clone()).collect();
        let done = relocate(job, books, r, &items, dir, false, &mut left).await;
        let done = format!("{done:?} rimasti {left:?}");
        if left.is_empty() { Ok(done) } else { Err(done) }
    }
    fn near<'a>(job: &'a Job<'a>, books: &'a Books<'a>, r: &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>> {
        Box::pin(go(job, books, r, "/c"))
    }
    fn far<'a>(job: &'a Job<'a>, books: &'a Books<'a>, r: &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>> {
        Box::pin(go(job, books, r, "/b"))
    }
    const TREE: [&str; 11] = [
        "/",
        "/a/",
        "/a/sito/@2750#33",
        "/a/sito/index=<html>#33",
        "/a/sito/privata/@500#7",
        "/a/sito/privata/chiave=segreta@400#7",
        "/a/sito/vuota/",
        "/a/uno=1111@4711#8",
        "/c/",
        "/b/",
        "/b/altro=resta",
    ];
    /// Everything below `/a` is now below `to`, exactly as it was.
    fn moved(was: &World, now: &World, to: &str) {
        for (p, t) in was.iter().filter(|x| x.0.starts_with("/a/")) {
            let q = format!("{to}{}", &p[2..]);
            assert_eq!(now.get(&q), Some(t), "{p}");
            assert!(!now.contains_key(p), "{p}")
        }
        assert_eq!(was.len(), now.len())
    }

    #[tokio::test]
    async fn to_a_free_name() {
        for (work, to) in [(near as Any, "/c"), (far, "/b")] {
            let f = Fake::new(world(&TREE), ALL);
            let was = f.world();
            once(&f, &Yes::default(), work).await.unwrap();
            moved(&was, &f.world(), to)
        }
    }
    #[tokio::test]
    async fn stopped_anywhere() {
        let make = || Fake::new(world(&TREE), ALL);
        let slow = || Fake::new(world(&TREE), Can { twin: false, replace: false, ..ALL });
        // Nothing gets lost, and what is under a final name is complete with everything that belongs to it: a move to
        // another disk is over, or it hasn't begun.
        let check = |was: &World, now: &World, told: &str| {
            sound(was, now, told, &[])?;
            for (from, to) in [("/a/sito", "/b/sito"), ("/a/uno", "/b/uno")] {
                let below = |w: &World, d: &str| {
                    let l = w.iter().filter(|x| inside(x.0, d));
                    l.map(|(p, t)| (p[d.len()..].to_string(), t.clone())).collect::<Vec<_>>()
                };
                let (old, copy, rest) = (below(was, from), below(now, to), below(now, from));
                if copy != old && !copy.is_empty() {
                    return Err(format!("{to} è incompleto"));
                }
                if copy.is_empty() && rest != old {
                    return Err(format!("{from} non è più intero"));
                }
                if !copy.is_empty() && !rest.is_empty() && !told.contains(from) {
                    return Err(format!("due volte e nessuno lo sa: {from}"));
                }
                // With a part of the originals gone, the user must know which of the two is the complete one.
                let part = !rest.is_empty() && rest != old;
                if part && !told.contains("è completo") && !told.contains("copiato per intero") {
                    return Err(format!("{from} è a metà e nessuno dice dov'è l'altra copia"));
                }
            }
            Ok(())
        };
        // Without enough steps the test would say nothing.
        assert!(every_stop(make, &WAYS, far, check).await.unwrap() > 400);
        assert!(every_stop(slow, &WAYS, far, check).await.unwrap() > 400);
        // Where no folder can be settled there is more to do, and at the end a look without a word.
        let watched = || Fake::new(world(&TREE), Can { watched: true, ..ALL });
        once(&watched(), &Yes::default(), far).await.unwrap();
        assert!(every_stop(watched, &WAYS, far, check).await.unwrap() > 400);
        every_stop(make, &WAYS, near, |a, b, told| sound(a, b, told, &[])).await.unwrap();
    }
    /// What is there is replaced, a folder becomes one with the other, or both stay, or nothing is done.
    #[tokio::test]
    async fn in_place_of_something() {
        let mut l = TREE.to_vec();
        l.extend(["/c/uno=vecchio@600#5", "/c/sito/", "/c/sito/index=di prima"]);
        for can in [ALL, Can { windows: true, watched: true, ..ALL }, Can { replace: false, ..ALL }] {
            let make = |wish: Wish| {
                let f = Fake::new(world(&l), can);
                *f.wish.lock().unwrap() = Some(wish);
                f
            };
            let go = async |wish: Wish| {
                let (f, yes) = (make(wish), Yes(Default::default(), Some(wish)));
                let told = once(&f, &yes, near).await;
                let asked = yes.0.lock().unwrap().clone();
                (f.world(), told, asked)
            };
            let was = Fake::new(world(&l), can).world();
            let text = |w: &World, p: &str| files(w).into_iter().find(|f| f.0 == p).map(|f| f.1);
            // The file takes the other one's place, if the server can do that in one step. The folder is copied into the other
            // one, and its original stays.
            let replace: Wish = |c| if c.no.is_none() { Want::Replace } else { Want::Skip };
            let (w, told, asked) = go(replace).await;
            assert_eq!(asked, ["cartelle|sito", "file|uno", "file|sito/index"], "{told:?}");
            assert_eq!(text(&w, "/c/sito/index").unwrap(), "<html>");
            assert!(w.contains_key("/a/sito/index") && format!("{told:?}").contains("gli originali sono ancora"));
            assert_eq!(w.get("/c/uno") == was.get("/a/uno"), can.replace, "{told:?}");
            assert_eq!(w.contains_key("/a/uno"), !can.replace);
            let new = [("/c/uno", "1111"), ("/c/sito/index", "<html>")];
            every_stop(|| make(replace), &WAYS, near, |a, b, told| sound(a, b, told, &new)).await.unwrap();
            // Both stay: what arrives has another name, and the originals are gone.
            let both: Wish = |_| Want::Both;
            let (w, told, _) = go(both).await;
            assert!(told.is_ok() && !w.keys().any(|p| p.starts_with("/a/")), "{told:?}");
            assert_eq!((&w["/c/uno (2)"], &w["/c/uno"]), (&was["/a/uno"], &was["/c/uno"]));
            assert_eq!(w["/c/sito (2)/privata/chiave"], was["/a/sito/privata/chiave"]);
            assert_eq!(text(&w, "/c/sito/index").unwrap(), "di prima");
            every_stop(|| make(both), &WAYS, near, |a, b, told| sound(a, b, told, &[])).await.unwrap();
            // Nothing.
            let (w, told, asked) = go(|_| Want::Skip).await;
            assert!(w == was && format!("{told:?}").contains("left: 2") && asked.len() == 2, "{told:?}")
        }
    }
    /// Dragged onto a folder and asked about the move, the user wants a copy instead.
    #[tokio::test]
    async fn rather_a_copy() {
        struct Copy;
        #[async_trait::async_trait]
        impl crate::transfer::Front for Copy {
            async fn ask(&self, _: Question) -> E<bool> {
                unreachable!()
            }
            async fn either(&self, q: Question, other: String) -> E<Option<bool>> {
                assert!(q.ok == "Sposta" && other == "Copia");
                Ok(Some(true))
            }
            async fn choose(&self, _: &str, _: &[Clash]) -> E<Option<Vec<Want>>> {
                unreachable!()
            }
            fn show(&self, _: crate::transfer::Progress<'_>) {}
        }
        let (f, dir) = (Fake::new(world(&TREE), ALL), Dir::new());
        let (pending, was) = (Pending::new(&dir.0), f.world());
        let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
        let (r, job): (Arc<dyn Remote>, _) = (f.clone(), Job { front: &Copy, stop: f.stop.clone() });
        let items = [("/a/sito", true), ("/a/uno", false)].map(|(p, dir)| Item { path: p.into(), dir });
        let o = relocate(&job, &books, &r, &items, "/c", true, &mut vec![]).await.unwrap().unwrap();
        let now = f.world();
        assert!(o.copied && o.names == ["sito", "uno"] && o.skipped.is_empty() && pending.count() == 0, "{o:?}");
        assert!(was.iter().all(|(p, x)| now[p] == *x));
        assert_eq!(now["/c/sito/index"].what, was["/a/sito/index"].what)
    }
    /// The files in a folder are asked about before anything has happened: whoever changes his mind then finds everything as
    /// it was.
    #[tokio::test]
    async fn a_change_of_mind() {
        struct Second(std::sync::atomic::AtomicUsize);
        #[async_trait::async_trait]
        impl crate::transfer::Front for Second {
            async fn ask(&self, _: Question) -> E<bool> {
                unreachable!()
            }
            async fn choose(&self, _: &str, l: &[Clash]) -> E<Option<Vec<Want>>> {
                let n = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok((n < 2).then(|| vec![Want::Replace; l.len()]))
            }
            fn show(&self, _: crate::transfer::Progress<'_>) {}
        }
        let mut l = TREE.to_vec();
        l.extend(["/c/uno=vecchio@600#5", "/c/sito/", "/c/sito/index=di prima"]);
        let (f, dir, front) = (Fake::new(world(&l), ALL), Dir::new(), Second(0.into()));
        let pending = Pending::new(&dir.0);
        let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
        let (r, job): (Arc<dyn Remote>, _) = (f.clone(), Job { front: &front, stop: f.stop.clone() });
        let items = [("/a/sito", true), ("/a/uno", false)].map(|(p, dir)| Item { path: p.into(), dir });
        let done = relocate(&job, &books, &r, &items, "/c", true, &mut vec![]).await;
        assert!(done == Ok(None) && f.world() == world(&l) && pending.count() == 0, "{done:?}")
    }
    /// To another disk nothing takes the place of a file, and Windows doesn't even say no: it copies, removes the original,
    /// and doesn't wait for the disk. Both can stay all the same.
    #[tokio::test]
    async fn in_place_of_a_file_on_another_disk() {
        let mut l = TREE.to_vec();
        l.extend(["/b/uno=vecchio@600#5", "/b/sito/"]);
        for can in [ALL, Can { copies: true, ..ALL }, Can { windows: true, watched: true, ..ALL }] {
            let f = Fake::new(world(&l), can);
            let yes = Yes(Default::default(), Some(|c| if c.no.is_some() { Want::Skip } else { Want::Both }));
            let e = once(&f, &yes, far).await.unwrap_err();
            let now = files(&f.world());
            assert!(e.contains("left: 1") && now.contains(&("/b/sito (2)/index".into(), "<html>".into())), "{e}");
            assert!(
                now.contains(&("/a/uno".into(), "1111".into())) && now.contains(&("/b/uno".into(), "vecchio".into()))
            );
            let make = || {
                let f = Fake::new(world(&l), can);
                *f.wish.lock().unwrap() = Some(|_| Want::Both);
                f
            };
            every_stop(make, &WAYS, far, |a, b, told| sound(a, b, told, &[])).await.unwrap();
        }
    }
    /// proftpd says yes to every rename and copies to the other disk by itself: for a while the only one is in its memory.
    #[tokio::test]
    async fn a_server_that_copies_to_another_disk() {
        let can = Can { copies: true, ..ALL };
        every_stop(|| Fake::new(world(&TREE), can), &WAYS, far, |a, b, told| sound(a, b, told, &[])).await.unwrap();
    }
    /// Somebody else writes in an original while it is being moved: what he wrote stays.
    #[tokio::test]
    async fn an_original_that_changes() {
        let (mut lost, mut twice, mut refused) = (0, 0, 0);
        for n in 1.. {
            let f = Fake::new(world(&TREE), ALL);
            f.meanwhile(n, |w| {
                if let Some(t) = w.get_mut("/a/sito/index") {
                    (t.what, t.mtime) = (What::File("nuovo testo".into()), 77)
                }
            });
            let _ = once(&f, &Yes::default(), far).await;
            if f.repair() < n {
                break;
            }
            let w = files(&f.world());
            let gone = w.iter().filter(|f| f.0.ends_with("/index")).all(|f| f.1 != "nuovo testo");
            // Once the original has been removed nobody can write in it any more.
            if gone && w.iter().any(|f| f.0 == "/a/sito/index") {
                panic!("{n}: il testo nuovo non c'è più")
            }
            lost += usize::from(gone && f.wrote());
            match (f.world().contains_key("/b/sito"), f.world().contains_key("/a/sito")) {
                (true, true) => twice += 1,
                (false, true) => refused += 1,
                _ => {}
            }
        }
        // The moment between looking and removing: `mv` has a much longer one.
        assert!(lost <= 1, "{lost}");
        // As long as nothing has got its final name the copy goes away, and only in the few steps after that is there
        // something twice.
        assert!(refused > 15 && twice < 9, "{refused} {twice}")
    }
    /// A disk that forgets owners and permissions without saying so: it shows only when comparing.
    #[tokio::test]
    async fn a_disk_without_owners() {
        let f = Fake::new(world(&TREE), Can { plain: true, ..ALL });
        let was = f.world();
        let e = once(&f, &Yes::default(), far).await.unwrap_err();
        assert!(e.contains("non è uguale all'originale"), "{e}");
        assert_eq!(f.world(), was)
    }
    /// Whatever would destroy a file is refused, and nothing changes.
    #[tokio::test]
    async fn refusals() {
        let poor = Can { root: false, ..ALL };
        for (extra, can, item, dir, why) in [
            // The same folder by another path: replacing the file with itself would remove the only one.
            ("/l>/a", ALL, "/a/uno", "/l", "È lo stesso file"),
            ("/a/sito/privata/pipe|", ALL, "/a/sito", "/b", "tale e quale"),
            ("/a/sito/dentro>/a/uno", ALL, "/a/sito", "/b", "tale e quale"),
            ("/a/sito/no\u{fffd}=x", ALL, "/a/sito", "/b", "tale e quale"),
            // Whoever isn't root can't keep the owner, nor remove what is in other people's folders.
            ("/a/due=2222#33", poor, "/a/due", "/b", "proprietario"),
            ("/a/due=2222", poor, "/a/sito", "/b", "non puoi scrivere"),
            // A link in place of its own file, and the other way round.
            ("/c/uno>/a/uno", ALL, "/a/uno", "/c", "collegamento"),
            ("/c/uno>/a/uno", ALL, "/c/uno", "/a", "collegamento"),
            ("/a/sito/vuota/sotto/", ALL, "/a/sito", "/a/sito/vuota/sotto", "dentro se stessa"),
            // The disk where it is going is inside.
            ("/x/", ALL, "/b", "/x", "un altro disco"),
        ] {
            let mut l = TREE.to_vec();
            l.push(extra);
            let f = Fake::new(world(&l), can);
            let was = f.world();
            let items = [Item { path: item.into(), dir: was[item].what == What::Folder }];
            let refuse = work(|job, books, r| {
                let items = items.clone();
                Box::pin(async move {
                    let mut left = vec![items[0].path.clone()];
                    let o = relocate(job, books, r, &items, dir, false, &mut left).await?;
                    assert_eq!(left.len(), 1, "torna fra le cose tagliate");
                    Ok(format!("{o:?}"))
                })
            });
            let told = once(&f, &Yes::default(), refuse).await.unwrap();
            assert!(told.contains("done: 0") && told.contains(why), "{why}: {told}");
            assert_eq!(f.world(), was, "{why}")
        }
    }
    /// The protocol has 32 bits for a time: what doesn't fit would come out as another one.
    #[tokio::test]
    async fn times_that_do_not_fit() {
        for (time, fits) in [(0, false), (1 << 31, false), (1, true)] {
            let f = Fake::new(world(&TREE), ALL);
            f.w.lock().unwrap().get_mut("/a/uno").unwrap().mtime = time;
            let told = format!("{:?}", once(&f, &Yes::default(), far).await);
            assert_eq!((told.contains("1970"), f.world().contains_key("/a/uno")), (!fits, !fits), "{told}")
        }
    }
    #[tokio::test]
    async fn without_the_servers_promise_it_copies() {
        let f = Fake::new(world(&TREE), Can { settle: false, ..ALL });
        once(&f, &Yes::default(), far).await.unwrap();
        let w = files(&f.world());
        for (p, t) in files(&world(&TREE)) {
            assert!(w.contains(&(p.clone(), t.clone())), "{p}");
            if let Some(x) = p.strip_prefix("/a") {
                assert!(w.contains(&(format!("/b{x}"), t)))
            }
        }
        let make = || Fake::new(world(&TREE), Can { settle: false, ..ALL });
        every_stop(make, &WAYS[..8], far, |a, b, told| sound(a, b, told, &[])).await.unwrap();
    }
    /// Runs `far` until the entry says that the originals are being removed and `f` finds the moment right; then Plancia
    /// has stopped.
    async fn stopped_while_removing(l: &[&str], f: impl Fn(&World) -> bool) -> (std::sync::Arc<Fake>, Dir) {
        stopped_at("delete", far, l, f).await
    }
    async fn stopped_at(step: &str, go: Any, l: &[&str], f: impl Fn(&World) -> bool) -> (std::sync::Arc<Fake>, Dir) {
        for n in 1.. {
            let (fake, yes, dir) = (Fake::new(world(l), ALL), Yes::default(), Dir::new());
            fake.break_at(n, Way::Crash);
            {
                let pending = Pending::new(&dir.0);
                let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                let r: Arc<dyn Remote> = fake.clone();
                let job = Job { front: &yes, stop: fake.stop.clone() };
                tokio::select! { _ = go(&job, &books, &r) => break, () = fake.crash() => {} }
            }
            fake.repair();
            let notes = std::fs::read_to_string(dir.0.join("in-corso.json")).unwrap_or_default();
            if notes.contains(&format!("\"{step}\"")) && f(&fake.world()) {
                return (fake, dir);
            }
        }
        panic!("non si è mai fermata lì")
    }
    /// Until the session is opened again somebody goes on working in the old folder. What isn't in the copy must not be
    /// offered for deletion.
    #[tokio::test]
    async fn what_may_be_deleted() {
        let (f, dir) = stopped_while_removing(&TREE, |w| w.contains_key("/a/sito/index")).await;
        f.w.lock().unwrap().extend(world(&["/a/sito/index=ordine 4711#33", "/a/sito/foto-nuova=unica#33"]));
        let told = opened(&Pending::new(&dir.0), &*f).await;
        let (may, not) = told.split_once("non eliminarli").unwrap();
        assert!(may.contains("puoi eliminarli:\n/a/sito/privata/chiave"), "{told}");
        assert!(["index", "foto-nuova"].iter().all(|n| not.contains(n) && !may.contains(n)), "{told}")
    }
    /// The server has lost its power while the originals were being removed, and comes back without one of its disks: an
    /// empty folder shows in its place. What is still there is told as soon as it can be seen.
    #[tokio::test]
    async fn a_disk_that_comes_back_after_the_move() {
        // "/b" is the second disk: once the originals are on it, and once the copy.
        fn from_there<'a>(job: &'a Job<'a>, books: &'a Books<'a>, r: &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>> {
            Box::pin(async move {
                let l = [Item { path: "/b/sito".into(), dir: true }];
                relocate(job, books, r, &l, "/a", false, &mut vec![]).await.map(|o| format!("{o:?}"))
            })
        }
        let there = ["/", "/a/", "/b/", "/b/sito/", "/b/sito/1=uno", "/b/sito/2=due"];
        for (go, l, left) in [(from_there as Any, &there[..], "/b/sito/2"), (far, &TREE, "/a/sito/privata/chiave")] {
            let gone = |w: &World| {
                w.contains_key(left) && !w.contains_key(if l.len() == 6 { "/b/sito/1" } else { "/a/sito/index" })
            };
            let (f, dir) = stopped_at("delete", go, l, gone).await;
            let w = f.world();
            f.set(w.iter().filter(|x| !x.0.starts_with("/b/")).map(|x| (x.0.clone(), x.1.clone())).collect());
            f.elsewhere.store(true, std::sync::atomic::Ordering::SeqCst);
            let pending = Pending::new(&dir.0);
            opened(&pending, &*f).await;
            assert_eq!(pending.count(), 1, "{left}");
            f.set(w);
            f.elsewhere.store(false, std::sync::atomic::Ordering::SeqCst);
            let told = opened(&pending, &*f).await;
            assert!(told.contains("puoi eliminarli") && told.contains(left) && pending.count() == 0, "{told}")
        }
    }
    /// Stopped while copying, and the user has removed the folder of the originals by himself: nothing more is to be done.
    #[tokio::test]
    async fn the_folder_of_the_originals_is_gone() {
        let (f, dir) = stopped_at("copy", far, &TREE, |w| w.keys().any(|p| litter(p))).await;
        f.w.lock().unwrap().retain(|p, _| !inside(p, "/a"));
        let pending = Pending::new(&dir.0);
        opened(&pending, &*f).await;
        assert_eq!((files(&f.world()), pending.count()), (vec![("/b/altro".to_string(), "resta".to_string())], 0))
    }
    /// While the copy was being made somebody has put a link in place of a folder of the originals. It leads to files that
    /// look the same, and they aren't ours to remove.
    #[tokio::test]
    async fn an_original_folder_that_becomes_a_link() {
        let mut l = TREE.to_vec();
        l.extend(["/d/", "/d/chiave=segreta@400#7"]);
        let mut lost = 0;
        for n in 1.. {
            let f = Fake::new(world(&l), ALL);
            let time = f.world()["/a/sito/privata/chiave"].mtime;
            f.w.lock().unwrap().get_mut("/d/chiave").unwrap().mtime = time;
            f.meanwhile(n, |w| {
                if w.remove("/a/sito/privata/chiave").is_some() {
                    w.get_mut("/a/sito/privata").unwrap().what = What::Link("/d".into())
                }
            });
            let _ = once(&f, &Yes::default(), far).await;
            lost += usize::from(!f.world().contains_key("/d/chiave"));
            if f.repair() < n {
                break;
            }
        }
        // The moment between the last look at the folder and the removal.
        assert!(lost <= 2, "{lost}")
    }
    /// The last step hasn't reached the disk of the PC: the entry still says that all the originals are there.
    #[tokio::test]
    async fn an_entry_from_a_moment_before() {
        let gone = |w: &World| !w.contains_key("/a/sito/index") && w.contains_key("/a/sito/privata/chiave");
        let (f, dir) = stopped_while_removing(&TREE, gone).await;
        let notes = dir.0.join("in-corso.json");
        let t = std::fs::read_to_string(&notes).unwrap();
        std::fs::write(&notes, t.replace("\"delete\"", "\"copy\"")).unwrap();
        let told = opened(&Pending::new(&dir.0), &*f).await;
        assert!(told.contains("manca già qualcosa") && !told.contains("l'originale è ancora"), "{told}")
    }
    /// S3 copies and then removes: stopped in between there are two, and the user has to know.
    #[tokio::test]
    async fn a_new_name_on_s3() {
        let make = || Fake::new(world(&TREE), Can { whole: true, settle: false, ..ALL });
        let go = work(|job, books, r| {
            Box::pin(async move {
                let l = [Item { path: "/a/uno".into(), dir: false }];
                relocate(job, books, r, &l, "/c", false, &mut vec![]).await.map(|o| format!("{o:?}"))
            })
        });
        let check = |a: &World, b: &World, told: &str| {
            if b.contains_key("/a/uno") && b.contains_key("/c/uno") && !told.contains("uno") {
                return Err("due volte e nessuno lo sa".into());
            }
            sound(a, b, told, &[])
        };
        every_stop(make, &WAYS[..8], go, check).await.unwrap();
    }
    /// An operation is over and its entry gone: a power cut of the server a moment later must bring nothing back.
    #[tokio::test]
    async fn a_power_cut_after_the_end() {
        for (go, more) in [(far as Any, &[][..]), (near, &["/c/uno=vecchio"])] {
            for way in [Way::Error, Way::Stop] {
                for n in 1.. {
                    let mut l = TREE.to_vec();
                    l.extend(more);
                    let (f, yes, dir) = (Fake::new(world(&l), ALL), Yes::default(), Dir::new());
                    f.break_at(n, way);
                    let pending = Pending::new(&dir.0);
                    let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                    let r: Arc<dyn Remote> = f.clone();
                    let _ = go(&Job { front: &yes, stop: f.stop.clone() }, &books, &r).await;
                    let over = f.repair() < n;
                    let back = f.past().iter().flat_map(|w| w.keys()).find(|k| litter(k)).cloned();
                    assert!(pending.count() > 0 || back.is_none(), "{way:?} a {n}: torna {back:?}");
                    if over {
                        break;
                    }
                }
            }
        }
    }
    /// The server has two disks, and each of them has written as much as it had got to when the power went.
    #[tokio::test]
    async fn two_disks_that_forget_separately() {
        for (go, more, new) in [(far as Any, &[][..], &[][..]), (near, &["/c/uno=vecchio"], &[("/c/uno", "1111")])] {
            for n in 1.. {
                let mut l = TREE.to_vec();
                l.extend(more);
                let (f, yes, dir) = (Fake::new(world(&l), ALL), Yes::default(), Dir::new());
                let was = f.world();
                f.break_at(n, Way::PowerCut);
                let told = {
                    let pending = Pending::new(&dir.0);
                    let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                    let r: Arc<dyn Remote> = f.clone();
                    format!("{:?}", go(&Job { front: &yes, stop: f.stop.clone() }, &books, &r).await)
                };
                let over = f.repair() < n;
                let notes = dir.0.join("in-corso.json");
                let written = std::fs::read(&notes).ok();
                for w in f.both() {
                    f.set(w);
                    if let Some(b) = &written {
                        std::fs::write(&notes, b).unwrap()
                    }
                    let pending = Pending::new(&dir.0);
                    let told = told.clone() + &opened(&pending, &*f).await;
                    let e = sound(&was, &f.world(), &told, new);
                    assert!(e.is_ok() && pending.count() == 0, "{n}: {e:?}\n{told}\n{:?}", files(&f.world()))
                }
                if over {
                    break;
                }
            }
        }
    }
    /// Two tabs of the same session work on the same things at once, and Plancia stops somewhere.
    #[tokio::test]
    async fn two_tabs_at_once() {
        for (a, b) in [(far as Any, far as Any), (far, near), (near, near)] {
            for mix in 1..6 {
                for n in (1..).step_by(3) {
                    let mut l = TREE.to_vec();
                    l.push("/c/uno=vecchio");
                    let (f, yes, dir) = (Fake::new(world(&l), ALL), Yes::default(), Dir::new());
                    let was = f.world();
                    f.mix.store(mix, std::sync::atomic::Ordering::SeqCst);
                    f.break_at(n, Way::Crash);
                    let mut told = String::new();
                    {
                        let pending = Pending::new(&dir.0);
                        let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                        let r: Arc<dyn Remote> = f.clone();
                        let job = Job { front: &yes, stop: f.stop.clone() };
                        let both = async { tokio::join!(a(&job, &books, &r), b(&job, &books, &r)) };
                        tokio::select! { x = both => told = format!("{x:?}"), () = f.crash() => {} }
                    }
                    let over = f.repair() < n;
                    let pending = Pending::new(&dir.0);
                    told += &opened(&pending, &*f).await;
                    let e = sound(&was, &f.world(), &told, &[("/c/uno", "1111")]);
                    assert!(e.is_ok() && pending.count() == 0, "{mix}, {n}: {e:?}\n{told}\n{:?}", files(&f.world()));
                    if over {
                        break;
                    }
                }
            }
        }
    }
    /// The clean-up itself is stopped too, at every step.
    #[tokio::test]
    async fn stopped_during_the_clean_up_too() {
        for way in [Way::LostAfter, Way::Crash] {
            for n in 1.. {
                let mut over = true;
                for m in 1.. {
                    let (f, yes, dir) = (Fake::new(world(&TREE), ALL), Yes::default(), Dir::new());
                    let was = f.world();
                    f.break_at(n, way);
                    let mut told = String::new();
                    {
                        let pending = Pending::new(&dir.0);
                        let books = Books { pending: &pending, session: "s".into(), key: &key, pass: None };
                        let r: Arc<dyn Remote> = f.clone();
                        let job = Job { front: &yes, stop: f.stop.clone() };
                        tokio::select! { r = far(&job, &books, &r) => told = format!("{r:?}"), () = f.crash() => {} }
                    }
                    let base = f.repair();
                    over = base < n;
                    f.break_at(base + m, Way::CrashAfter);
                    let said = std::sync::Mutex::new(String::new());
                    {
                        let (pending, k) = (Pending::new(&dir.0), key().unwrap());
                        tokio::select! {
                            () = pending.clean_there(&*f, &k, "s", |_| true, |t| *said.lock().unwrap() += &t) => {}
                            () = f.crash() => {}
                        }
                    }
                    let done = f.repair() < base + m;
                    let pending = Pending::new(&dir.0);
                    told += &(said.into_inner().unwrap() + &opened(&pending, &*f).await);
                    let e = sound(&was, &f.world(), &told, &[]);
                    assert!(e.is_ok() && pending.count() == 0, "{way:?} a {n}, poi a {m}: {e:?}\n{told}");
                    if done {
                        break;
                    }
                }
                if over {
                    break;
                }
            }
        }
    }
    /// The harness: a move that removes the originals too early must not pass.
    #[tokio::test]
    async fn wrong_orders_are_caught() {
        fn early<'a>(_: &'a Job<'a>, books: &'a Books<'a>, r: &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>> {
            Box::pin(async move {
                let place = Place { folders: vec!["/b".into()], ..Place::default() };
                let op = books.open(&**r, Step::Copy, place).await?;
                let draft = partial("/b/uno", op.id());
                r.aside(&draft, None, true).await?;
                r.twin("/a/uno", &Entry::default(), &draft, None, &|_| {}).await?;
                r.remove("/a/uno", false).await?;
                r.rename(&draft, "/b/uno").await?;
                op.finish();
                Ok(String::new())
            })
        }
        fn hasty<'a>(_: &'a Job<'a>, books: &'a Books<'a>, r: &'a Arc<dyn Remote>) -> BoxFuture<'a, E<String>> {
            // The right order, on a server that doesn't promise that the content is on its disk.
            Box::pin(async move {
                let place = Place { folders: vec!["/b".into()], ..Place::default() };
                let op = books.open(&**r, Step::Copy, place).await?;
                let draft = partial("/b/uno", op.id());
                r.aside(&draft, None, true).await?;
                r.twin("/a/uno", &Entry::default(), &draft, None, &|_| {}).await?;
                r.rename(&draft, "/b/uno").await?;
                r.remove("/a/uno", false).await?;
                op.finish();
                Ok(String::new())
            })
        }
        let forgetful = Can { settle: false, ..ALL };
        for (work, can, way, what) in
            [(early as Any, ALL, Way::Crash, "perso: /a/uno"), (hasty, forgetful, Way::PowerCut, "incompleto: /b/uno")]
        {
            let make = || Fake::new(world(&TREE), can);
            let e = every_stop(make, &[way], work, |a, b, told| sound(a, b, told, &[])).await.unwrap_err();
            assert!(e.contains(what), "{e}")
        }
    }
}
