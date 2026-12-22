use std::cmp::Ordering;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use primerouter_update::{UpdatePhase, UpdateSnapshot};

/// Prune stale historical installer artifacts under `<updates_dir>/downloads`,
/// keeping the current version, at most 1 immediately previous version for
/// rollback, and any version currently targeted by an active or pending update.
pub fn prune_update_downloads(
    updates_dir: &Path,
    current_version: &str,
    snapshot: Option<&UpdateSnapshot>,
) {
    let Some(current) = parse_semver(current_version) else {
        return;
    };
    let downloads_dir = updates_dir.join("downloads");
    let entries = match fs::read_dir(&downloads_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!(
                path = %downloads_dir.display(),
                %error,
                "PrimeRouter could not inspect update downloads"
            );
            return;
        }
    };

    let loaded_snapshot = if snapshot.is_none() {
        read_update_snapshot(updates_dir)
    } else {
        None
    };
    let snapshot = snapshot.or(loaded_snapshot.as_ref());

    let active_update = snapshot.is_some_and(|state| {
        matches!(
            state.phase,
            UpdatePhase::Downloading
                | UpdatePhase::Verifying
                | UpdatePhase::ReadyToInstall
                | UpdatePhase::Installing
        )
    });

    let mut protected_versions = HashSet::new();
    protected_versions.insert(current_version.to_string());
    if let Some(state) = snapshot {
        if let Some(operation_id) = state.operation_id.as_deref()
            && let Some(version) = read_install_request_version(updates_dir, operation_id)
        {
            protected_versions.insert(version);
        }
        if let Some(resolution) = state.resolution.as_ref()
            && resolution.update_available
            && let Some(latest) = resolution.latest_version.as_deref()
        {
            protected_versions.insert(latest.to_string());
        }
    }

    let mut versioned: Vec<(SemVer, String, PathBuf)> = Vec::new();
    let mut unversioned: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                tracing::warn!(
                    path = %downloads_dir.display(),
                    %error,
                    "PrimeRouter could not read an update download entry"
                );
                continue;
            }
        };
        let path = entry.path();
        if let Some(name) = entry.file_name().to_str()
            && let Some(version) = parse_semver(name)
        {
            versioned.push((version, name.to_string(), path));
        } else {
            unversioned.push(path);
        }
    }

    let previous_version = versioned
        .iter()
        .filter(|(version, _, _)| version < &current)
        .max_by(|left, right| left.0.cmp(&right.0))
        .map(|(_, name, _)| name.clone());

    for (version, name, path) in versioned {
        let keep = version == current
            || previous_version.as_deref() == Some(name.as_str())
            || protected_versions.contains(&name)
            || (active_update && version > current);
        if keep {
            if !active_update && version <= current {
                prune_partial_files(&path);
            }
        } else {
            remove_path(&path);
        }
    }

    if !active_update {
        for path in unversioned {
            remove_path(&path);
        }
    }
}

fn read_update_snapshot(updates_dir: &Path) -> Option<UpdateSnapshot> {
    let path = updates_dir.join("state.json");
    let bytes = fs::read(&path).ok()?;
    serde_json::from_slice::<UpdateSnapshot>(&bytes).ok()
}

fn read_install_request_version(updates_dir: &Path, operation_id: &str) -> Option<String> {
    let path = updates_dir.join(format!("install-{operation_id}.json"));
    let bytes = fs::read(&path).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value
        .get("version")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

fn prune_partial_files(version_dir: &Path) {
    let Ok(entries) = fs::read_dir(version_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("part") {
            remove_path(&path);
        }
    }
}

fn remove_path(path: &Path) {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!(
                path = %path.display(),
                %error,
                "PrimeRouter could not inspect stale update download"
            );
            return;
        }
    };
    let result = if metadata.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    if let Err(error) = result
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(
            path = %path.display(),
            %error,
            "PrimeRouter could not prune stale update download"
        );
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
enum PreIdent {
    Numeric(u64),
    AlphaNumeric(String),
}

impl Ord for PreIdent {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(left), Self::Numeric(right)) => left.cmp(right),
            (Self::Numeric(_), Self::AlphaNumeric(_)) => Ordering::Less,
            (Self::AlphaNumeric(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::AlphaNumeric(left), Self::AlphaNumeric(right)) => left.cmp(right),
        }
    }
}

impl PartialOrd for PreIdent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Vec<PreIdent>,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let without_build = raw.split_once('+').map_or(raw, |(left, _)| left);
    let (core, pre_raw) = match without_build.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parse_numeric_part(parts.next()?)?;
    let minor = parse_numeric_part(parts.next()?)?;
    let patch = parse_numeric_part(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    let pre = match pre_raw {
        None => Vec::new(),
        Some("") => return None,
        Some(pre) => {
            let mut idents = Vec::new();
            for segment in pre.split('.') {
                if segment.is_empty() {
                    return None;
                }
                if segment.bytes().all(|byte| byte.is_ascii_digit()) {
                    idents.push(PreIdent::Numeric(segment.parse().ok()?));
                } else {
                    idents.push(PreIdent::AlphaNumeric(segment.to_string()));
                }
            }
            idents
        }
    };
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

fn parse_numeric_part(segment: &str) -> Option<u64> {
    if segment.is_empty() || !segment.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    segment.parse().ok()
}
