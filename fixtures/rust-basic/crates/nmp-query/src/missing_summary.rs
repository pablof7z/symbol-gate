//! Holds the one declaration in this fixture that deliberately has no doc
//! comment, so baseline grandfathering of a missing summary can be exercised.

pub struct UndocumentedBudget {
    /// Maximum events a single query may return.
    pub max_events: u32,
}
