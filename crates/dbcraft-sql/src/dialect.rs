use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Dialect {
    Sqlite,
    MySql,
    MariaDb,
    MsSql,
}

impl Dialect {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sqlite => "SQLite",
            Self::MySql => "MySQL",
            Self::MariaDb => "MariaDB",
            Self::MsSql => "SQL Server",
        }
    }

    pub fn is_mysql_family(self) -> bool {
        matches!(self, Self::MySql | Self::MariaDb)
    }

    pub fn is_mssql(self) -> bool {
        matches!(self, Self::MsSql)
    }

    /// `true` when the dialect understands the client-side `DELIMITER` command.
    pub fn supports_delimiter_command(self) -> bool {
        self.is_mysql_family()
    }

    /// `true` when `GO` on its own line separates batches.
    pub fn supports_go_batches(self) -> bool {
        self.is_mssql()
    }
}
