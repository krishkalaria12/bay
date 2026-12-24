//! What ships has no dev harness: with default features neither the Mac app nor the library Windows and Linux link
//! uses bay-dev (bay-app's `harness` feature turns it on).

use std::path::Path;
use std::process::Command;

pub fn check(repo: &Path) -> Result<(), String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    for package in ["bay-app", "bay-desktop-app"] {
        let output = Command::new(&cargo)
            .args(["tree", "--locked", "--edges", "normal", "--prefix", "none"])
            .args(["--package", package])
            .current_dir(repo)
            .output()
            .map_err(|error| format!("couldn't run cargo tree: {error}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        if uses_harness(&String::from_utf8_lossy(&output.stdout)) {
            return Err(format!(
                "harness: {package} uses bay-dev with its default features; keep it behind bay-app's `harness`"
            ));
        }
    }
    println!("harness: off by default");
    Ok(())
}

fn uses_harness(tree: &str) -> bool {
    tree.lines().any(|line| line.starts_with("bay-dev "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_harness_is_found_by_its_crate() {
        assert!(uses_harness("bay-app v0.1.0 (/x)\nbay-dev v0.1.0 (/x)\n"));
        assert!(!uses_harness("bay-app v0.1.0 (/x)\nbay-device v1.0.0\n"));
    }
}
