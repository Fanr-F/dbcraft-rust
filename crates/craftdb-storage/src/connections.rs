use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionKind {
    Sqlite,
}

impl ConnectionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sqlite => "SQLite",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionProfile {
    pub id: u64,
    pub name: String,
    pub kind: ConnectionKind,
    /// A file path for SQLite, later `host:port` for servers.
    pub target: String,
    #[serde(default)]
    pub production: bool,
}

impl ConnectionProfile {
    pub fn is_demo(&self) -> bool {
        self.name == "演示数据库"
    }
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
            production: false,
        });
        id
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
}
