//! Naming rules shared by space creation and editing.

pub fn name(input: &str) -> &str {
    match input.trim() {
        "" => "Untitled",
        name => name,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn space_names_trim_outer_whitespace_and_fall_back_when_empty() {
        assert_eq!(super::name("  Work notes  "), "Work notes");
        assert_eq!(super::name(" \t\n"), "Untitled");
    }
}
