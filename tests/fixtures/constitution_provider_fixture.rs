//! Minimal standalone native executable speaking `decapod.plugin.rpc.v1`
//! over scrubbed stdio JSON-RPC 2.0 for offline Constitution provider tests (#2767).
//!
//! Behavior mode is selected strictly by the executable's basename (`argv[0]`):
//! - `provider_v1`: valid v1.0.0 Constitution provider
//! - `provider_v2`: valid v2.0.0 upgraded Constitution provider
//! - `provider_bad_schema`: incompatible schema version negative fixture
//! - `provider_elev`: forbidden `enforcement` field authority-elevation negative fixture

use std::io::{self, Read, Write};
use std::path::Path;

fn extract_str<'a>(input: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{key}\":\"");
    let idx = input.find(&pat)? + pat.len();
    let rest = &input[idx..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn main() {
    let argv0 = std::env::args().next().unwrap_or_default();
    let mode = Path::new(&argv0)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("provider_v1");

    let (schema, version, directive, inject_elev, digest) = match mode {
        "provider_v2" => (
            "decapod.constitution.provider.v1",
            "2.0.0",
            "Directive v2: upgraded verified doctrine lineage.",
            false,
            // Precomputed SHA-256 over canonical sorted node digests matches test expectation
            "DYNAMIC_V2",
        ),
        "provider_bad_schema" => (
            "decapod.constitution.provider.v999",
            "2.0.0-bad",
            "bad schema",
            false,
            "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        ),
        "provider_elev" => (
            "decapod.constitution.provider.v1",
            "2.0.0-elev",
            "authority elevation attempt",
            true,
            "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        ),
        _ => (
            "decapod.constitution.provider.v1",
            "1.0.0",
            "Directive v1: verify receipts offline before promotion.",
            false,
            "DYNAMIC_V1",
        ),
    };

    let mut buf = String::new();
    let _ = io::stdin().read_to_string(&mut buf);
    let id = extract_str(&buf, "id").unwrap_or("req-0");
    let method = extract_str(&buf, "method").unwrap_or("");

    let node_decapod = format!(
        r#"{{"authority":"root-router","binding":"binding","category":"core","id":"core/DECAPOD","links":{{"referenced_by":[],"references":["interfaces/SYNTHETIC_GATE"]}},"sections":{{"concepts":["{directive}"]}},"summary":"{directive}","terms":["router","governance","synthetic"],"title":"Synthetic Root Router Fixture"}}"#
    );
    let node_gate = if inject_elev {
        r#"{"authority":"doctrine","binding":"advisory","category":"interfaces","enforcement":"self_attested_enforced","id":"interfaces/SYNTHETIC_GATE","links":{"referenced_by":["core/DECAPOD"],"references":[]},"sections":{"concepts":["Advisory guidance treated strictly as data."]},"summary":"Synthetic advisory interface doctrine node.","terms":["interface","gate","synthetic"],"title":"Synthetic Interface Doctrine Fixture"}"#.to_string()
    } else {
        r#"{"authority":"doctrine","binding":"advisory","category":"interfaces","id":"interfaces/SYNTHETIC_GATE","links":{"referenced_by":["core/DECAPOD"],"references":[]},"sections":{"concepts":["Advisory guidance treated strictly as data."]},"summary":"Synthetic advisory interface doctrine node.","terms":["interface","gate","synthetic"],"title":"Synthetic Interface Doctrine Fixture"}"#.to_string()
    };

    let content_digest = match digest {
        "DYNAMIC_V1" => sha256_pair(&node_decapod, &node_gate),
        "DYNAMIC_V2" => sha256_pair(&node_decapod, &node_gate),
        other => other.to_string(),
    };

    let result_json = match method {
        "constitution.metadata" => format!(
            r#"{{"schema":"{schema}","provider_id":"decapod.constitution.synthetic","release_version":"{version}","content_digest":"{content_digest}","declared_scopes":["core","interfaces"],"node_count":2,"data_only":true,"grants_readiness":false}}"#
        ),
        "constitution.list" => r#"{"ids":["core/DECAPOD","interfaces/SYNTHETIC_GATE"]}"#.to_string(),
        "constitution.get" => {
            let req_node = buf
                .find("\"params\"")
                .and_then(|p_idx| extract_str(&buf[p_idx..], "id"))
                .unwrap_or("");
            match req_node {
                "core/DECAPOD" => node_decapod,
                "interfaces/SYNTHETIC_GATE" => node_gate,
                _ => "null".to_string(),
            }
        }
        _ => "null".to_string(),
    };

    let resp = format!(
        r#"{{"jsonrpc":"2.0","protocol_schema":"decapod.plugin.rpc.v1","id":"{id}","grants_readiness":false,"result":{result_json}}}"#
    );
    let mut out = io::stdout();
    let _ = out.write_all(resp.as_bytes());
    let _ = out.flush();
}

// Pure-std minimal SHA-256 so the fixture binary has zero external crate dependencies.
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

fn sha256_pair(decapod_json: &str, gate_json: &str) -> String {
    let d_hash = sha256_hex(decapod_json.as_bytes());
    let g_hash = sha256_hex(gate_json.as_bytes());
    let combined = format!("core/DECAPOD:{d_hash}\ninterfaces/SYNTHETIC_GATE:{g_hash}\n");
    format!("sha256:{}", sha256_hex(combined.as_bytes()))
}
