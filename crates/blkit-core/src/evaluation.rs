use std::{future::Future, pin::Pin, sync::Arc};

use crate::compiled_graph::{GraphData, Task};

pub type Evaluate<D, R = <D as GraphData>::Value> = Arc<
    dyn Fn(&<D as GraphData>::Value, &<D as GraphData>::Fields) -> Result<R, String> + Send + Sync,
>;
type TaskFuture<D> =
    Pin<Box<dyn Future<Output = Result<<D as GraphData>::Output<Task>, String>> + Send>>;
pub type AsyncEvaluate<D> =
    Arc<dyn Fn(<D as GraphData>::Value, <D as GraphData>::Fields) -> TaskFuture<D> + Send + Sync>;
pub type Cancel = Arc<dyn Fn() + Send + Sync>;

pub fn next_retry_at(
    policy: &crate::RetryPolicy,
    attempt: u32,
    first_failure_ms: i64,
    now_ms: i64,
) -> Option<i64> {
    if attempt == 0 || attempt > policy.max_retries {
        return None;
    }
    let window_end =
        first_failure_ms.checked_add(i64::try_from(policy.retry_for.as_millis()).ok()?)?;
    let multiplier = 1_i64.checked_shl(attempt - 1)?;
    let delay = i64::try_from(policy.retry_delay.as_millis())
        .ok()?
        .checked_mul(multiplier)?;
    let eligible = now_ms.checked_add(delay)?;
    (eligible <= window_end).then_some(eligible)
}
