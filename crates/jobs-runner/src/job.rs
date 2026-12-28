use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JobId(pub u64);

#[derive(Debug, Clone)]
pub enum JobEvent {
    Started { id: JobId, label: String },
    Progress { id: JobId, fraction: f32 },
    Finished { id: JobId, message: String },
    Canceled { id: JobId },
    Failed { id: JobId, error: String },
}

#[derive(Debug, Clone, Default)]
pub struct CancelToken { flag: Arc<AtomicBool> }
impl CancelToken {
    pub fn new() -> Self { Self::default() }
    pub fn cancel(&self) { self.flag.store(true, Ordering::Relaxed); }
    pub fn is_canceled(&self) -> bool { self.flag.load(Ordering::Relaxed) }
    pub fn raw(&self) -> Arc<AtomicBool> { Arc::clone(&self.flag) }
}
