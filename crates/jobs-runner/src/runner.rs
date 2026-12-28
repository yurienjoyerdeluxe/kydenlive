use std::collections::BTreeMap;
use std::thread;
use crossbeam_channel::{unbounded, Receiver, Sender};
use crate::job::{CancelToken, JobEvent, JobId};

pub struct JobRunner { next_id: u64, tx: Sender<JobEvent>, pub rx: Receiver<JobEvent>, cancels: BTreeMap<JobId, CancelToken> }
impl Default for JobRunner {
    fn default() -> Self {
        let (tx, rx) = unbounded();
        Self { next_id: 1, tx, rx, cancels: BTreeMap::new() }
    }
}
impl JobRunner {
    pub fn new() -> Self { Self::default() }
    pub fn spawn<F>(&mut self, label: impl Into<String>, work: F) -> JobId
    where F: FnOnce(JobId, CancelToken, Sender<JobEvent>) + Send + 'static {
        let id = JobId(self.next_id); self.next_id += 1;
        let token = CancelToken::new(); self.cancels.insert(id, token.clone());
        let tx = self.tx.clone(); let _ = tx.send(JobEvent::Started { id, label: label.into() });
        thread::spawn(move || { work(id, token, tx); });
        id
    }
    pub fn cancel(&self, id: JobId) { if let Some(tok) = self.cancels.get(&id) { tok.cancel(); } }
    pub fn drain_events(&self) -> Vec<JobEvent> {
        let mut out = Vec::new(); while let Ok(ev) = self.rx.try_recv() { out.push(ev); } out
    }
}
