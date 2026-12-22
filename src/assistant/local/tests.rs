use super::*;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

#[test]
fn only_loopback_http_with_a_clean_api_base() {
    assert_eq!(
        endpoint("http://127.0.0.1:1234/v1/", "models")
            .unwrap()
            .as_str(),
        "http://127.0.0.1:1234/v1/models"
    );
    assert!(endpoint("http://[::1]:8080/v1", "chat/completions").is_ok());
    for base in [
        "http://localhost:8080/v1",
        "http://192.168.1.1:8080/v1",
        "http://[::]:8080/v1",
        "http://127.0.0.1.example.org/v1",
        "http://127.0.0.1@192.168.1.1/v1",
        "https://127.0.0.1:8080/v1",
        "http://user:pass@127.0.0.1/v1",
        "http://127.0.0.1/v1?key=value",
        "http://127.0.0.1/v1#key",
        "http://127.0.0.1/admin",
    ] {
        assert!(endpoint(base, "models").is_err(), "{base}");
    }
}

async fn listener() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    (listener, base)
}

async fn receive(listener: &TcpListener, expected: &str) -> (TcpStream, Value) {
    let (socket, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert_eq!(line.trim_end(), format!("{expected} HTTP/1.1"));
    let mut length = 0;
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        let header = line.to_ascii_lowercase();
        assert!(!header.starts_with("authorization:"));
        if let Some(value) = header.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.unwrap();
    (
        reader.into_inner(),
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        },
    )
}

async fn reply(mut socket: TcpStream, body: Value) {
    let body = body.to_string();
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(response.as_bytes()).await.unwrap();
}

fn canvas() -> CanvasTools {
    CanvasTools {
        canvas: Default::default(),
        settings: Default::default(),
        replace: vec![],
        epoch: 0,
        revision: 0,
    }
}

async fn generate(
    proposal: Value,
    before_reply: fn(&CanvasTools, &Cancel),
) -> Result<Outcome, String> {
    let (listener, base) = listener().await;
    let canvas = canvas();
    let cancel = Cancel::default();
    let shared = canvas.clone();
    let stop = cancel.clone();
    let fixture = tokio::spawn(async move {
        let (socket, _) = receive(&listener, "GET /v1/models").await;
        reply(socket, json!({"data":[{"id":"default"},{"id":"chosen"}]})).await;
        let (socket, body) = receive(&listener, "POST /v1/chat/completions").await;
        assert_eq!(body["model"], "chosen");
        assert_eq!(body["stream"], false);
        assert_eq!(
            body["messages"][1],
            json!({"role":"user","content":"Draw ethanol"})
        );
        assert_eq!(body["response_format"]["type"], "json_schema");
        assert_eq!(
            body["response_format"]["json_schema"]["schema"]["properties"]["molecules"],
            super::super::schema()["properties"]["molecules"]
        );
        before_reply(&shared, &stop);
        reply(
            socket,
            json!({"choices":[{"message":{"content":proposal.to_string()}}]}),
        )
        .await;
    });
    let preferences = Preferences {
        local: true,
        local_model: Some("chosen".into()),
        auto_apply: true,
        ..Default::default()
    };
    let snapshot = canvas.canvas.clone();
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let result = propose(base, "Draw ethanol".into(), preferences, cancel, tx, canvas).await;
    fixture.await.unwrap();
    assert!(snapshot.read().unwrap().document.all_ids().is_empty());
    let mut preview = false;
    while let Ok(event) = rx.try_recv() {
        if matches!(event, Progress::Proposal(_)) {
            assert!(result.is_ok());
        }
        if let Progress::Preview(document) = event {
            assert_eq!(document.atoms.len(), 3);
            preview = true;
        }
    }
    assert_eq!(
        preview,
        result.as_ref().is_ok_and(|o| o.proposal.has_drawing())
    );
    result
}

#[tokio::test]
async fn selected_model_previews_an_editable_draft_for_manual_review() {
    let outcome = generate(
        json!({"explanation":"Ethanol","molecules":[{"smiles":"CCO","label":""}],"reactions":[]}),
        |_, _| {},
    )
    .await
    .unwrap();
    assert_eq!(outcome.document.atoms.len(), 3);
    assert_eq!(outcome.document.bonds.len(), 2);
    assert!(!outcome.review.can_auto_apply());
}

#[tokio::test]
async fn invalid_proposals_cannot_replace_or_preview_objects() {
    let replacement = json!({"explanation":"","replace_ids":[1],"molecules":[],"reactions":[]});
    let sketch = json!({"explanation":"","sketch":{"atoms":[],"bonds":[],"shapes":[]},"molecules":[],"reactions":[]});
    for proposal in [replacement, sketch] {
        assert!(
            generate(proposal, |_, _| {})
                .await
                .unwrap_err()
                .contains("only add")
        );
    }
    let invalid = json!({"explanation":"","molecules":[{"smiles":"CCO","label":"","coefficient":0}],"reactions":[]});
    assert!(generate(invalid, |_, _| {}).await.is_err());
}

#[tokio::test]
async fn switched_drawings_and_cancellation_discard_both_kinds_of_reply() {
    let question = json!({"explanation":"Which isomer?","molecules":[],"reactions":[]});
    let answer = generate(question.clone(), |_, _| {}).await.unwrap();
    assert_eq!(answer.proposal.explanation, "Which isomer?");
    assert!(answer.document.all_ids().is_empty());
    let drawing =
        json!({"explanation":"","molecules":[{"smiles":"CCO","label":""}],"reactions":[]});
    for proposal in [question, drawing] {
        let stale = generate(proposal.clone(), |tools, _| {
            tools.canvas.write().unwrap().epoch += 1;
        })
        .await
        .unwrap_err();
        assert!(stale.contains("drawing changed"), "{stale}");
        let stopped = generate(proposal, |_, cancel| cancel.stop())
            .await
            .unwrap_err();
        assert_eq!(stopped, "Stopped");
    }
}

#[tokio::test]
async fn disabled_local_and_replacement_are_rejected_before_connecting() {
    for (local, replace, expected) in [(false, vec![], "Enable"), (true, vec![1], "only add")] {
        let preferences = Preferences {
            local,
            ..Default::default()
        };
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let tools = CanvasTools {
            replace,
            ..canvas()
        };
        let error = propose(
            String::new(),
            "Draw ethanol".into(),
            preferences,
            Cancel::default(),
            tx,
            tools,
        )
        .await
        .unwrap_err();
        assert!(error.contains(expected), "{error}");
        assert!(rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn disappeared_model_refreshes_the_catalog_without_generating() {
    let (listener, base) = listener().await;
    let fixture = tokio::spawn(async move {
        let (socket, _) = receive(&listener, "GET /v1/models").await;
        reply(socket, json!({"data":[{"id":"available"}]})).await;
    });
    let preferences = Preferences {
        local: true,
        local_model: Some("missing".into()),
        ..Default::default()
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let error = propose(
        base,
        "Draw ethanol".into(),
        preferences,
        Cancel::default(),
        tx,
        canvas(),
    )
    .await
    .unwrap_err();
    fixture.await.unwrap();
    assert!(error.contains("missing"), "{error}");
    let Progress::Catalog(account) = rx.try_recv().unwrap() else {
        panic!("expected refreshed model list");
    };
    assert_eq!(account.models[0].id, "available");
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn empty_and_oversized_catalogs_are_rejected() {
    for (body, problem) in [
        (json!({"data":[]}), "No local models"),
        (Value::String("x".repeat(LIMIT)), "2 MiB"),
    ] {
        let (listener, base) = listener().await;
        let fixture = tokio::spawn(async move {
            let (socket, _) = receive(&listener, "GET /v1/models").await;
            reply(socket, body).await;
        });
        let error = connect(base, Cancel::default()).await.unwrap_err();
        assert!(error.contains(problem), "{error}");
        fixture.await.unwrap();
    }
}

#[tokio::test]
async fn connection_does_not_follow_redirects() {
    let (listener, base) = listener().await;
    let redirect =
        format!("HTTP/1.1 302 Found\r\nLocation: {base}/other\r\nContent-Length: 0\r\n\r\n");
    let fixture = tokio::spawn(async move {
        let (mut socket, _) = receive(&listener, "GET /v1/models").await;
        socket.write_all(redirect.as_bytes()).await.unwrap();
    });
    let error = connect(base, Cancel::default()).await.unwrap_err();
    assert!(error.contains("302"), "{error}");
    fixture.await.unwrap();
}

#[tokio::test]
async fn stop_aborts_a_pending_response() {
    let (listener, base) = listener().await;
    let cancel = Cancel::default();
    let task = tokio::spawn(connect(base, cancel.clone()));
    let (mut socket, _) = receive(&listener, "GET /v1/models").await;
    socket
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{")
        .await
        .unwrap();
    cancel.stop();
    let result = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.unwrap_err(), "Stopped");
}
