//! The feedback wire format is shared by the desktop and CLI. A report is always
//! a separate, explicit submission, independent of permission for usage events.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub kind: String,
    pub title: String,
    pub description: String,
    pub contact: Option<String>,
    pub install_id: Option<String>,
    pub watch: bool,
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub kind: String,
    pub bytes: u64,
}

#[derive(Deserialize)]
pub struct Created {
    pub id: String,
    pub name: String,
    pub upload_token: String,
    pub upload_urls: BTreeMap<String, String>,
    pub expires_at: String,
}

impl Report {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !matches!(self.kind.as_str(), "bug" | "slow" | "idea" | "other") {
            return Err("Choose a valid report kind.");
        }
        if self.title.trim().is_empty() || self.title.chars().count() > 67 {
            return Err("Enter a title of 1 to 67 characters.");
        }
        if self.description.trim().is_empty() || self.description.chars().count() > 4000 {
            return Err("Enter a description of 1 to 4,000 characters.");
        }
        if self
            .contact
            .as_ref()
            .is_some_and(|text| text.chars().count() > 200)
        {
            return Err("Contact details must be at most 200 characters.");
        }
        if self.attachments.len() > 8 {
            return Err("Attach up to 8 files.");
        }
        let mut names = HashSet::new();
        for file in &self.attachments {
            let limit = match file.kind.as_str() {
                "recording" => 100,
                "trace" => 50,
                "events" | "crash" | "other" => 10,
                _ => return Err("Unknown attachment kind."),
            };
            if !(1..=limit * 1_000_000).contains(&file.bytes) {
                return Err(
                    "Attachments must be nonempty and at most 100 MB for recordings, 50 MB for traces or 10 MB otherwise.",
                );
            }
            if file.name.len() > 80
                || !file
                    .name
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                || !file
                    .name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                || !names.insert(&file.name)
            {
                return Err(
                    "Use unique attachment names up to 80 characters with letters, digits, periods, underscores or hyphens.",
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_feedback_limits() {
        let mut report = Report {
            kind: "bug".into(),
            title: "🕵".repeat(67),
            description: "x".repeat(4000),
            contact: None,
            install_id: None,
            watch: false,
            attachments: vec![Attachment {
                name: "capture.mp4".into(),
                kind: "recording".into(),
                bytes: 100_000_000,
            }],
        };
        assert!(report.validate().is_ok());
        report.attachments[0].bytes += 1;
        assert!(report.validate().is_err());
        report.attachments[0].bytes = 1;
        report.attachments.push(report.attachments[0].clone());
        assert!(report.validate().is_err());
        report.attachments[1].name = "../outside".into();
        assert!(report.validate().is_err());
        report.attachments.clear();
        report.title.push('x');
        assert!(report.validate().is_err());
    }
}
