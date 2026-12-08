use serde::Serialize;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Error {
    /// The server refused: bad SQL, wrong password, a lock conflict. The
    /// message carries the server's detail and hint when it gave them.
    #[error("{message}")]
    Server { sqlstate: String, message: String },

    /// The server could not be reached, or the connection broke
    #[error("{message}")]
    Network { message: String },

    /// The client gave up: a malformed reply, a value it cannot decode
    #[error("{message}")]
    Client { message: String },

    /// The connection was closed
    #[error("the connection is closed")]
    Closed,
}

impl Error {
    pub(crate) fn client(message: impl Into<String>) -> Self {
        Error::Client { message: message.into() }
    }
}

impl From<postgres::Error> for Error {
    fn from(e: postgres::Error) -> Self {
        if let Some(db) = e.as_db_error() {
            let mut message = db.message().to_string();
            if let Some(detail) = db.detail() {
                message.push_str(&format!("\nDetail: {detail}"));
            }
            if let Some(hint) = db.hint() {
                message.push_str(&format!("\nHint: {hint}"));
            }
            return Error::Server { sqlstate: db.code().code().to_string(), message };
        }
        if e.is_closed() {
            return Error::Closed;
        }
        // The client's own errors say what failed, and the cause says why
        let message = match std::error::Error::source(&e) {
            Some(cause) => format!("{e}: {cause}"),
            None => e.to_string(),
        };
        let io = std::error::Error::source(&e).is_some_and(|c| c.is::<std::io::Error>());
        if io || message.contains("timed out") {
            Error::Network { message }
        } else {
            Error::Client { message }
        }
    }
}
