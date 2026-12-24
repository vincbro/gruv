//! The protocol: newline-delimited JSON-RPC 2.0 as the Model Context Protocol uses it over
//! standard input and output.
//!
//! Only what a server of tools needs: `initialize`, `ping`, `tools/list` and `tools/call`,
//! and the notifications that need no answer.

use std::io::{self, BufRead, Write};

use serde_json::{Map, Value, json};

use super::{Error, tools};

/// The protocol versions that the server speaks, newest last. It answers with the version
/// the client asks for if it is one of these, and the newest otherwise.
const VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];

/// What the client is told about how to use the server.
const INSTRUCTIONS: &str = "Gruv is a new language that you have not seen. Call the `learn` \
tool first: it returns a short primer and the list of topics. Then write the program, call \
`check` on it, and call `explain` on any error code you don't understand.";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// Reads one message per line from `input` and writes the answers to `output`, until the end
/// of the input.
pub(crate) fn serve(input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(answer) = answer_line(&line) {
            writeln!(output, "{answer}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// The answer to one line, if it needs one.
fn answer_line(line: &str) -> Option<Value> {
    match serde_json::from_str::<Value>(line) {
        Ok(message) => answer(&message),
        Err(error) => Some(failure(&Value::Null, PARSE_ERROR, &error.to_string())),
    }
}

/// The answer to one message: none for a notification, which has no `id`.
fn answer(message: &Value) -> Option<Value> {
    let Some(object) = message.as_object() else {
        let text = "a message is a JSON object";
        return Some(failure(&Value::Null, INVALID_REQUEST, text));
    };
    let id = object.get("id")?;
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        // an answer from the client, or a message that is not a request
        let text = "a request has a `method`";
        return Some(failure(id, INVALID_REQUEST, text));
    };
    let params = object.get("params").and_then(Value::as_object);
    let result = match method {
        "initialize" => Ok(initialize(params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools::list()})),
        "tools/call" => call(params),
        other => Err((METHOD_NOT_FOUND, format!("there is no method `{other}`"))),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err((code, text)) => failure(id, code, &text),
    })
}

fn failure(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn initialize(params: Option<&Map<String, Value>>) -> Value {
    let asked = params
        .and_then(|params| params.get("protocolVersion"))
        .and_then(Value::as_str);
    let version = VERSIONS
        .iter()
        .find(|version| Some(**version) == asked)
        .or(VERSIONS.last());
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {}},
        "serverInfo": {"name": "gruv", "version": env!("CARGO_PKG_VERSION")},
        "instructions": INSTRUCTIONS,
    })
}

/// A call of a tool. A tool that fails is a result with `isError`, so that the agent reads
/// why. Only a call that names no tool is a protocol error.
fn call(params: Option<&Map<String, Value>>) -> Result<Value, (i64, String)> {
    let params = params.ok_or((INVALID_PARAMS, "`params` is missing".to_owned()))?;
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((INVALID_PARAMS, "`name` is missing".to_owned()))?;
    let empty = Map::new();
    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(arguments)) => arguments,
        Some(_) => return Err((INVALID_PARAMS, "`arguments` is an object".to_owned())),
    };
    let (text, is_error) = match tools::call(name, arguments) {
        Ok(text) => (text, false),
        Err(Error::UnknownTool(name)) => {
            return Err((INVALID_PARAMS, format!("there is no tool `{name}`")));
        }
        Err(error) => (error.to_string(), true),
    };
    Ok(json!({"content": [{"type": "text", "text": text}], "isError": is_error}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(message: &Value) -> Value {
        answer(message).unwrap()
    }

    #[test]
    fn initialize_answers_with_the_version_asked_and_tells_to_learn_first() {
        let reply = ask(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-03-26", "capabilities": {}},
        }));
        assert_eq!(reply["id"], 1);
        assert_eq!(reply["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(reply["result"]["serverInfo"]["name"], "gruv");
        let instructions = reply["result"]["instructions"].as_str().unwrap();
        assert!(instructions.contains("Call the `learn` tool first"));
    }

    #[test]
    fn a_version_that_does_not_exist_gets_the_newest() {
        let reply = ask(&json!({
            "jsonrpc": "2.0", "id": "a", "method": "initialize",
            "params": {"protocolVersion": "1999-01-01"},
        }));
        assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(reply["id"], "a");
    }

    #[test]
    fn a_notification_gets_no_answer_and_ping_gets_an_empty_one() {
        let notification = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        assert!(answer(&notification).is_none());
        let reply = ask(&json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}));
        assert_eq!(reply["result"], json!({}));
    }

    #[test]
    fn tools_list_names_every_tool_with_a_schema() {
        let reply = ask(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}));
        let names: Vec<_> = reply["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "learn",
                "search",
                "check",
                "explain",
                "c",
                "signature",
                "inspect",
                "diff"
            ]
        );
        for tool in reply["result"]["tools"].as_array().unwrap() {
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn a_failing_tool_is_a_result_and_an_unknown_one_is_an_error() {
        let failing = ask(&json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "explain", "arguments": {"code": "nope"}},
        }));
        assert_eq!(failing["result"]["isError"], true);
        let unknown = ask(&json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "nope"},
        }));
        assert_eq!(unknown["error"]["code"], INVALID_PARAMS);
    }

    #[test]
    fn bad_input_is_answered_and_the_server_goes_on() {
        let input = "not json\n[1]\n\n{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"nope\"}\n";
        let mut output = Vec::new();
        serve(input.as_bytes(), &mut output).unwrap();
        let replies: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let codes: Vec<_> = replies
            .iter()
            .map(|reply| reply["error"]["code"].clone())
            .collect();
        assert_eq!(codes, [PARSE_ERROR, INVALID_REQUEST, METHOD_NOT_FOUND]);
    }
}
