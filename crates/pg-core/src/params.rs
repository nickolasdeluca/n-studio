use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Whether the connection is encrypted, and whether the server must prove
/// who it is. The names and meanings are libpq's.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SslMode {
    /// Never encrypted
    Disable,
    /// Encrypted when the server offers it, without checking its certificate
    #[default]
    Prefer,
    /// Always encrypted, without checking the certificate
    Require,
    /// Always encrypted, with a certificate the system trusts, for this host
    VerifyFull,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectParams {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    pub ssl_mode: SslMode,
}

/// How long connecting may take before it is given up
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

impl ConnectParams {
    /// A server to test against, from `PG_HOST`, `PG_PORT`, `PG_DB`,
    /// `PG_USER`, `PG_PASS` and `PG_SSLMODE`; none without `PG_DB`
    pub fn from_env() -> Option<Self> {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        Some(Self {
            database: var("PG_DB")?,
            host: var("PG_HOST").unwrap_or_else(|| "localhost".into()),
            port: var("PG_PORT").and_then(|p| p.parse().ok()).unwrap_or(5432),
            user: var("PG_USER").unwrap_or_else(|| "postgres".into()),
            password: var("PG_PASS").unwrap_or_default(),
            ssl_mode: match var("PG_SSLMODE").as_deref() {
                Some("disable") => SslMode::Disable,
                Some("require") => SslMode::Require,
                Some("verify-full") => SslMode::VerifyFull,
                _ => SslMode::Prefer,
            },
        })
    }

    pub(crate) fn config(&self) -> postgres::Config {
        let mut config = postgres::Config::new();
        config
            .host(&self.host)
            .port(self.port)
            .dbname(&self.database)
            .user(&self.user)
            .password(&self.password)
            .application_name("N Studio")
            .connect_timeout(CONNECT_TIMEOUT)
            .ssl_mode(match self.ssl_mode {
                SslMode::Disable => postgres::config::SslMode::Disable,
                SslMode::Prefer => postgres::config::SslMode::Prefer,
                SslMode::Require | SslMode::VerifyFull => postgres::config::SslMode::Require,
            });
        config
    }
}
