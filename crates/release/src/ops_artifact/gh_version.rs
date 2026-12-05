//! Shared contract for the GitHub CLI used by release acquisition and deployment.

pub(super) const LIMIT: u64 = 4096;

pub(super) fn admitted(bytes: &[u8]) -> bool {
    if bytes.len() as u64 > LIMIT || bytes.contains(&0) {
        return false;
    }
    let Some(first) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.lines().next())
    else {
        return false;
    };
    first == "gh version 2.102.0" || first.starts_with("gh version 2.102.0 (")
}

#[cfg(test)]
pub(super) fn invalid_responses() -> [Vec<u8>; 2] {
    let first = b"gh version 2.102.0 (fixture)\n";
    let mut oversized = first.to_vec();
    oversized.resize(LIMIT as usize + 1, b'x');
    let mut nul = first.to_vec();
    nul.push(0);
    [nul, oversized]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_release_path_requires_the_same_bounded_version_response() {
        let valid = b"gh version 2.102.0 (2026-09-17)\n";
        assert!(admitted(valid));
        assert!(admitted(b"gh version 2.102.0"));
        assert!(!admitted(b"gh version 2.102.1"));
        let mut text = valid.to_vec();
        text.resize(LIMIT as usize, b'x');
        assert!(admitted(&text));
        text.push(b'x');
        assert!(!admitted(&text));
        text.truncate(valid.len());
        text.push(0);
        assert!(!admitted(&text));
        *text.last_mut().unwrap() = 255;
        assert!(!admitted(&text));
    }
}
