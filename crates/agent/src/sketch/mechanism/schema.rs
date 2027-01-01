use serde_json::{Value, json};

/// The non-null sketch object for headless authoring. The editor's strict
/// proposal schema stays unchanged for existing structured-output clients.
pub fn mechanism_schema() -> Value {
    let mut sketch = super::super::object_schema();
    let index = json!({"type":"integer","minimum":0});
    let side = json!({"type":"string","enum":["top","right","bottom","left"]});
    if let Some(Value::Object(atom)) = sketch.pointer_mut("/properties/atoms/items/properties") {
        atom.insert(
            "lone_pairs".into(),
            json!({
                "description":"Place 0–4 lone pairs automatically as for repeated clicks, or give distinct sides.",
                "anyOf":[{"type":"integer","minimum":0,"maximum":4},
                         {"type":"array","maxItems":4,"uniqueItems":true,"items":side}]
            }),
        );
        atom.insert(
            "partial".into(),
            json!({
                "type":"string","enum":["+","-","none"],"description":"A partial charge mark. Leaves the formal charge unchanged."
            }),
        );
        atom.insert(
            "show_carbon".into(),
            json!({
                "type":"boolean","description":"Show this carbon label. False restores the drawing's default."
            }),
        );
    }
    let endpoint = json!({
        "description":"Zero-based index in atoms or bonds, or a lone pair declared on an atom at the given side.",
        "anyOf":[
            {"type":"object","additionalProperties":false,"properties":{"atom":index},"required":["atom"]},
            {"type":"object","additionalProperties":false,"properties":{"bond":index},"required":["bond"]},
            {"type":"object","additionalProperties":false,"properties":{
                "lone_pair":{"type":"object","additionalProperties":false,
                    "properties":{"atom":index,"side":side},"required":["atom","side"]}
            },"required":["lone_pair"]}
        ]
    });
    let Some(arrow) = sketch.pointer_mut("/properties/arrows/items") else {
        return sketch;
    };
    let forward = arrow.take();
    let point = forward.pointer("/properties/start");
    *arrow = json!({"anyOf":[forward,{
        "type":"object","additionalProperties":false,
        "description":"An anchored electron-pair (curved) or single-electron (fishhook) arrow. ReShiki computes the bend.",
        "properties":{"kind":{"type":"string","enum":["curved","fishhook"]},"from":endpoint,"to":endpoint},
        "required":["kind","from","to"]
    }]});
    let superscript = json!({"type":"string","minLength":1,"maxLength":16,
        "description":"Raised text on the closing bracket, for example ‡ or ‡⁻."});
    if let Some(Value::Object(fields)) = sketch.get_mut("properties") {
        fields.insert(
            "brackets".into(),
            json!({
                "type":"array","maxItems":16,
                "description":"Enclose listed atoms or give the top left and bottom right corners in bond-length units.",
                "items":{"anyOf":[
                    {"type":"object","additionalProperties":false,"properties":{
                        "atoms":{"type":"array","items":index,"minItems":1,"maxItems":300,"uniqueItems":true},
                        "superscript":superscript
                    },"required":["atoms","superscript"]},
                    {"type":"object","additionalProperties":false,"properties":{
                        "start":point,"end":point,"superscript":superscript
                    },"required":["start","end","superscript"]}
                ]}
            }),
        );
    }
    sketch
}
