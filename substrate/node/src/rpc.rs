//! Read-only JSON-RPC queries against this node's executed SDK header history.
//! Detached PoS certificates are deliberately outside the header digest.
use crate::chain::Header;
use codec::Encode;
use serde_json::{json, Value};
use sp_core::H256;
use sp_runtime::traits::Header as _;

const METHODS: &[&str] = &[
    "chain_getBlockHash",
    "chain_getFinalizedHead",
    "chain_getHeader",
    "rpc_methods",
    "system_chain",
    "system_properties",
    "state_getMetadata",
    "silt_getTransactionMetadata",
];

fn hash_text(hash: &H256) -> String {
    format!("0x{}", hex::encode(hash.as_bytes()))
}
fn header_value(header: &Header) -> Value {
    let logs: Vec<_> = header
        .digest()
        .logs
        .iter()
        .map(|item| format!("0x{}", hex::encode(item.encode())))
        .collect();
    json!({"number": format!("0x{:x}", header.number()), "parentHash": hash_text(header.parent_hash()),
        "stateRoot": hash_text(header.state_root()), "extrinsicsRoot": hash_text(header.extrinsics_root()),
        "digest": {"logs": logs}})
}

type RpcError = (i32, &'static str);
const PARAMS: RpcError = (-32602, "Invalid params");
fn error(id: &Value, (code, message): RpcError) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

pub fn parse_error() -> Value {
    error(&Value::Null, (-32700, "Parse error"))
}

fn param<'a>(params: Option<&'a Value>, name: Option<&str>) -> Result<Option<&'a Value>, RpcError> {
    match params {
        None => Ok(None),
        Some(Value::Array(items)) if items.is_empty() => Ok(None),
        Some(Value::Object(items)) if items.is_empty() => Ok(None),
        Some(Value::Array(items)) if name.is_some() && items.len() == 1 => {
            Ok(items.first().filter(|v| !v.is_null()))
        }
        Some(Value::Object(items)) if items.len() == 1 => {
            let v = name.and_then(|key| items.get(key)).ok_or(PARAMS)?;
            Ok((!v.is_null()).then_some(v))
        }
        _ => Err(PARAMS),
    }
}

fn height(value: &Value) -> Result<u32, RpcError> {
    if let Some(n) = value.as_u64() {
        return u32::try_from(n).map_err(|_| PARAMS);
    }
    let hex = value
        .as_str()
        .and_then(|s| s.strip_prefix("0x"))
        .ok_or(PARAMS)?;
    if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(PARAMS);
    }
    u32::from_str_radix(hex, 16).map_err(|_| PARAMS)
}

fn dispatch(
    method: &str,
    params: Option<&Value>,
    lookup: &impl Fn(u32) -> Option<Header>,
    by_hash: &impl Fn(H256) -> Option<Header>,
    best: u32,
    finalized: u32,
    spec: Option<&silt_runtime::Genesis>,
) -> Result<Value, RpcError> {
    let hash_at = |h| lookup(h).map(|x| hash_text(&x.hash()));
    let result = match method {
        "system_chain" => {
            param(params, None)?;
            json!("Silt Localnet")
        }
        "system_properties" => {
            param(params, None)?;
            json!({"ss58Format":42, "tokenSymbol":"SILT", "tokenDecimals":9})
        }
        "state_getMetadata" | "silt_getTransactionMetadata" => {
            param(params, None)?;
            let metadata =
                super::wallet::metadata(spec).map_err(|_| (-32603, "Metadata unavailable"))?;
            if method == "state_getMetadata" {
                metadata["frame_metadata"].clone()
            } else {
                metadata
            }
        }
        "rpc_methods" => {
            param(params, None)?;
            json!({"methods": METHODS})
        }
        "chain_getFinalizedHead" => {
            param(params, None)?;
            json!(hash_at(finalized).ok_or((-32603, "Missing finalized header"))?)
        }
        "chain_getBlockHash" => match param(params, Some("hash"))? {
            None => json!(hash_at(best)),
            Some(Value::Array(items)) => {
                let hashes = items
                    .iter()
                    .map(|v| Ok(hash_at(height(v)?)))
                    .collect::<Result<Vec<_>, RpcError>>()?;
                json!(hashes)
            }
            Some(value) => json!(hash_at(height(value)?)),
        },
        "chain_getHeader" => {
            let header = if let Some(value) = param(params, Some("hash"))? {
                let hash = value
                    .as_str()
                    .and_then(|s| s.strip_prefix("0x"))
                    .ok_or(PARAMS)?;
                let mut bytes = [0u8; 32];
                hex::decode_to_slice(hash, &mut bytes).map_err(|_| PARAMS)?;
                by_hash(bytes.into())
            } else {
                lookup(best)
            };
            header.as_ref().map(header_value).unwrap_or(Value::Null)
        }
        _ => return Err((-32601, "Method not found")),
    };
    Ok(result)
}

fn one(
    request: &Value,
    lookup: &impl Fn(u32) -> Option<Header>,
    by_hash: &impl Fn(H256) -> Option<Header>,
    best: u32,
    finalized: u32,
    spec: Option<&silt_runtime::Genesis>,
) -> Option<Value> {
    let id = request.get("id");
    if request.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || request.get("method").and_then(Value::as_str).is_none()
        || id.is_some_and(|v| !(v.is_string() || v.is_number() || v.is_null()))
    {
        return Some(error(&Value::Null, (-32600, "Invalid Request")));
    }
    let id = id?; // All supported methods are read-only; notifications need no response.
    let method = request["method"].as_str().expect("checked above");
    Some(
        match dispatch(
            method,
            request.get("params"),
            lookup,
            by_hash,
            best,
            finalized,
            spec,
        ) {
            Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
            Err(err) => error(id, err),
        },
    )
}

/// A null return denotes a notification-only request and has no response body.
pub fn reply(
    request: Value,
    lookup: impl Fn(u32) -> Option<Header>,
    by_hash: impl Fn(H256) -> Option<Header>,
    best: u32,
    finalized: u32,
    spec: Option<&silt_runtime::Genesis>,
) -> Value {
    if let Some(requests) = request.as_array() {
        if requests.is_empty() || requests.len() > 64 {
            return error(&Value::Null, (-32600, "Invalid Request"));
        }
        let responses: Vec<_> = requests
            .iter()
            .filter_map(|r| one(r, &lookup, &by_hash, best, finalized, spec))
            .collect();
        if responses.is_empty() {
            Value::Null
        } else {
            Value::Array(responses)
        }
    } else {
        one(&request, &lookup, &by_hash, best, finalized, spec).unwrap_or(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sp_runtime::generic::{Digest, DigestItem};

    fn headers() -> Vec<Header> {
        let genesis = Header::new(
            0,
            H256::repeat_byte(1),
            H256::repeat_byte(2),
            H256::zero(),
            Digest::default(),
        );
        let block = Header::new(
            1,
            H256::repeat_byte(3),
            H256::repeat_byte(4),
            genesis.hash(),
            Digest {
                logs: vec![DigestItem::Seal(*b"SILT", 9u64.encode())],
            },
        );
        vec![genesis, block]
    }

    fn fixture_reply(
        request: Value,
        lookup: impl Fn(u32) -> Option<Header>,
        best: u32,
        finalized: u32,
    ) -> Value {
        reply(
            request,
            &lookup,
            |hash| {
                (0..=best)
                    .rev()
                    .filter_map(&lookup)
                    .find(|h| h.hash() == hash)
            },
            best,
            finalized,
            None,
        )
    }

    #[test]
    fn rpc_reads_historical_sdk_headers_and_detaches_finality_from_pow_best() {
        let history = headers();
        let query = |method, params, finalized| {
            fixture_reply(
                json!({"id":7,"jsonrpc":"2.0","method":method,"params":params}),
                |n| history.get(n as usize).cloned(),
                1,
                finalized,
            )["result"]
                .clone()
        };
        let zero = hash_text(&history[0].hash());
        let first = hash_text(&history[1].hash());
        assert_eq!(query("chain_getBlockHash", json!([]), 0), first);
        assert_eq!(
            query("chain_getBlockHash", json!([["0x0", 1, 12]]), 0),
            json!([zero, first, null])
        );
        assert_eq!(query("chain_getFinalizedHead", json!([]), 0), zero);
        assert_eq!(query("chain_getFinalizedHead", json!([]), 1), first);
        let header = query("chain_getHeader", json!([first]), 0);
        assert_eq!(header["number"], "0x1");
        assert_eq!(header["parentHash"], zero);
        assert_eq!(
            header["digest"]["logs"],
            json!(["0x0553494c54200900000000000000"])
        );
        assert_eq!(header["stateRoot"], hash_text(history[1].state_root()));
        assert_eq!(
            header["extrinsicsRoot"],
            hash_text(history[1].extrinsics_root())
        );
        assert_eq!(
            query("chain_getHeader", json!({"hash":zero}), 0)["number"],
            "0x0"
        );
        assert_eq!(
            query("chain_getHeader", json!([hash_text(&H256::zero())]), 0),
            Value::Null
        );
        assert_eq!(query("system_properties", json!([]), 0)["ss58Format"], 42);
    }

    #[test]
    fn rpc_keeps_control_commands_private_and_handles_errors_and_notifications() {
        let req =
            |method, params| json!({"jsonrpc":"2.0","id":"t","method":method,"params":params});
        let requests = json!([req("mine",json!([])),req("chain_getHeader",json!(["not-a-hash"])),
            {"jsonrpc":"2.0","method":"system_chain"}]);
        let responses = fixture_reply(requests, |_| None, 0, 0);
        assert_eq!(responses.as_array().unwrap().len(), 2);
        assert_eq!(responses[0]["error"]["code"], -32601);
        assert_eq!(responses[1]["error"]["code"], -32602);
        assert_eq!(responses[1]["id"], "t");
        assert_eq!(
            fixture_reply(
                json!({"jsonrpc":"2.0","method":"system_chain"}),
                |_| None,
                0,
                0
            ),
            Value::Null
        );
    }
}
