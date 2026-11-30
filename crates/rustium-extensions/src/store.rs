//! Install / enable / permission-grant bookkeeping for extensions.
//!
//! This is policy only: "enabled" means the user allowed it, not that it runs
//! (there is no extension runtime; see the crate docs).

use std::collections::{BTreeMap, BTreeSet};

use crate::manifest::{parse_manifest, Manifest};
use crate::tor::{tor_findings, TorFinding, TorLevel};

/// Browsing mode that decides which rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Ordinary browsing.
    Normal,
    /// Tor mode: stricter rules, extensions start off.
    Tor,
}

/// Why an operation was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The manifest was not valid enough to install.
    InvalidManifest,
    /// No such extension.
    Unknown,
    /// Tor mode forbids this extension or permission.
    RefusedInTor(Vec<TorFinding>),
    /// Tor mode needs the user to acknowledge these warnings first.
    NeedsAcknowledgement(Vec<TorFinding>),
    /// The permission is not listed in `optional_permissions`.
    NotOptional,
}

struct Entry {
    manifest: Manifest,
    enabled: bool,
    granted: BTreeSet<String>,
}

/// The set of installed extensions and what the user allowed.
pub struct Store {
    mode: Mode,
    items: BTreeMap<String, Entry>,
}

impl Default for Store {
    fn default() -> Self {
        Self::new()
    }
}

impl Store {
    /// An empty store in normal mode.
    pub fn new() -> Self {
        Store {
            mode: Mode::Normal,
            items: BTreeMap::new(),
        }
    }

    /// Current mode.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Installs (disabled) and returns the extension id: the Gecko id if the
    /// manifest has one, otherwise its name. Installing the same id again
    /// replaces it and drops its grants.
    pub fn install(&mut self, manifest_json: &str) -> Result<String, StoreError> {
        let m = parse_manifest(manifest_json)
            .manifest
            .ok_or(StoreError::InvalidManifest)?;
        let id = m.gecko_id.clone().unwrap_or_else(|| m.name.clone());
        self.items.insert(
            id.clone(),
            Entry {
                manifest: m,
                enabled: false,
                granted: BTreeSet::new(),
            },
        );
        Ok(id)
    }

    /// Removes an extension.
    pub fn uninstall(&mut self, id: &str) -> Result<(), StoreError> {
        self.items.remove(id).map(|_| ()).ok_or(StoreError::Unknown)
    }

    /// Ids of installed extensions.
    pub fn ids(&self) -> Vec<&str> {
        self.items.keys().map(String::as_str).collect()
    }

    /// Enables an extension. In Tor mode, refused findings block it, and every
    /// warning's subject must appear in `acknowledged`.
    pub fn enable(&mut self, id: &str, acknowledged: &[&str]) -> Result<(), StoreError> {
        let mode = self.mode;
        let e = self.items.get_mut(id).ok_or(StoreError::Unknown)?;
        if mode == Mode::Tor {
            // Optional permissions are checked when granted, not here.
            let mut required = e.manifest.clone();
            required.optional_permissions.clear();
            let f = tor_findings(&required);
            let refused: Vec<_> = f
                .iter()
                .filter(|x| x.level == TorLevel::Refuse)
                .cloned()
                .collect();
            if !refused.is_empty() {
                return Err(StoreError::RefusedInTor(refused));
            }
            let missing: Vec<_> = f
                .into_iter()
                .filter(|x| !acknowledged.contains(&x.subject.as_str()))
                .collect();
            if !missing.is_empty() {
                return Err(StoreError::NeedsAcknowledgement(missing));
            }
        }
        e.enabled = true;
        Ok(())
    }

    /// Disables an extension.
    pub fn disable(&mut self, id: &str) -> Result<(), StoreError> {
        self.items.get_mut(id).ok_or(StoreError::Unknown)?.enabled = false;
        Ok(())
    }

    /// Whether the user has enabled it.
    pub fn is_enabled(&self, id: &str) -> bool {
        self.items.get(id).is_some_and(|e| e.enabled)
    }

    /// Switches mode. Entering Tor mode disables every extension (the user
    /// re-enables the ones they want); returns how many were disabled.
    /// Optional grants are also cleared when entering Tor mode.
    pub fn set_mode(&mut self, mode: Mode) -> usize {
        let mut n = 0;
        if mode == Mode::Tor && self.mode != Mode::Tor {
            for e in self.items.values_mut() {
                if e.enabled {
                    n += 1;
                }
                e.enabled = false;
                e.granted.clear();
            }
        }
        self.mode = mode;
        n
    }

    /// Grants an optional permission. Only permissions the manifest lists as
    /// optional can be granted; Tor mode refuses the traffic-bypassing ones.
    pub fn grant_optional(&mut self, id: &str, perm: &str) -> Result<(), StoreError> {
        let mode = self.mode;
        let e = self.items.get_mut(id).ok_or(StoreError::Unknown)?;
        if !e.manifest.optional_permissions.iter().any(|p| p == perm) {
            return Err(StoreError::NotOptional);
        }
        if mode == Mode::Tor {
            let mut probe = e.manifest.clone();
            probe.permissions = vec![perm.to_string()];
            probe.optional_permissions.clear();
            probe.host_permissions.clear();
            probe.content_script_matches.clear();
            let refused: Vec<_> = tor_findings(&probe)
                .into_iter()
                .filter(|x| x.level == TorLevel::Refuse)
                .collect();
            if !refused.is_empty() {
                return Err(StoreError::RefusedInTor(refused));
            }
        }
        e.granted.insert(perm.to_string());
        Ok(())
    }

    /// Whether the extension currently holds `perm`: it must be enabled, and
    /// the permission required by the manifest or granted by the user.
    pub fn has_permission(&self, id: &str, perm: &str) -> bool {
        self.items.get(id).is_some_and(|e| {
            e.enabled
                && (e.manifest.permissions.iter().any(|p| p == perm) || e.granted.contains(perm))
        })
    }
}
