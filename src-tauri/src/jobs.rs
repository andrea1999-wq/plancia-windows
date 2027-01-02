//! What is running in the tabs, so that it can be stopped, and what was copied to be pasted.
use crate::{
    app::App,
    explorer,
    files::Remote,
    tr,
    transfer::{Front, Item, Job, Outcome, stopped},
};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

/// The operations under way. Each knows its tabs: closing one of them stops it.
#[derive(Default)]
pub struct Jobs(Mutex<Vec<Running>>);
struct Running {
    /// The first is the one it was started in.
    tabs: Vec<String>,
    lost: Arc<AtomicBool>,
    stop: CancellationToken,
    over: CancellationToken,
}
/// Lasts as long as the operation.
pub struct Turn<'a> {
    jobs: &'a Jobs,
    /// Another tab it needs has been closed.
    lost: Arc<AtomicBool>,
    stop: CancellationToken,
    over: CancellationToken,
}
impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.over.cancel();
        self.jobs.0.lock().unwrap().retain(|r| !r.over.is_cancelled())
    }
}
impl Turn<'_> {
    pub fn job<'b>(&self, front: &'b dyn Front) -> Job<'b> {
        Job { front, stop: self.stop.clone() }
    }
    /// Like `Job::end`, but a stop that nobody has asked for in this tab must not pass in silence.
    pub fn end(&self, job: &Job<'_>, done: Result<Option<Outcome>, String>) -> Result<Option<Outcome>, String> {
        let done = job.end(done)?;
        if done.is_none() && self.lost.load(SeqCst) {
            return Err(tr!("La sessione da cui hai copiato non è più aperta: copia di nuovo"));
        }
        Ok(done)
    }
}
impl Jobs {
    pub fn start(&self, tabs: &[&str]) -> Turn<'_> {
        let (stop, over) = (CancellationToken::new(), CancellationToken::new());
        let tabs = tabs.iter().map(|t| t.to_string()).collect();
        let lost = Arc::new(AtomicBool::new(false));
        self.0.lock().unwrap().push(Running { tabs, lost: lost.clone(), stop: stop.clone(), over: over.clone() });
        Turn { jobs: self, lost, stop, over }
    }
    /// What a command waits for before it begins. Whoever presses stop meanwhile doesn't want it to begin afterwards.
    pub async fn before<T>(&self, tab: &str, ready: impl Future<Output = Result<T, String>>) -> Result<T, String> {
        let turn = self.start(&[tab]);
        let r = tokio::select! { r = ready => r?, () = turn.stop.cancelled() => return Err(stopped()) };
        if turn.stop.is_cancelled() { Err(stopped()) } else { Ok(r) }
    }
    pub fn count(&self) -> usize {
        self.0.lock().unwrap().len()
    }
    /// The button of a tab: only what was started there. A copy that another tab makes from here goes on.
    pub fn stop_in(&self, tab: &str) {
        let l = self.0.lock().unwrap();
        l.iter().filter(|r| r.tabs.first().is_some_and(|x| x == tab)).for_each(|r| r.stop.cancel())
    }
    /// A tab closes, or all of them (`None`). Returns what tells the end of each operation that needs it.
    pub fn stop(&self, tab: Option<&str>) -> Vec<CancellationToken> {
        let l = self.0.lock().unwrap();
        l.iter()
            .filter(|r| tab.is_none_or(|t| r.tabs.iter().any(|x| x == t)))
            .map(|r| {
                if tab.is_some() && r.tabs.first().map(|x| &**x) != tab {
                    r.lost.store(true, SeqCst)
                }
                r.stop.cancel();
                r.over.clone()
            })
            .collect()
    }
    /// Stops and gives them a moment to remove what is temporary, while the connection is still there.
    pub async fn finish(&self, tab: Option<&str>) {
        let over = self.stop(tab);
        let all = futures_util::future::join_all(over.iter().map(|o| o.cancelled()));
        let _ = tokio::time::timeout(Duration::from_secs(3), all).await;
    }
}

/// What was copied or cut in a panel. Until it is pasted nothing passes over the line.
#[derive(Clone)]
pub struct Held {
    pub tab: String,
    /// The connection it was copied from. If the tab has a new one, the same path may be on another server.
    pub from: Arc<dyn Remote>,
    pub items: Vec<Item>,
    pub cut: bool,
    /// The paths as they are in the clipboard: if there is something else there now, that is what counts. `None` = they
    /// could not be put there.
    pub text: Option<String>,
    /// When. Another vault may have copied the same path later.
    pub at: Instant,
}
impl App {
    pub fn hold(&self, held: Option<Held>) {
        if held.is_none() {
            explorer::withdraw();
        }
        *self.held.lock().unwrap() = held;
        self.send("main", "held", self.held())
    }
    pub fn held(&self) -> Value {
        self.held.lock().unwrap().as_ref().map_or(Value::Null, |h| {
            json!({
                "tab": h.tab,
                "paths": h.items.iter().map(|i| &i.path).collect::<Vec<_>>(),
                "cut": h.cut,
            })
        })
    }
    /// The connection of a tab has gone, and with it what was copied there.
    pub fn unhold_tab(&self, tab: &str) {
        if self.held.lock().unwrap().as_ref().is_some_and(|h| h.tab == tab) {
            self.hold(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn stopping_waits_for_the_clean_up() {
        let jobs = Arc::new(Jobs::default());
        let j = jobs.clone();
        let (tell, told) = tokio::sync::oneshot::channel();
        let work = tokio::spawn(async move {
            let turn = j.start(&["a", "b"]);
            let other = j.start(&["c"]);
            tell.send(()).unwrap();
            turn.stop.cancelled().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(!other.stop.is_cancelled());
            assert!(turn.lost.load(SeqCst) && !other.lost.load(SeqCst));
        });
        told.await.unwrap();
        assert_eq!(jobs.count(), 2);
        let t = std::time::Instant::now();
        // The button of the other tab doesn't reach it, closing that tab does, and then it must not end in silence.
        jobs.stop_in("b");
        assert!(!jobs.0.lock().unwrap()[0].stop.is_cancelled());
        jobs.finish(Some("b")).await;
        assert!(t.elapsed() >= Duration::from_millis(90));
        work.await.unwrap();
        assert_eq!(jobs.count(), 0)
    }
    /// Stopped while it waits for a clean-up, a command doesn't begin any more.
    #[tokio::test]
    async fn stopping_before_it_begins() {
        let jobs = Jobs::default();
        let press = async {
            jobs.stop_in("b");
            tokio::task::yield_now().await;
            jobs.stop_in("a")
        };
        let forever = std::future::pending::<Result<(), String>>();
        let waits = async { tokio::time::timeout(Duration::from_secs(5), jobs.before("a", forever)).await };
        assert_eq!(tokio::join!(waits, press).0, Ok(Err(stopped())));
        // Ready in the same moment: it was stopped all the same.
        let ready = async {
            jobs.stop_in("a");
            Ok(())
        };
        assert_eq!((jobs.before("a", ready).await, jobs.count()), (Err(stopped()), 0));
        assert_eq!(jobs.before("a", async { Ok(1) }).await, Ok(1))
    }
}
