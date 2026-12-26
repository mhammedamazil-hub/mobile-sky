//! Strongly-typed identifiers. Each is a `Uuid` wrapper that serializes as a
//! string and parses from a string, so messages and the database agree on the
//! textual form. A macro keeps the boilerplate tiny.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

macro_rules! id_type {
    ($(($name:ident, $prefix:literal),)*) => {
        $(
            #[doc = concat!("Identifier for a ", stringify!($name), " entity.")]
            #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
            pub struct $name(pub Uuid);

            impl $name {
                /// Generate a fresh, random identifier.
                pub fn new() -> Self {
                    Self(Uuid::new_v4())
                }

                /// The raw `Uuid`.
                pub fn uuid(&self) -> Uuid {
                    self.0
                }

                /// The string form used on the wire and in the database.
                pub fn as_str(&self) -> String {
                    self.0.to_string()
                }
            }

            impl Default for $name {
                fn default() -> Self {
                    Self::new()
                }
            }

            impl fmt::Display for $name {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    write!(f, "{}", self.0)
                }
            }

            impl FromStr for $name {
                type Err = uuid::Error;
                fn from_str(s: &str) -> Result<Self, Self::Err> {
                    Ok(Self(Uuid::parse_str(s)?))
                }
            }

            impl Serialize for $name {
                fn serialize<S: Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
                    ser.serialize_str(&self.0.to_string())
                }
            }

            impl<'de> Deserialize<'de> for $name {
                fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
                    let s = String::deserialize(de)?;
                    Uuid::parse_str(&s)
                        .map(Self)
                        .map_err(serde::de::Error::custom)
                }
            }
        )*
    };
}

id_type!(
    (ProjectId, "project"),
    (SessionId, "session"),
    (MessageId, "message"),
    (BlockId, "block"),
    (RunId, "run"),
    (ApprovalId, "approval"),
    (CheckpointId, "checkpoint"),
    (CallId, "call"),
    (McpServerId, "mcp"),
    (DeviceId, "device"),
    (RoutineId, "routine"),
    (UsageId, "usage"),
    (MemoryId, "memory"),
    (DecisionId, "decision"),
    (SkillId, "skill"),
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_roundtrip_json() {
        let id = SessionId::new();
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{}\"", id));
        let back: SessionId = serde_json::from_str(&json).unwrap();
        assert_eq!(id, back);
    }

    #[test]
    fn id_from_str() {
        let id = SessionId::new();
        let parsed = SessionId::from_str(&id.to_string()).unwrap();
        assert_eq!(id, parsed);
    }

    #[test]
    fn id_distinct() {
        assert_ne!(SessionId::new(), SessionId::new());
    }
}
