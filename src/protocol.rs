//! Кадр с текстом для аддона. Вторая половина: addon/KikitaWoWVoiceInput/Core.lua.

pub const MARKER: &str = "#KV#";
/// Больше за один раз не отправляем: это уже восемь сообщений чата подряд.
const MAX_BYTES: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Send = 1,
    Insert = 2,
    Notice = 3,
    RouteSend = 4,
    RouteInsert = 5,
}

/// Только буквы A-P: их не портит ни кодировка, ни раскладка, а строчные буквы
/// от удерживаемых игроком клавиш (WASD) аддон отбрасывает.
pub fn frame(kind: Kind, text: &str) -> String {
    let mut bytes = vec![kind as u8];
    bytes.extend_from_slice(clip(text, MAX_BYTES).as_bytes());
    let sum = bytes
        .iter()
        .enumerate()
        .fold(0u32, |s, (i, b)| (s + *b as u32 * (i as u32 + 1)) % 65521);
    bytes.extend_from_slice(&(sum as u16).to_be_bytes());
    let mut out = String::with_capacity(bytes.len() * 2 + 2);
    out.push('Y');
    for b in bytes {
        out.push((b'A' + (b >> 4)) as char);
        out.push((b'A' + (b & 15)) as char);
    }
    out.push('Z');
    out
}

/// Убирает то, что чат WoW понял бы как разметку или команду.
pub fn clean(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| *c != '|')
        .collect();
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_start_matches('/')
        .to_string()
}

fn clip(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_is_plain_uppercase_ascii() {
        let f = frame(Kind::Send, "Привет, ёж! Hello 😀");
        assert!(f.bytes().all(|b| b.is_ascii_uppercase()));
        assert!(f.starts_with('Y') && f.ends_with('Z'));
        assert!(
            f[1..f.len() - 1]
                .bytes()
                .all(|b| (b'A'..=b'P').contains(&b))
        );
    }

    #[test]
    fn long_text_is_cut_between_letters() {
        assert_eq!(clip("ёж", 3), "ё");
        assert!(frame(Kind::Send, &"щ".repeat(5000)).len() <= (MAX_BYTES + 3) * 2 + 2);
    }

    #[test]
    fn markup_and_commands_are_removed() {
        assert_eq!(clean(" /кот |cFFFF0000 дом\nсад "), "кот cFFFF0000 дом сад");
    }
}
