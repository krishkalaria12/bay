//! uBlock Origin's list preprocessor (`!#if`, `!#else`, `!#endif`).

use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    DesktopChromium,
    IosWebKit,
    AndroidChromium,
}

impl Platform {
    pub fn from_ffi(value: u8) -> Self {
        match value {
            2 => Self::IosWebKit,
            3 => Self::AndroidChromium,
            _ => Self::DesktopChromium,
        }
    }

    pub fn cache_name(self) -> &'static str {
        match self {
            Self::DesktopChromium => "desktop-chromium",
            Self::IosWebKit => "ios-webkit",
            Self::AndroidChromium => "android-chromium",
        }
    }

    fn true_tokens(self) -> &'static [&'static str] {
        match self {
            Self::DesktopChromium => &["env_chromium", "ext_ublock", "cap_user_stylesheet"],
            Self::AndroidChromium => &[
                "env_chromium",
                "env_mobile",
                "ext_ublock",
                "cap_user_stylesheet",
            ],
            Self::IosWebKit => &["env_safari", "env_mobile"],
        }
    }
}

pub fn preprocess(list: &str) -> Cow<'_, str> {
    preprocess_for(list, Platform::DesktopChromium)
}

pub fn preprocess_for(list: &str, platform: Platform) -> Cow<'_, str> {
    if !list.contains("!#if") {
        return Cow::Borrowed(list);
    }
    let true_tokens = platform.true_tokens();
    let mut kept = String::with_capacity(list.len());
    let mut blocks: Vec<(bool, bool)> = Vec::new();
    let active = |b: &[(bool, bool)]| b.last().is_none_or(|&(outer, holds)| outer && holds);
    for line in list.lines() {
        let dir = line.trim_end();
        if let Some(cond) = dir.strip_prefix("!#if ") {
            blocks.push((active(&blocks), evaluate(cond, true_tokens)));
        } else if dir == "!#else" {
            if let Some(block) = blocks.last_mut() {
                block.1 = !block.1;
            }
        } else if dir == "!#endif" {
            blocks.pop();
        } else if active(&blocks) {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    Cow::Owned(kept)
}

fn evaluate(condition: &str, true_tokens: &[&str]) -> bool {
    let tokens = tokenize(condition);
    let mut parser = Parser {
        tokens: &tokens,
        true_tokens,
        at: 0,
    };
    parser.or() && parser.at == tokens.len()
}

fn tokenize(condition: &str) -> Vec<&str> {
    let (mut tokens, mut rest) = (Vec::new(), condition.trim());
    while !rest.is_empty() {
        let len = if rest.starts_with("&&") || rest.starts_with("||") {
            2
        } else if rest.starts_with(['!', '(', ')']) {
            1
        } else {
            rest.find(|c: char| c.is_whitespace() || "!()&|".contains(c))
                .unwrap_or(rest.len())
                .max(1)
        };
        tokens.push(&rest[..len]);
        rest = rest[len..].trim_start();
    }
    tokens
}

struct Parser<'a> {
    tokens: &'a [&'a str],
    true_tokens: &'a [&'a str],
    at: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a str> {
        self.tokens.get(self.at).copied()
    }

    fn or(&mut self) -> bool {
        let mut val = self.and();
        while self.peek() == Some("||") {
            self.at += 1;
            val |= self.and();
        }
        val
    }

    fn and(&mut self) -> bool {
        let mut val = self.not();
        while self.peek() == Some("&&") {
            self.at += 1;
            val &= self.not();
        }
        val
    }

    fn not(&mut self) -> bool {
        match self.peek() {
            Some("!") => {
                self.at += 1;
                !self.not()
            }
            Some("(") => {
                self.at += 1;
                let val = self.or();
                if self.peek() == Some(")") {
                    self.at += 1;
                    val
                } else {
                    self.at = self.tokens.len() + 1;
                    false
                }
            }
            Some(tok) if !matches!(tok, ")" | "&&" | "||") => {
                self.at += 1;
                self.true_tokens.contains(&tok)
            }
            _ => {
                self.at = self.tokens.len() + 1;
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_ubo_keeps_on_chromium() {
        let list = "a\n!#if env_firefox\nfirefox\n!#else\nnot-firefox\n!#endif\n!#if !cap_html_filtering\nno-html\n!#endif\n\
                    !#if env_chromium && (ext_ublock || adguard)\nboth\n!#if env_safari\nnested-safari\n!#endif\n!#endif\nz\n";
        assert_eq!(preprocess(list), "a\nnot-firefox\nno-html\nboth\nz\n");
    }

    #[test]
    fn leaves_lists_without_directives_alone() {
        assert!(matches!(preprocess("a\n! comment\nb"), Cow::Borrowed(_)));
    }

    #[test]
    fn drops_malformed_conditions() {
        assert_eq!(preprocess("!#if (env_chromium\nx\n!#endif\ny\n"), "y\n");
        assert_eq!(preprocess("!#if env_chromium &&\nx\n!#endif\n"), "");
    }

    #[test]
    fn keeps_each_platforms_branch() {
        let list = "!#if env_mobile\nmobile\n!#endif\n!#if env_safari\nsafari\n!#else\nnot-safari\n!#endif\n";
        assert_eq!(preprocess(list), "not-safari\n");
        assert_eq!(
            preprocess_for(list, Platform::IosWebKit),
            "mobile\nsafari\n"
        );
        assert_eq!(
            preprocess_for(list, Platform::AndroidChromium),
            "mobile\nnot-safari\n"
        );
    }

    #[test]
    fn ffi_values_stay_stable() {
        assert_eq!(Platform::from_ffi(0), Platform::DesktopChromium);
        assert_eq!(Platform::from_ffi(2), Platform::IosWebKit);
        assert_eq!(Platform::from_ffi(3), Platform::AndroidChromium);
        assert_eq!(Platform::from_ffi(200), Platform::DesktopChromium);
    }
}
