//! Only split lists at the input boundary. An existing path may contain a
//! literal separator from an older version, including in a parent tag.
const SEPARATORS: [char; 4] = [';', '；', ',', '，'];

pub(super) fn escape(path: &str) -> String {
    let mut text = String::new();
    for ch in path.chars() {
        if ch == '\\' || SEPARATORS.contains(&ch) {
            text.push('\\');
        }
        text.push(ch);
    }
    text
}

pub(super) fn format(paths: &[String]) -> String {
    paths
        .iter()
        .map(|p| escape(p))
        .collect::<Vec<_>>()
        .join("; ")
}

pub(super) fn parse(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut path = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if SEPARATORS.contains(&ch) {
            if !path.trim().is_empty() {
                paths.push(path.trim().to_owned());
            }
            path.clear();
        } else if ch == '\\'
            && let Some(literal) = chars.next_if(|c| *c == '\\' || SEPARATORS.contains(c))
        {
            path.push(literal);
        } else {
            path.push(ch);
        }
    }
    if !path.trim().is_empty() {
        paths.push(path.trim().to_owned());
    }
    paths
}
