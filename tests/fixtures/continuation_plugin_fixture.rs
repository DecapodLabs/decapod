//! Test-only compiled plugin binary fixture for `DecapodLabs/decapod#2782`.
//! Speaks strict `decapod.plugin.rpc.v1` over scrubbed stdio JSON-RPC.

use std::io::{self, Read};
use std::thread;
use std::time::Duration;

fn main() {
    let mut input = String::new();
    let _ = io::stdin().read_to_string(&mut input);
    if input.contains("\"mode\":\"timeout\"") {
        thread::sleep(Duration::from_secs(5));
        return;
    }
    if input.contains("\"mode\":\"over_limit\"") {
        let big = "x".repeat(4096);
        println!(
            "{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"ov1\",\"grants_readiness\":false,\"result\":{{\"blob\":\"{big}\"}}}}"
        );
        return;
    }
    if input.contains("\"mode\":\"new_provider_unknown_field\"") {
        println!(
            "{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"np1\",\"grants_readiness\":false,\"unknown_v2_envelope_field\":1,\"result\":{{}}}}"
        );
        return;
    }
    if input.contains("\"id\":\"op1\"") || input.contains("\"mode\":\"old_provider_legacy_result\"")
    {
        println!(
            "{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"op1\",\"grants_readiness\":false,\"result\":{{\"legacy_delta\":true}}}}"
        );
        return;
    }
    if input.contains("\"method\":\"capabilities\"") {
        println!(
            "{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"c1\",\"grants_readiness\":false,\"result\":{{\"methods\":[\"capabilities\",\"health\",\"observe_delta\"],\"continuation_schema\":\"decapod.continuation-observation.v1\"}}}}"
        );
        return;
    }
    if input.contains("\"method\":\"health\"") {
        println!(
            "{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"h1\",\"grants_readiness\":false,\"result\":{{\"status\":\"healthy\"}}}}"
        );
        return;
    }
    if input.contains("\"schema\":\"decapod.continuation-observation.v1\"") {
        println!(
            "{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"cont-1\",\"grants_readiness\":false,\"result\":{{\"schema\":\"decapod.continuation-proposal.v1\",\"proposal_kind\":\"readback\",\"target_logical_step_ref\":\"step_b\",\"target_attempt_ref\":\"att_b_1\",\"reason_code\":\"DISPATCHED_REPLY_MISSING_READBACK\",\"reason\":\"Readback step_b att_b_1 with zero dispatches.\",\"supporting_refs\":[\"ev_1\",\"ev_2\"],\"validity_conditions\":{{\"required_run_ref\":\"run_opaque_09\",\"required_generation\":3,\"required_input_revision\":\"sha256:rev_b_1\",\"required_cursor_sequence\":2,\"expires_at_secs\":20000}},\"bounds\":{{\"max_candidates\":1,\"max_output_bytes\":65536,\"max_supporting_refs\":32}},\"unavailable_observations\":[\"remote_executor_reply\"],\"grants_readiness\":false,\"side_effects_performed\":0}}}}"
        );
        return;
    }
    // Unmodified legacy v1 observe_delta caller
    println!(
        "{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"leg-1\",\"grants_readiness\":false,\"result\":{{\"delta_nodes\":0}}}}"
    );
}
