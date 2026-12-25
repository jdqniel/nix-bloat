//! Parsing of store path names: `<store dir>/<hash>-<pname>-<version>[-<output>]`.

const HASH_LEN: usize = 32;

/// Derivation outputs that Nix appends to the store path name.
const OUTPUTS: [&str; 12] = [
    "bin", "data", "debug", "dev", "devdoc", "devman", "doc", "info", "lib", "man", "out", "static",
];

/// The last component of a store path, hash included.
pub fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The name of a store path without its directory and hash.
pub fn store_name(path: &str) -> &str {
    let base = base_name(path);
    match base.split_at_checked(HASH_LEN) {
        Some((_, rest)) => rest.strip_prefix('-').unwrap_or(base),
        None => base,
    }
}

/// Splits a name into package name and version, using the rule of Nix's own
/// `builtins.parseDrvName`: the version starts after the first dash that is
/// not followed by a letter. A trailing output name is dropped.
pub fn split(name: &str) -> (&str, &str) {
    let version_dash = name.match_indices('-').map(|(i, _)| i).find(|&i| {
        name[i + 1..]
            .chars()
            .next()
            .is_some_and(|c| !c.is_alphabetic())
    });
    let Some(dash) = version_dash else {
        return (name, "");
    };
    let version = &name[dash + 1..];
    let version = match version.rsplit_once('-') {
        Some((rest, output)) if OUTPUTS.contains(&output) => rest,
        _ => version,
    };
    (&name[..dash], version)
}

/// A name without its output: `jq-1.8.1-bin` becomes `jq-1.8.1`.
pub fn without_output(name: &str) -> &str {
    match split(name) {
        (_, "") => name,
        (pname, version) => &name[..pname.len() + 1 + version.len()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_directory_and_hash() {
        let path = "/nix/store/033qpwfhy6qky2lqphswxh5858kxfhli-jaq-2.3.0";
        assert_eq!(store_name(path), "jaq-2.3.0");
        assert_eq!(base_name(path), &path["/nix/store/".len()..]);
    }

    #[test]
    fn keeps_names_that_have_no_hash() {
        assert_eq!(store_name("short"), "short");
    }

    #[test]
    fn splits_like_parse_drv_name() {
        assert_eq!(split("ffmpeg-7.1.1"), ("ffmpeg", "7.1.1"));
        assert_eq!(
            split("python3.13-numpy-2.3.4"),
            ("python3.13-numpy", "2.3.4")
        );
        assert_eq!(
            split("foo-0-unstable-2025-01-02"),
            ("foo", "0-unstable-2025-01-02")
        );
        assert_eq!(split("system-path"), ("system-path", ""));
        assert_eq!(split("trailing-"), ("trailing-", ""));
    }

    #[test]
    fn drops_only_real_outputs() {
        assert_eq!(split("jq-1.8.1-bin"), ("jq", "1.8.1"));
        assert_eq!(split("python3-3.13.9-env"), ("python3", "3.13.9-env"));
        assert_eq!(without_output("jq-1.8.1-man"), "jq-1.8.1");
        assert_eq!(without_output("cargo-bin"), "cargo-bin");
    }
}
