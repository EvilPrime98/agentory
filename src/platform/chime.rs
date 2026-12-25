//! Sounds for session events (see `adr/0037`).

use donechime::Event;

/// Silences the npm package's hooks in the sessions the app chimes for.
pub const HOOKS_OFF_ENV: &str = "DONECHIME_OFF";

/// Play the cue for `event` without waiting for it.
pub fn play(event: Event) {
    let spawned = std::thread::Builder::new()
        .name("agentory-chime".into())
        .spawn(move || {
            if let Err(e) = donechime::play(event) {
                tracing::warn!("{} chime failed: {e}", event.name());
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("no thread for the chime: {e}");
    }
}
