//! relic: small pieces every part of relic code shares.

/// The command a person types to start relic code: `relic-code`, or what the
/// program that starts it says in `RELIC_COMMAND` (the studio: `studio code`).
pub fn command() -> String {
    std::env::var("RELIC_COMMAND")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| {
            !value.is_empty() && value.len() <= 80 && !value.chars().any(char::is_control)
        })
        .unwrap_or_else(|| "relic-code".to_string())
}

/// `<command> --resume <id>`: how to pick a session up again.
pub fn resume_command(session_id: &str) -> String {
    format!("{} --resume {}", command(), session_id)
}
