//! Opt-in, text-only Chat Completions for new drawings on a loopback server.
use super::{
    Proposal,
    canvas_tools::CanvasTools,
    codex::{Account, Cancel, Pass, Progress},
    review::{self, Outcome, Report},
    settings::{Model, Preferences},
};
use reqwest::Url;
use serde_json::{Value, json};
use std::{net::IpAddr, time::Duration};
use tokio::sync::mpsc::Sender;

const LIMIT: usize = 2 * 1024 * 1024;
const INSTRUCTIONS: &str = "Propose a new editable ReShiki drawing as JSON. No canvas access, tools, or edits are available. Leave replace_ids empty and sketch null. Use valid, stereospecific SMILES, one per molecule, coefficient for stoichiometry, rotation 0 unless requested, and short labels only where helpful. Put standalone molecules in molecules and reaction participants only in reactions. Use rows by default. Limit to 32 molecules, 8 reactions and 300 atoms per molecule. If the request is ambiguous, ask a brief question in explanation with empty molecules and reactions. Never claim a drawing has been applied.";

fn endpoint(base: &str, route: &str) -> Result<Url, String> {
    const INVALID: &str = "Use a loopback IP address such as http://127.0.0.1:1234/v1";
    let mut url = Url::parse(base.trim()).map_err(|_| INVALID)?;
    let ip = url
        .host_str()
        .and_then(|host| host.trim_matches(['[', ']']).parse::<IpAddr>().ok());
    if !ip.is_some_and(|ip| ip.is_loopback())
        || url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "/v1" | "/v1/")
    {
        return Err(INVALID.into());
    }
    url.set_path(&format!("/v1/{route}"));
    Ok(url)
}

async fn request(base: &str, body: Option<Value>, cancel: &Cancel) -> Result<Value, String> {
    let client = crate::http::client()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "Could not start the local HTTP client")?;
    let request = match body {
        None => client
            .get(endpoint(base, "models")?)
            .timeout(Duration::from_secs(15)),
        Some(body) => client
            .post(endpoint(base, "chat/completions")?)
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .timeout(Duration::from_secs(300)),
    };
    let failure = |error: reqwest::Error| {
        if error.is_timeout() {
            "Local server timed out"
        } else if error.is_connect() {
            "Could not reach the local server. Check the server and URL."
        } else {
            "Could not read the local server response"
        }
    };
    let read = async {
        let mut response = request.send().await.map_err(failure)?;
        if !response.status().is_success() {
            return Err(format!("Local server returned HTTP {}", response.status()));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(failure)? {
            if bytes.len() + chunk.len() > LIMIT {
                return Err("Local server response exceeds 2 MiB".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| "Local server returned invalid JSON".into())
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err("Stopped".into()),
        result = read => result,
    }
}

pub async fn connect(base: String, cancel: Cancel) -> Result<Account, String> {
    let catalog = request(&base, None, &cancel).await?;
    let entries = catalog
        .get("data")
        .and_then(Value::as_array)
        .ok_or("Expected a local model list")?;
    let mut models = Vec::new();
    for entry in entries {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or("Invalid local model ID")?;
        models.push(Model {
            id: id.into(),
            label: id.into(),
            is_default: models.is_empty(),
            description: String::new(),
            efforts: Vec::new(),
            default_effort: String::new(),
            tiers: Vec::new(),
            default_tier: None,
        });
    }
    if models.is_empty() {
        return Err("No local models available. Load a model and reconnect.".into());
    }
    if cancel.stopped() {
        return Err("Stopped".into());
    }
    Ok(Account {
        connected: true,
        models,
    })
}

pub async fn propose(
    base: String,
    prompt: String,
    preferences: Preferences,
    cancel: Cancel,
    progress: Sender<Progress>,
    canvas: CanvasTools,
) -> Result<Outcome, String> {
    if !preferences.local {
        return Err("Enable the local provider first".into());
    }
    if !canvas.replace.is_empty() {
        return Err("Local models can only add new drawings".into());
    }
    let account = connect(base.clone(), cancel.clone()).await?;
    let model = preferences.resolve(&account.models).map(|m| m.id.clone());
    let _ = progress.try_send(Progress::Catalog(account));
    let model = model?;
    let _ = progress.try_send(Progress::Started {
        model: model.clone(),
        effort: "Local".into(),
    });
    let mut schema = super::schema();
    let properties = schema
        .get_mut("properties")
        .and_then(Value::as_object_mut)
        .ok_or("Missing drawing proposal properties")?;
    properties.insert(
        "replace_ids".into(),
        json!({"type":"array","items":{"type":"integer"},"maxItems":0}),
    );
    properties.insert("sketch".into(), json!({"type":"null"}));
    let body = json!({
        "model": model,
        "stream": false,
        "messages": [
            {"role":"system","content":INSTRUCTIONS},
            {"role":"user","content":prompt}
        ],
        "response_format":{"type":"json_schema","json_schema":{
            "name":"drawing_proposal","strict":true,"schema":schema
        }}
    });
    let response = request(&base, Some(body), &cancel).await?;
    let content = response
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or("Local model did not return a drawing proposal")?;
    let proposal: Proposal = serde_json::from_str(content).map_err(
        |_| "Invalid drawing proposal. Choose a local model that supports structured output.",
    )?;
    if !proposal.replace_ids.is_empty() || proposal.sketch.is_some() {
        return Err("Local models can only add new SMILES drawings".into());
    }
    if cancel.stopped() {
        return Err("Stopped".into());
    }
    let drawing = proposal.has_drawing();
    let (document, review) = if drawing {
        let _ = progress.try_send(Progress::Pass(Pass::Final));
        let engine = crate::engine::LocalEngine::default();
        let mut document = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("Stopped".into()),
            result = super::render(&engine, &proposal, &canvas.settings) => result?,
        };
        let changes = super::composition::finish_layout(&proposal, &mut document);
        let review = Report {
            summary: "Review the local model’s draft before applying it.".into(),
            changes: changes.into_iter().collect(),
            issues: review::quality(&document, &proposal.composition),
            ..Report::default()
        };
        (document, review)
    } else {
        proposal.validate()?;
        (Default::default(), Report::default())
    };
    {
        let snapshot = canvas
            .canvas
            .read()
            .map_err(|_| "Canvas is temporarily unavailable")?;
        if snapshot.epoch != canvas.epoch {
            return Err("The drawing changed. Send a new request.".into());
        }
        if drawing {
            super::candidate(&snapshot.document, &document, &[])?;
        }
    }
    if cancel.stopped() {
        return Err("Stopped".into());
    }
    if drawing {
        let _ = progress.try_send(Progress::Proposal(Box::new(proposal.clone())));
        let _ = progress.try_send(Progress::Preview(Box::new(document.clone())));
    }
    Ok(Outcome {
        proposal,
        document,
        review,
    })
}

#[cfg(test)]
mod tests;
