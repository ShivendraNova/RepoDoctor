#![forbid(unsafe_code)]
use std::{
    env,
    process::{Command, ExitCode},
};

fn inspect(index: &[u8]) -> Vec<String> {
    let mut issues = Vec::new();
    let mut readme = false;
    let mut ignore = false;
    for raw in index.split(|&b| b == 0).filter(|s| !s.is_empty()) {
        let path = String::from_utf8_lossy(raw);
        let lower = path.to_ascii_lowercase();
        readme |= matches!(
            lower.as_str(),
            "readme" | "readme.md" | "readme.rst" | "readme.txt"
        );
        ignore |= lower == ".gitignore";
        let mut parts = lower.rsplit('/');
        let name = parts.next().unwrap_or_default();
        let reason = if (name == ".env" || name.starts_with(".env."))
            && !matches!(name, ".env.example" | ".env.sample" | ".env.template")
        {
            "Tracked environment file"
        } else if matches!(name, "id_rsa" | "id_ed25519")
            || name.ends_with(".pfx")
            || name.ends_with(".p12")
            || name.ends_with(".key")
        {
            "Review possible key material"
        } else if parts
            .into_iter()
            .any(|p| matches!(p, "node_modules" | "target" | "__pycache__"))
            || matches!(name, ".ds_store" | "thumbs.db")
        {
            "Generated file"
        } else {
            continue;
        };
        issues.push(format!("{reason}: {path:?}"));
    }
    if !readme {
        issues.push("Missing root README".into())
    }
    if !ignore {
        issues.push("Missing root .gitignore".into())
    }
    issues
}
fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let dir = args.next().unwrap_or_else(|| ".".into());
    let help = dir == "--help" || dir == "-h";
    if help || args.next().is_some() {
        println!(
            "Usage: repodoctor [DIRECTORY]\nReview the Git index for common publishing mistakes."
        );
        return if help {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(2)
        };
    }
    let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["ls-files", "--cached", "--full-name", "-z", ":/"])
        .output()
    else {
        eprintln!("Could not start Git. Check your PATH.");
        return ExitCode::from(2);
    };
    if !output.status.success() {
        eprintln!("Cannot list tracked files. Check the directory and Git permissions.");
        return ExitCode::from(2);
    }
    let issues = inspect(&output.stdout);
    for issue in &issues {
        println!("{issue}")
    }
    println!("{} finding(s)", issues.len());
    ExitCode::from(u8::from(!issues.is_empty()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clean() {
        assert!(inspect(b"README.md\0.gitignore\0api/.env.example\0src/main.rs\0").is_empty())
    }
    #[test]
    fn nested_docs() {
        assert_eq!(inspect(b"docs/README.md\0docs/.gitignore").len(), 2)
    }
    #[test]
    fn risky_names() {
        assert_eq!(
            inspect(b"README\0.gitignore\0api/.env.local\0.env\0dev.PFX\0keys/id_ed25519").len(),
            4
        )
    }
    #[test]
    fn generated() {
        assert_eq!(
            inspect(b"README.rst\0.gitignore\0app/target/file\0node_modules/a\0retarget/file")
                .len(),
            2
        )
    }
    #[test]
    fn escape_paths() {
        assert!(!inspect(b"bad\nname.key")[0].contains('\n'))
    }
}
