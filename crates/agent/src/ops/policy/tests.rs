use super::*;

#[test]
fn the_policy_matrix() {
    for (required, granted, allowed) in [
        (Access::Read, None, false),
        (Access::Edit, None, false),
        (Access::Read, Some(Access::Read), true),
        (Access::Read, Some(Access::Edit), true),
        (Access::Edit, Some(Access::Edit), true),
    ] {
        assert_eq!(
            check(required, granted),
            if allowed {
                Ok(())
            } else {
                Err(unknown_document())
            },
            "{required:?} with {granted:?}"
        );
    }
    assert_eq!(
        check(Access::Edit, Some(Access::Read)),
        Err(OpError::new(
            ErrorKind::Rejected,
            "This drawing is shared read-only"
        )),
    );
}

#[test]
fn effects_serialize_in_snake_case() {
    assert_eq!(
        serde_json::to_value(Effect::Applied).unwrap(),
        serde_json::json!("applied")
    );
    assert_eq!(
        serde_json::to_value(Effect::Proposed).unwrap(),
        serde_json::json!("proposed")
    );
}
