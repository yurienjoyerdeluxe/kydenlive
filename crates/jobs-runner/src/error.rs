use thiserror::Error;
#[derive(Debug, Error)]
pub enum JobError {
    #[error("job {0} canceled")] Canceled(u64),
    #[error("worker failed: {0}")] Failed(String),
}
