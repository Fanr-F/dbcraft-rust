use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionKind {
    Sqlite,
    Mysql,
    Mssql,
}

impl ConnectionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sqlite => "SQLite",
            Self::Mysql => "MySQL",
            Self::Mssql => "MSSQL",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionProfile {
    pub id: u64,
    pub name: String,
    pub kind: ConnectionKind,
    /// A file path for SQLite, `host:port` for servers.
    pub target: String,
    /// SQL Server named instance, e.g. `SQLEXPRESS`.
    #[serde(default)]
    pub instance: Option<String>,
    /// DPAPI-protected password, stored only on this machine/user.
    #[serde(default)]
    pub encrypted_password: Option<String>,
    #[serde(default)]
    pub production: bool,
    /// Reference-compatible environment tag: `dev`, `test` or `prod`.
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub database: Option<String>,
    /// Whether a server connection must use TLS.
    #[serde(default)]
    pub tls: bool,
    /// Optional object-tree group name.
    #[serde(default)]
    pub group: Option<String>,
    /// Whether the connection rejects write operations / edits in the UI.
    #[serde(default)]
    pub read_only: bool,
    /// Optional friendly server name shown in the tree subtitle.
    #[serde(default)]
    pub server_name: Option<String>,
    /// Per-connection "show system objects" tree toggle.
    #[serde(default)]
    pub show_system_objects: Option<bool>,
    /// Milliseconds since the Unix epoch for the last opened tab.
    #[serde(default)]
    pub last_used: u64,
}

impl ConnectionProfile {
    pub fn is_demo(&self) -> bool {
        self.name == "演示数据库"
    }
}

/// The portable part of a connection profile. IDs are intentionally left out
/// so importing several files cannot collide.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionExport {
    pub name: String,
    pub kind: ConnectionKind,
    pub target: String,
    #[serde(default)]
    pub instance: Option<String>,
    #[serde(default)]
    pub production: bool,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub database: Option<String>,
    #[serde(default)]
    pub tls: bool,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub server_name: Option<String>,
    #[serde(default)]
    pub show_system_objects: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportSummary {
    pub added: usize,
    pub skipped: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ConnectionStore {
    connections: Vec<ConnectionProfile>,
    next_id: u64,
}

impl ConnectionStore {
    pub fn add(
        &mut self,
        name: impl Into<String>,
        kind: ConnectionKind,
        target: impl Into<String>,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.connections.push(ConnectionProfile {
            id,
            name: name.into(),
            kind,
            target: target.into(),
            instance: None,
            encrypted_password: None,
            production: false,
            environment: None,
            user: None,
            database: None,
            tls: false,
            group: None,
            read_only: false,
            server_name: None,
            show_system_objects: None,
            last_used: 0,
        });
        id
    }

    pub fn mark_used(&mut self, id: u64, at: u64) {
        if let Some(profile) = self.get_mut(id) {
            profile.last_used = at;
        }
    }

    pub fn remove(&mut self, id: u64) -> Option<ConnectionProfile> {
        let index = self.connections.iter().position(|item| item.id == id)?;
        Some(self.connections.remove(index))
    }

    pub fn get(&self, id: u64) -> Option<&ConnectionProfile> {
        self.connections.iter().find(|item| item.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut ConnectionProfile> {
        self.connections.iter_mut().find(|item| item.id == id)
    }

    pub fn list(&self) -> &[ConnectionProfile] {
        &self.connections
    }

    pub fn is_empty(&self) -> bool {
        self.connections.is_empty()
    }

    /// Finds a connection pointing at the same target, to avoid duplicates.
    pub fn find_by_target(&self, target: &str) -> Option<&ConnectionProfile> {
        self.connections
            .iter()
            .find(|item| item.target.eq_ignore_ascii_case(target))
    }

    fn export_entry(profile: &ConnectionProfile) -> ConnectionExport {
        ConnectionExport {
            name: profile.name.clone(),
            kind: profile.kind,
            target: profile.target.clone(),
            instance: profile.instance.clone(),
            production: profile.production,
            environment: profile.environment.clone(),
            user: profile.user.clone(),
            database: profile.database.clone(),
            tls: profile.tls,
            group: profile.group.clone(),
            read_only: profile.read_only,
            server_name: profile.server_name.clone(),
            show_system_objects: profile.show_system_objects,
        }
    }

    /// Serializes connection settings without passwords (there are none for
    /// SQLite) or local IDs.
    pub fn export_json(&self) -> Result<String, serde_json::Error> {
        let items: Vec<ConnectionExport> = self
            .connections
            .iter()
            .map(Self::export_entry)
            .collect();
        serde_json::to_string_pretty(&items)
    }

    /// Serializes a single connection's portable settings, or `None` when the
    /// connection no longer exists.
    pub fn export_connection_json(&self, id: u64) -> Result<Option<String>, serde_json::Error> {
        let Some(profile) = self.get(id) else {
            return Ok(None);
        };
        let items = [Self::export_entry(profile)];
        serde_json::to_string_pretty(&items).map(Some)
    }

    /// Imports exported profiles, skipping duplicates by name + target.
    pub fn import_json(&mut self, json: &str) -> Result<ImportSummary, serde_json::Error> {
        let items: Vec<ConnectionExport> = serde_json::from_str(json)?;
        let mut summary = ImportSummary::default();
        for item in items {
            if self.connections.iter().any(|profile| {
                profile.name == item.name && profile.target.eq_ignore_ascii_case(&item.target)
            }) {
                summary.skipped += 1;
                continue;
            }
            let id = self.add(item.name, item.kind, item.target);
            if let Some(profile) = self.get_mut(id) {
                profile.production = item.production;
                profile.environment = item.environment;
                profile.instance = item.instance;
                profile.read_only = item.read_only;
                profile.server_name = item.server_name;
                profile.show_system_objects = item.show_system_objects;
                profile.user = item.user;
                profile.database = item.database;
                profile.tls = item.tls;
                profile.group = item.group;
            }
            summary.added += 1;
        }
        Ok(summary)
    }

    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        serde_json::from_slice(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        Self::load(path).unwrap_or_default()
    }

    pub fn save(&self, path: impl AsRef<Path>) -> io::Result<()> {
        if let Some(parent) = path.as_ref().parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        fs::write(path, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_and_finds_connections() {
        let mut store = ConnectionStore::default();
        let id = store.add("demo", ConnectionKind::Sqlite, "demo.db");
        assert_eq!(store.get(id).unwrap().name, "demo");
        assert_eq!(store.find_by_target("DEMO.DB").unwrap().id, id);
        assert!(store.remove(id).is_some());
        assert!(store.list().is_empty());
    }

    #[test]
    fn records_last_used_time() {
        let mut store = ConnectionStore::default();
        let id = store.add("demo", ConnectionKind::Sqlite, "demo.db");
        store.mark_used(id, 42);
        assert_eq!(store.get(id).unwrap().last_used, 42);
    }

    #[test]
    fn exports_and_imports_profiles_without_ids() {
        let mut source = ConnectionStore::default();
        let id = source.add("demo", ConnectionKind::Sqlite, "demo.db");
        source.get_mut(id).unwrap().production = true;
        source.get_mut(id).unwrap().tls = true;
        source.get_mut(id).unwrap().group = Some("本地".into());
        source.get_mut(id).unwrap().instance = Some("SQLEXPRESS".into());
        source.get_mut(id).unwrap().read_only = true;
        source.get_mut(id).unwrap().server_name = Some("主库".into());
        source.get_mut(id).unwrap().show_system_objects = Some(true);
        source.get_mut(id).unwrap().encrypted_password = Some("deadbeef".into());
        let json = source.export_json().unwrap();
        assert!(!json.contains("\"id\""));
        assert!(!json.contains("encrypted_password"));
        assert!(!json.contains("deadbeef"));

        let mut target = ConnectionStore::default();
        let summary = target.import_json(&json).unwrap();
        assert_eq!(summary.added, 1);
        assert_eq!(target.list()[0].name, "demo");
        assert!(target.list()[0].production);
        assert!(target.list()[0].tls);
        assert_eq!(target.list()[0].group.as_deref(), Some("本地"));
        assert_eq!(target.list()[0].instance.as_deref(), Some("SQLEXPRESS"));
        assert!(target.list()[0].read_only);
        assert_eq!(target.list()[0].server_name.as_deref(), Some("主库"));
        assert_eq!(target.list()[0].show_system_objects, Some(true));
        assert!(target.list()[0].encrypted_password.is_none());

        let summary = target.import_json(&json).unwrap();
        assert_eq!(summary.skipped, 1);
        assert_eq!(target.list().len(), 1);
    }
}
