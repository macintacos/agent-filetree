//! Keys worded for a reader, in fewer cells than the config file's notation.

/// `notation`, such as `<C-d>` or `<Space>`, as `^d` or `space`, with `enter` for `<CR>`.
pub(super) fn key_text(notation: &str, enter: &str) -> String {
    let mut text = String::new();
    let mut rest = notation;
    while let Some(start) = rest.find('<') {
        let Some(end) = rest[start..].find('>').map(|end| start + end) else {
            break;
        };
        text.push_str(&rest[..start]);
        text.push_str(&named(&rest[start + 1..end], enter));
        rest = &rest[end + 1..];
    }

    text + rest
}

/// The text of the key between a `<` and its `>`.
fn named(name: &str, enter: &str) -> String {
    if let Some(key) = name.strip_prefix("C-") {
        return format!("^{}", named(key, enter));
    }
    if let Some(key) = name.strip_prefix("A-") {
        return format!("alt-{}", named(key, enter));
    }
    if let Some(key) = name.strip_prefix("S-") {
        return format!("shift-{}", named(key, enter));
    }

    match name {
        "CR" => enter.to_owned(),
        "lt" => "<".to_owned(),
        name => name.to_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_reads_as_it_is_labelled() {
        for (notation, text) in [
            ("gg", "gg"),
            ("<C-d>", "^d"),
            ("<C-w>+", "^w+"),
            ("<CR>", "\u{21b5}"),
            ("<Space>", "space"),
            ("<S-Tab>", "shift-tab"),
            ("<C-A-x>", "^alt-x"),
            ("<lt><lt>", "<<"),
            (">", ">"),
        ] {
            assert_eq!(key_text(notation, "\u{21b5}"), text, "{notation}");
        }
    }
}
