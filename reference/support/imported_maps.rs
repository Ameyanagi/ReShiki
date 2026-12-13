use serde_json::Value;

/// The frozen worker reports only the map number. A nonzero map read from
/// a molecule or reaction file is pinned as imported, including on agents.
pub fn adapt(expected: &mut Value) {
    let Some(atoms) = expected.get_mut("atoms").and_then(Value::as_array_mut) else {
        return;
    };
    for atom in atoms {
        if atom["map_num"].as_u64().is_some_and(|n| n != 0) && atom.get("map_origin").is_none() {
            atom["map_origin"] = "imported".into();
        }
    }
}
