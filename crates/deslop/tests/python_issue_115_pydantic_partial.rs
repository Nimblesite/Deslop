//! E2E regression for GH #115 [CLONE-NOISE-PY-PYDANTIC-PARTIAL].
//!
//! Pydantic's create/update pattern declares `XCreate(BaseModel)` with
//! required fields and `XUpdate(BaseModel)` mirroring the same fields
//! with every annotation wrapped in `T | None = None`. Pydantic has no
//! native `PartialModel`, so this mirror is unavoidable and shows up
//! as a cluster after identifier normalisation. The cluster filter
//! must drop those `*Create` / `*Update` mirrors.

use crate::common::{negative_pin::assert_no_matching_summaries, *};

#[test]
fn pydantic_create_update_mirrors_do_not_cluster() -> Result<()> {
    assert_no_matching_summaries(
        "python-issue-115-pydantic-partial",
        4,
        |text| text.contains("BaseModel") || text.contains("| None = None"),
        "Pydantic `*Create` / `*Update` partial-mirror pairs must not surface as duplicate logic — the mirror is mandated by the framework",
    )
}
