//! Naming rules shared by space creation and editing.

pub fn name(input: &str) -> &str {
    match input.trim() {
        "" => "Untitled",
        name => name,
    }
}
