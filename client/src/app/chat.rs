//! Chat text handling.

/// Maximum characters kept from one chat message.
pub const MAX_CHAT_CHARS: usize = 200;

/// Neutralize anything that could be interpreted as markup by the UI layer.
///
/// Chat is always rendered as plain text, but this is defence in depth: the
/// angle brackets and ampersand that markup needs are replaced, and control
/// characters are dropped.
pub fn escape_chat(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '<' => '‹',
            '>' => '›',
            '&' => '＆',
            _ => c,
        })
        .take(MAX_CHAT_CHARS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_characters_cannot_survive() {
        let escaped = escape_chat("<b>hello</b> & <script>");
        assert!(!escaped.contains('<'));
        assert!(!escaped.contains('>'));
        assert!(!escaped.contains('&'));
        assert!(escaped.contains("hello"));
    }

    #[test]
    fn control_characters_are_dropped_and_length_is_capped() {
        assert_eq!(escape_chat("a\nb\tc\u{0}"), "abc");
        assert_eq!(
            escape_chat(&"x".repeat(500)).chars().count(),
            MAX_CHAT_CHARS
        );
    }

    #[test]
    fn normal_text_is_unchanged() {
        assert_eq!(escape_chat("gg wp"), "gg wp");
    }
}
