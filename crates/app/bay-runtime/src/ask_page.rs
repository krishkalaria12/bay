//! Ask on Page (components/ask/askPage.ts): a question about the page in front of the person, answered by the Mac's
//! on-device model from the page's title, address and text. Nothing leaves the Mac. A tab's card: its question, and the
//! answer, or that the page is being read, or that the model couldn't answer.

/// The page's own words, as it shows them; scripts and hidden text left out by innerText. The model reads a long page
/// a part at a time, five parts at most. The page answers with `post("result", json)`.
pub const READ_TEXT: &str = r#"(() => { let text = ""; try { text = ((document.body && document.body.innerText) || "").slice(0, 45000); } catch {} post("result", JSON.stringify(text)); })()"#;

pub const PLACEHOLDER: &str = "Ask about this page";
pub const READING: &str = "Reading the page\u{2026}";
pub const FAILED: &str = "Apple Intelligence couldn\u{2019}t answer that about this page.";
pub const FOOTER: &str = "Apple Intelligence answers here. The page stays on this Mac.";

/// A tab's card (AskState): closed by default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AskState {
    pub open: bool,
    pub document: Option<(u64, u64)>,
    pub question: String,
    pub answer: Option<String>,
    pub asking: bool,
    pub failed: bool,
}

impl AskState {
    /// Starts asking `question`: the trimmed question to send, or None when there's nothing to ask.
    pub fn ask(&mut self, question: &str, document: (u64, u64)) -> Option<String> {
        let asked = question.trim();
        if asked.is_empty() {
            return None;
        }
        self.document = Some(document);
        self.question = asked.to_owned();
        self.asking = true;
        self.answer = None;
        self.failed = false;
        Some(self.question.clone())
    }

    /// The model's answer to `asked`, unless the question changed meanwhile; none (or an empty one) is a failure.
    pub fn answered(&mut self, asked: &str, document: (u64, u64), answer: Option<String>) {
        if self.document != Some(document) || self.question != asked {
            return;
        }
        let answer = answer.filter(|a| !a.trim().is_empty());
        self.asking = false;
        self.failed = answer.is_none();
        self.answer = answer;
    }

    /// What the card shows under the question, and whether it's the answer (in the primary colour). None: the footer.
    pub fn body(&self) -> Option<(&str, bool)> {
        if self.asking {
            Some((READING, false))
        } else if self.failed {
            Some((FAILED, false))
        } else {
            self.answer.as_deref().map(|a| (a, true))
        }
    }
}

/// Whether a page can be asked about: a web page (not one of the app's own), with the model available now.
pub fn can_ask(url: &str, internal: bool, model_status: &str) -> bool {
    !url.is_empty() && !internal && model_status == "available"
}

/// The text a page gave READ_TEXT, as evaluate answers it (JSON); empty when it gave none.
pub fn page_text(answer: Option<&str>) -> String {
    answer
        .and_then(|a| serde_json::from_str::<String>(a).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_reads_then_answers_or_fails() {
        let mut s = AskState {
            open: true,
            ..Default::default()
        };
        assert_eq!(s.body(), None);
        assert_eq!(s.ask("   ", (1, 1)), None);
        assert_eq!(
            s.ask("  What is it?  ", (1, 1)).as_deref(),
            Some("What is it?")
        );
        assert_eq!(s.body(), Some((READING, false)));
        s.answered("What is it?", (1, 1), Some("A report.".into()));
        assert_eq!(s.body(), Some(("A report.", true)));
        s.ask("And then?", (1, 1));
        s.answered("And then?", (1, 1), None);
        assert_eq!(s.body(), Some((FAILED, false)));
    }

    #[test]
    fn an_answer_to_an_old_question_is_dropped() {
        let mut s = AskState::default();
        s.ask("first", (1, 1));
        s.ask("second", (1, 1));
        s.answered("first", (1, 1), Some("old".into()));
        assert!(s.asking);
        assert_eq!(s.answer, None);
    }

    #[test]
    fn navigation_cancels_an_answer_even_for_the_same_question() {
        let mut s = AskState::default();
        s.ask("what?", (1, 1));
        s.ask("what?", (1, 2));
        s.answered("what?", (1, 1), Some("old".into()));
        assert!(s.asking);
        assert_eq!(s.answer, None);
    }

    #[test]
    fn only_web_pages_with_the_model_on_are_asked_about() {
        assert!(can_ask("https://a.example/", false, "available"));
        assert!(!can_ask("", false, "available"));
        assert!(!can_ask("bay://settings", true, "available"));
        assert!(!can_ask("https://a.example/", false, "off"));
        assert_eq!(page_text(Some("\"Hello\"")), "Hello");
        assert_eq!(page_text(Some("null")), "");
        assert_eq!(page_text(None), "");
    }
}
