//! Offline release tool. Build first, then run the reviewed binary on the
//! signing machine. No key or plugin content is passed through Cargo.
use std::{env, error::Error, fs, io::Read, path::Path};

use bay_plugins::{
    files,
    release::{self, Key},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn seed(path: &Path) -> Result<[u8; 32]> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() != 32 {
        return Err("Expected a regular file containing a raw 32-byte Ed25519 seed".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o077 != 0 || metadata.nlink() != 1 {
            return Err("The seed must be private to its owner and have no other links".into());
        }
    }
    let mut bytes = [0; 32];
    fs::File::open(path)?.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if let [command, path] = args.as_slice()
        && command == "public-key"
    {
        print!("{}", release::public_key(&seed(Path::new(path))?));
        return Ok(());
    }
    let [
        command,
        secret,
        pin,
        publisher,
        source,
        output,
        requirement,
        version,
        platforms,
        url,
    ] = args.as_slice()
    else {
        return Err("Use public-key SEED or sign SEED PIN PUBLISHER SOURCE NEW_OUTPUT BAY_REQUIREMENT BAY_VERSION PLATFORMS URL".into());
    };
    if command != "sign" {
        return Err("Unknown release command".into());
    }
    let source = fs::canonicalize(source)?;
    let secret = Path::new(secret);
    if fs::canonicalize(secret)?.starts_with(&source) {
        return Err("Keep the private signing key outside the packaged folder".into());
    }
    let public = fs::read_to_string(pin)?;
    let seed = seed(secret)?;
    if release::public_key(&seed) != public.trim() {
        return Err("Signing seed does not match the reviewed publisher key".into());
    }
    let expected = files::check_package(&source).map_err(|e| e.0)?;
    let id = &expected.manifest.id;
    let platforms: Vec<_> = platforms.split(',').collect();
    let (metadata, payload) =
        release::sign(&source, publisher, &seed, requirement, &platforms, url)?;
    let key = Key {
        publisher,
        public_key: public.trim(),
        revoked: false,
    };
    let scratch = tempfile::tempdir()?;
    for platform in platforms {
        let verified = release::verify(
            &metadata,
            std::slice::from_ref(&key),
            id,
            publisher,
            version,
            platform,
        )?;
        let extracted = verified.extract(&payload, scratch.path())?;
        if files::check_package(extracted.path()).map_err(|e| e.0)? != expected {
            return Err("Signed package differs from the reviewed source".into());
        }
    }
    // Never replace an existing release. Metadata goes last so an incomplete
    // write leaves no usable release descriptor.
    let output = Path::new(output);
    fs::create_dir(output)?;
    fs::write(output.join(format!("{id}.bayplugin")), payload)?;
    fs::write(output.join(format!("{id}.json")), metadata)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_seeds_and_linked_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("seed");
        fs::write(&path, [0; 31]).unwrap();
        assert!(seed(&path).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            fs::write(&path, [0; 32]).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(seed(&path).is_err());
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            assert!(seed(&path).is_ok());
            let link = dir.path().join("alias");
            symlink(&path, &link).unwrap();
            assert!(seed(&link).is_err());
            fs::hard_link(&path, dir.path().join("hard")).unwrap();
            assert!(seed(&path).is_err());
        }
    }
}
