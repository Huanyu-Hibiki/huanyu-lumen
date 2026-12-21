use serde::{Deserialize, Serialize};
use std::fmt;

/// Source or timeline coordinate in **microseconds** (`i64`). The only time type in the IR.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct TimeUs(pub i64);

impl From<i64> for TimeUs {
    fn from(us: i64) -> Self {
        TimeUs(us)
    }
}

impl fmt::Display for TimeUs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}us", self.0)
    }
}
