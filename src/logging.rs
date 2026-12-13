//! Plain leveled logs, one line per event, logfmt-style fields:
//! `2026-12-13T16:03:00.123+07:00 INFO  Launching instance attempt=3 ad="xyz:AP-SINGAPORE-1-AD-1"`
//! INFO goes to stdout, WARN/ERROR to stderr (`docker logs` shows both).

/// Quote a field value when it would otherwise break the `key=value` layout.
pub fn value(v: &dyn std::fmt::Display) -> String {
    let s = v.to_string();
    if !s.is_empty() && !s.contains(|c: char| c.is_whitespace() || c == '"' || c == '=') {
        return s;
    }
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
}

pub fn emit(level: &str, line: &str) {
    if level == "INFO" {
        println!("{line}");
    } else {
        eprintln!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::value;

    #[test]
    fn quotes_only_when_needed() {
        assert_eq!(value(&"AD-1"), "AD-1");
        assert_eq!(value(&42), "42");
        assert_eq!(value(&"Out of host capacity."), "\"Out of host capacity.\"");
        assert_eq!(value(&""), "\"\"");
        assert_eq!(value(&"a\"b\nc"), "\"a\\\"b\\nc\"");
    }
}
