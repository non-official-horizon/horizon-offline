/// Combine the normal sprint binding with the optional request for this tick.
/// The caller still runs the normal sprint start and stop checks.
pub fn sprint_requested(manual: bool, enabled: bool, eligible: bool, forward: bool) -> bool {
    manual || (enabled && eligible && forward)
}

#[cfg(test)]
mod tests {
    use super::sprint_requested;

    #[test]
    fn auto_sprint_is_an_additional_request_only_while_advancing() {
        assert!(sprint_requested(false, true, true, true));
        assert!(!sprint_requested(false, true, true, false));
        assert!(!sprint_requested(false, true, false, true));
        assert!(!sprint_requested(false, false, true, true));
        assert!(sprint_requested(true, false, false, false));
    }
}
