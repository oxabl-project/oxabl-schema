use oxabl_schema_api::Telemetry;

/// The most measurements that the rules read, the newest ones.
pub const HISTORY_MAX: usize = 10_000;

/// The measurements since the last restart of the server: counters of one
/// run only.
pub(crate) struct Window<'h> {
    pub first: &'h Telemetry,
    pub last: &'h Telemetry,
    pub span_s: u64,
}

pub(crate) fn recent(history: &[Telemetry]) -> &[Telemetry] {
    &history[history.len().saturating_sub(HISTORY_MAX)..]
}

pub(crate) fn window(history: &[Telemetry]) -> Option<Window<'_>> {
    let history = recent(history);
    let restart = history
        .windows(2)
        .rposition(|pair| pair[1].restarted_since(&pair[0]))
        .map_or(0, |at| at + 1);
    let run = &history[restart..];
    if run.len() < 2 {
        return None;
    }
    let (first, last) = (run.first()?, run.last()?);
    let span_ms = last.taken_ms.checked_sub(first.taken_ms)?;
    Some(Window {
        first,
        last,
        span_s: u64::try_from(span_ms / 1_000).ok()?,
    })
}

/// What a counter grew by. One that went down was set back, so it tells nothing.
pub(crate) fn delta(first: Option<u64>, last: Option<u64>) -> Option<u64> {
    last?.checked_sub(first?)
}
