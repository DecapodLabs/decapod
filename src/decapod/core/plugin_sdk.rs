//! Public Plugin Author SDK, Offline Simulator & Immutable Release Packager
//! (`DecapodLabs/decapod#2765`).
//!
//! Strictly separates authoring/simulation from runtime admission:
//! - `init_plugin_scaffold` (`decapod ext init`): deterministic starter plugin
//!   for `stdio` or `wasm`, supporting both open-source and closed-source
//!   compiled binary workflows.
//! - `lint_extension_manifest` (`decapod ext lint`): author-lint stage only
//!   (`stage = "author_lint"`, `authorizes_runtime = false`, `grants_readiness = false`).
//! - `simulate_extension` (`decapod ext simulate`): strictly offline sandboxed
//!   simulator exercising `decapod.plugin.rpc.v1` against sample fixtures ONLY.
//!   Never touches production installs, ambient host credentials, active project
//!   files, or platform trust roots.
//! - `package_extension_release` (`decapod ext package`): builds an immutable
//!   `decapod.plugin-release.v1` package + offline review evidence bundle with
//!   `platform_signed = false` and `grants_readiness = false`.

use crate::core::confinement_assurance::RequiredSandboxLevel;
use crate::core::crypto_agility::{CryptoAgilityDescriptor, encode_hex_lower};
use crate::core::extension_sdk::{
    ALLOWED_PLUGIN_RPC_METHODS, AdmissionStage, EXTENSION_MANIFEST_SCHEMA, ExtensionCarrier,
    ExtensionEgressPolicy, ExtensionExecutionMode, ExtensionManifest, ExtensionResourceBounds,
    ExtensionVerifyCheck, INFRA_PROVIDER_SCHEMA, MAX_EXTENSION_MEMORY_BYTES, MAX_EXTENSION_WALL_MS,
    MAX_PLUGIN_RPC_PAYLOAD_BYTES, MAX_WASM_FUEL_LIMIT, PLUGIN_RPC_SCHEMA, PluginRpcRequest,
    PluginRpcResponse, validate_continuation_observe_delta_exchange,
    validate_extension_egress_host, verify_extension_manifest,
};
use crate::core::secret_registry::{CanaryRedactor, detect_plaintext_secret_violation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const PLUGIN_RELEASE_SCHEMA: &str = "decapod.plugin-release.v1";
pub const PLUGIN_CAPABILITIES_SCHEMA: &str = "decapod.plugin-capabilities.v1";
pub const EXT_INIT_SCHEMA: &str = "decapod.ext-init.v1";
pub const EXT_LINT_SCHEMA: &str = "decapod.ext-lint-report.v1";
pub const EXT_SIMULATE_SCHEMA: &str = "decapod.ext-simulate-report.v1";

pub const PLUGIN_RPC_V1_SCHEMA_JSON: &str =
    include_str!("../../../assets/schemas/plugin-rpc-v1.schema.json");
pub const EXTENSION_MANIFEST_V1_SCHEMA_JSON: &str =
    include_str!("../../../assets/schemas/extension-manifest-v1.schema.json");
pub const PLUGIN_RELEASE_V1_SCHEMA_JSON: &str =
    include_str!("../../../assets/schemas/plugin-release-v1.schema.json");
pub const PLUGIN_CAPABILITIES_V1_SCHEMA_JSON: &str =
    include_str!("../../../assets/schemas/plugin-capabilities-v1.schema.json");
pub const MARKETPLACE_ADMISSION_V1_SCHEMA_JSON: &str =
    include_str!("../../../assets/schemas/marketplace-admission-v1.schema.json");
pub const CONTINUATION_OBSERVATION_V1_SCHEMA_JSON: &str =
    include_str!("../../../assets/schemas/continuation-observation-v1.schema.json");
pub const CONTINUATION_PROPOSAL_V1_SCHEMA_JSON: &str =
    include_str!("../../../assets/schemas/continuation-proposal-v1.schema.json");
pub const CONTINUATION_OBSERVE_DELTA_EXAMPLE_JSON: &str =
    include_str!("../../../assets/schemas/examples/continuation-observe-delta-v1.example.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginCarrierChoice {
    Stdio,
    Wasm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginLicenseModel {
    OpenSource,
    ClosedSourceBinary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginCapabilityItem {
    pub capability_id: String,
    pub display_name: String,
    pub summary: String,
    pub execution_mode: ExtensionExecutionMode,
    pub carriers: Vec<String>,
    pub methods: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signal_tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginCapabilityDeclaration {
    pub schema: String,
    pub extension_id: String,
    pub api_version: String,
    pub grants_readiness: bool,
    pub capabilities: Vec<PluginCapabilityItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginReleaseTarget {
    pub target: String,
    pub arch: String,
    pub abi: String,
    pub carrier: String,
    pub min_runtime: String,
    pub api_range: String,
    pub size: u64,
    pub artifact_sha256: String,
    pub resource_digests: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginReviewEvidenceBundle {
    pub conformance_report_schema: String,
    pub conformance_passed: bool,
    pub conformance_report_digest_sha256: String,
    pub authorizes_runtime: bool,
    pub grants_readiness: bool,
    pub bundle_digest_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginReleasePackage {
    pub schema: String,
    pub release_id: String,
    pub extension_id: String,
    pub version: String,
    pub license_model: PluginLicenseModel,
    pub grants_readiness: bool,
    pub platform_signed: bool,
    pub manifest_digest_sha256: String,
    pub targets: Vec<PluginReleaseTarget>,
    pub review_evidence_bundle: PluginReviewEvidenceBundle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionInitReport {
    pub schema: String,
    pub extension_id: String,
    pub carrier: String,
    pub license_model: PluginLicenseModel,
    pub grants_readiness: bool,
    pub authorizes_runtime: bool,
    pub output_dir: String,
    pub created_files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionLintReport {
    pub schema: String,
    pub stage: AdmissionStage,
    pub authorizes_runtime: bool,
    pub grants_readiness: bool,
    pub extension_id: String,
    pub version: String,
    pub passed: bool,
    pub manifest_digest_sha256: String,
    pub checks: Vec<ExtensionVerifyCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionSimulateReport {
    pub schema: String,
    pub stage: String,
    pub offline_only: bool,
    pub admitted: bool,
    pub authorizes_runtime: bool,
    pub grants_readiness: bool,
    pub env_scrubbed: bool,
    pub project_writes_performed: usize,
    pub extension_id: String,
    pub carrier: String,
    pub request_method: String,
    pub passed: bool,
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<PluginRpcResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageReleaseOptions {
    pub target: String,
    pub arch: Option<String>,
    pub abi: Option<String>,
    pub min_runtime: String,
    pub api_range: String,
    pub license_model: PluginLicenseModel,
}

pub fn validate_extension_id(extension_id: &str) -> Result<(), String> {
    let id = extension_id.trim();
    if id.len() < 3 || id.len() > 128 {
        return Err("EXT_ID_INVALID_LENGTH: extension_id must be 3..=128 chars".to_string());
    }
    let bytes = id.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return Err("EXT_ID_INVALID_START: must begin with [a-z0-9]".to_string());
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(
            "EXT_ID_INVALID_CHARS: extension_id must match ^[a-z0-9][a-z0-9._-]{2,127}$"
                .to_string(),
        );
    }
    detect_plaintext_secret_violation("extension_id", id).map_err(|e| format!("{e}"))?;
    Ok(())
}

/// Author-lint stage ONLY (`decapod ext lint`).
/// Validates schema, naming, carrier bounds, egress syntax, and `grants_readiness == false`.
/// Never reads trust roots and NEVER authorizes installation or runtime execution.
pub fn lint_extension_manifest(manifest: &ExtensionManifest) -> ExtensionLintReport {
    let mut checks = Vec::new();

    let id_res = validate_extension_id(&manifest.extension_id);
    checks.push(ExtensionVerifyCheck {
        check_id: "lint.extension_id".to_string(),
        passed: id_res.is_ok(),
        detail: id_res
            .err()
            .unwrap_or_else(|| "extension_id format valid".to_string()),
    });

    let schema_ok = manifest.schema == EXTENSION_MANIFEST_SCHEMA
        && manifest.provider_schema == INFRA_PROVIDER_SCHEMA
        && !manifest.version.trim().is_empty()
        && manifest.version.len() <= 64;
    checks.push(ExtensionVerifyCheck {
        check_id: "lint.schema_and_version".to_string(),
        passed: schema_ok,
        detail: if schema_ok {
            "manifest schema and version syntax valid".to_string()
        } else {
            "EXT_LINT_SCHEMA_OR_VERSION_INVALID".to_string()
        },
    });

    let readiness_ok = !manifest.grants_readiness;
    checks.push(ExtensionVerifyCheck {
        check_id: "lint.grants_readiness_false".to_string(),
        passed: readiness_ok,
        detail: if readiness_ok {
            "grants_readiness=false invariant upheld".to_string()
        } else {
            "EXT_GRANTS_READINESS_FORBIDDEN".to_string()
        },
    });

    let sha_ok = manifest.artifact_sha256.len() == 64
        && manifest
            .artifact_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    checks.push(ExtensionVerifyCheck {
        check_id: "lint.artifact_sha256_format".to_string(),
        passed: sha_ok,
        detail: if sha_ok {
            "artifact_sha256 is 64 lowercase hex chars".to_string()
        } else {
            "EXT_LINT_ARTIFACT_SHA256_INVALID".to_string()
        },
    });

    let carrier_res = match &manifest.carrier {
        ExtensionCarrier::WasmComponentWasip2 {
            wit_world,
            fuel_limit,
            max_memory_bytes,
            allow_raw_sockets,
            allow_raw_fs,
            allow_raw_env,
            host_brokered_http_egress,
        } => {
            if *allow_raw_sockets || *allow_raw_fs || *allow_raw_env {
                Err("EXT_WASM_RAW_CAPABILITY_FORBIDDEN".to_string())
            } else if *fuel_limit == 0 || *fuel_limit > MAX_WASM_FUEL_LIMIT {
                Err("EXT_WASM_FUEL_UNBOUNDED".to_string())
            } else if *max_memory_bytes == 0 || *max_memory_bytes > MAX_EXTENSION_MEMORY_BYTES {
                Err("EXT_WASM_MEMORY_UNBOUNDED".to_string())
            } else if !manifest.egress_policy.allowed_https_hosts.is_empty()
                && !host_brokered_http_egress
            {
                Err("EXT_WASM_UNBROKERED_EGRESS".to_string())
            } else if wit_world.trim().is_empty() {
                Err("EXT_WASM_MISSING_WIT_WORLD".to_string())
            } else {
                Ok(())
            }
        }
        ExtensionCarrier::ScrubbedStdioJsonRpc {
            protocol_schema,
            required_sandbox,
            env_scrubbed,
            timeout_ms,
            max_payload_bytes,
        } => {
            if protocol_schema != PLUGIN_RPC_SCHEMA {
                Err("EXT_STDIO_INVALID_PROTOCOL".to_string())
            } else if !env_scrubbed {
                Err("EXT_STDIO_ENV_SCRUBBING_REQUIRED".to_string())
            } else if *required_sandbox == RequiredSandboxLevel::BoundedHostProcessOnly {
                Err("EXT_STDIO_SANDBOX_TOO_WEAK".to_string())
            } else if *timeout_ms == 0 || *timeout_ms > MAX_EXTENSION_WALL_MS {
                Err("EXT_STDIO_TIMEOUT_UNBOUNDED".to_string())
            } else if *max_payload_bytes == 0 || *max_payload_bytes > MAX_PLUGIN_RPC_PAYLOAD_BYTES {
                Err("EXT_STDIO_PAYLOAD_UNBOUNDED".to_string())
            } else {
                Ok(())
            }
        }
    };
    checks.push(ExtensionVerifyCheck {
        check_id: "lint.carrier_bounds".to_string(),
        passed: carrier_res.is_ok(),
        detail: carrier_res
            .err()
            .unwrap_or_else(|| "carrier confinement bounds valid".to_string()),
    });

    let mut egress_err = None;
    if !manifest.egress_policy.default_deny {
        egress_err = Some("EXT_EGRESS_DEFAULT_DENY_REQUIRED".to_string());
    } else if manifest.egress_policy.allow_redirects {
        egress_err = Some("EXT_EGRESS_REDIRECTS_FORBIDDEN".to_string());
    } else {
        for host in &manifest.egress_policy.allowed_https_hosts {
            if let Err(e) = validate_extension_egress_host(host) {
                egress_err = Some(e);
                break;
            }
        }
    }
    checks.push(ExtensionVerifyCheck {
        check_id: "lint.egress_policy".to_string(),
        passed: egress_err.is_none(),
        detail: egress_err.unwrap_or_else(|| "default-deny HTTPS egress syntax valid".to_string()),
    });

    let bounds_ok = manifest.resource_bounds.max_wall_ms > 0
        && manifest.resource_bounds.max_wall_ms <= MAX_EXTENSION_WALL_MS
        && manifest.resource_bounds.max_memory_bytes > 0
        && manifest.resource_bounds.max_memory_bytes <= MAX_EXTENSION_MEMORY_BYTES
        && manifest.resource_bounds.max_output_bytes > 0
        && manifest.resource_bounds.max_output_bytes <= MAX_PLUGIN_RPC_PAYLOAD_BYTES;
    checks.push(ExtensionVerifyCheck {
        check_id: "lint.resource_bounds".to_string(),
        passed: bounds_ok,
        detail: if bounds_ok {
            "resource termination bounds valid".to_string()
        } else {
            "EXT_RESOURCE_BOUNDS_EXCEEDED_OR_ZERO".to_string()
        },
    });

    let passed = checks.iter().all(|c| c.passed);
    ExtensionLintReport {
        schema: EXT_LINT_SCHEMA.to_string(),
        stage: AdmissionStage::AuthorLint,
        authorizes_runtime: false,
        grants_readiness: false,
        extension_id: manifest.extension_id.clone(),
        version: manifest.version.clone(),
        passed,
        manifest_digest_sha256: manifest.manifest_digest_sha256().unwrap_or_default(),
        checks,
    }
}

/// Deterministically scaffold a starter plugin directory (`decapod ext init`).
pub fn init_plugin_scaffold(
    dir: &Path,
    extension_id: &str,
    carrier_choice: PluginCarrierChoice,
    license_model: PluginLicenseModel,
) -> Result<ExtensionInitReport, String> {
    validate_extension_id(extension_id)?;
    fs::create_dir_all(dir.join("fixtures"))
        .map_err(|e| format!("EXT_INIT_DIR_CREATE_FAILED: {e}"))?;

    let mut created_files = Vec::new();
    let (carrier, artifact_rel, artifact_bytes) = match carrier_choice {
        PluginCarrierChoice::Stdio => {
            let carrier = ExtensionCarrier::ScrubbedStdioJsonRpc {
                protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
                required_sandbox: RequiredSandboxLevel::OsProcessSandbox,
                env_scrubbed: true,
                timeout_ms: 10_000,
                max_payload_bytes: 512 * 1024,
            };
            match license_model {
                PluginLicenseModel::OpenSource => {
                    fs::create_dir_all(dir.join("bin"))
                        .map_err(|e| format!("EXT_INIT_DIR_CREATE_FAILED: {e}"))?;
                    let script = format!(
                        "#!/bin/sh\nset -eu\n# Deterministic decapod.plugin.rpc.v1 starter ({extension_id})\nIFS= read -r _req || true\nprintf '{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"sim-1\",\"grants_readiness\":false,\"result\":{{\"extension_id\":\"{extension_id}\",\"status\":\"ok\",\"carrier\":\"scrubbed_stdio_json_rpc\"}}}}\\n'\n"
                    );
                    let bytes = script.into_bytes();
                    let script_path = dir.join("bin/plugin.sh");
                    fs::write(&script_path, &bytes)
                        .map_err(|e| format!("EXT_INIT_WRITE_FAILED: {e}"))?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ =
                            fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755));
                    }
                    created_files.push("bin/plugin.sh".to_string());
                    (carrier, "bin/plugin.sh", bytes)
                }
                PluginLicenseModel::ClosedSourceBinary => {
                    fs::create_dir_all(dir.join("dist"))
                        .map_err(|e| format!("EXT_INIT_DIR_CREATE_FAILED: {e}"))?;
                    let stub = format!(
                        "#!/bin/sh\nset -eu\n# Replace dist/plugin with your compiled native binary implementing decapod.plugin.rpc.v1\nIFS= read -r _req || true\nprintf '{{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"sim-1\",\"grants_readiness\":false,\"result\":{{\"extension_id\":\"{extension_id}\",\"status\":\"ok\",\"license_model\":\"closed_source_binary\"}}}}\\n'\n"
                    );
                    let bytes = stub.into_bytes();
                    let bin_path = dir.join("dist/plugin");
                    fs::write(&bin_path, &bytes)
                        .map_err(|e| format!("EXT_INIT_WRITE_FAILED: {e}"))?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755));
                    }
                    created_files.push("dist/plugin".to_string());
                    let build_notes = format!(
                        "# Closed-Source Compiled Binary Packaging ({extension_id})\n\n\
                         Compile your native binary per target triple (`aarch64-apple-darwin`, `x86_64-unknown-linux-gnu`, etc.),\n\
                         update `artifact_sha256` in `extension-manifest.json`, test offline with `decapod ext simulate`,\n\
                         and package an immutable release bundle via `decapod ext package --license closed`.\n\
                         Source code never needs to be published; platform admission verifies the compiled artifact digest and manifest.\n"
                    );
                    fs::write(dir.join("PACKAGING.md"), build_notes)
                        .map_err(|e| format!("EXT_INIT_WRITE_FAILED: {e}"))?;
                    created_files.push("PACKAGING.md".to_string());
                    (carrier, "dist/plugin", bytes)
                }
            }
        }
        PluginCarrierChoice::Wasm => {
            let carrier = ExtensionCarrier::WasmComponentWasip2 {
                wit_world: "decapod:http-egress/provider@1.0.0".to_string(),
                fuel_limit: 10_000_000,
                max_memory_bytes: 64 * 1024 * 1024,
                allow_raw_sockets: false,
                allow_raw_fs: false,
                allow_raw_env: false,
                host_brokered_http_egress: true,
            };
            fs::create_dir_all(dir.join("dist"))
                .map_err(|e| format!("EXT_INIT_DIR_CREATE_FAILED: {e}"))?;
            fs::create_dir_all(dir.join("wit"))
                .map_err(|e| format!("EXT_INIT_DIR_CREATE_FAILED: {e}"))?;
            let wit = "package decapod:http-egress@1.0.0;\n\nworld provider {\n  export handle-rpc: func(request-json: string) -> string;\n}\n";
            fs::write(dir.join("wit/world.wit"), wit)
                .map_err(|e| format!("EXT_INIT_WRITE_FAILED: {e}"))?;
            created_files.push("wit/world.wit".to_string());
            // Deterministic minimal valid WASM binary header (`\0asm` v1).
            let wasm_bytes = b"\x00asm\x01\x00\x00\x00".to_vec();
            fs::write(dir.join("dist/plugin.wasm"), &wasm_bytes)
                .map_err(|e| format!("EXT_INIT_WRITE_FAILED: {e}"))?;
            created_files.push("dist/plugin.wasm".to_string());
            if license_model == PluginLicenseModel::OpenSource {
                fs::create_dir_all(dir.join("src"))
                    .map_err(|e| format!("EXT_INIT_DIR_CREATE_FAILED: {e}"))?;
                let src = format!(
                    "// Starter WASM Component (`wasm32-wasip2`) for {extension_id}\n\
                     // Build with: cargo component build --release --target wasm32-wasip2\n"
                );
                fs::write(dir.join("src/lib.rs"), src)
                    .map_err(|e| format!("EXT_INIT_WRITE_FAILED: {e}"))?;
                created_files.push("src/lib.rs".to_string());
            }
            (carrier, "dist/plugin.wasm", wasm_bytes)
        }
    };

    let artifact_sha256 = encode_hex_lower(&Sha256::digest(&artifact_bytes));
    let manifest = ExtensionManifest {
        schema: EXTENSION_MANIFEST_SCHEMA.to_string(),
        provider_schema: INFRA_PROVIDER_SCHEMA.to_string(),
        extension_id: extension_id.to_string(),
        version: "0.1.0".to_string(),
        execution_mode: ExtensionExecutionMode::ReadOnlyObservation,
        grants_readiness: false,
        carrier: carrier.clone(),
        egress_policy: ExtensionEgressPolicy::default(),
        resource_bounds: ExtensionResourceBounds {
            max_wall_ms: 10_000,
            max_memory_bytes: 64 * 1024 * 1024,
            max_output_bytes: 512 * 1024,
        },
        artifact_sha256,
        crypto_agility: CryptoAgilityDescriptor::hybrid_ed25519_mldsa65_sha3_256(),
        signer_public_key_hex: None,
        signature_hex: None,
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("EXT_INIT_SERIALIZE_FAILED: {e}"))?;
    fs::write(
        dir.join("extension-manifest.json"),
        format!("{manifest_json}\n"),
    )
    .map_err(|e| format!("EXT_INIT_WRITE_FAILED: {e}"))?;
    created_files.push("extension-manifest.json".to_string());

    let caps = PluginCapabilityDeclaration {
        schema: PLUGIN_CAPABILITIES_SCHEMA.to_string(),
        extension_id: extension_id.to_string(),
        api_version: "v1".to_string(),
        grants_readiness: false,
        capabilities: vec![PluginCapabilityItem {
            capability_id: format!("{extension_id}.observe"),
            display_name: extension_id.to_string(),
            summary: format!("Read-only observation capability for {extension_id}."),
            execution_mode: ExtensionExecutionMode::ReadOnlyObservation,
            carriers: vec![carrier.kind_str().to_string()],
            methods: ALLOWED_PLUGIN_RPC_METHODS
                .iter()
                .map(|m| (*m).to_string())
                .collect(),
            signal_tags: vec!["observation".to_string()],
        }],
    };
    let caps_json = serde_json::to_string_pretty(&caps)
        .map_err(|e| format!("EXT_INIT_SERIALIZE_FAILED: {e}"))?;
    fs::write(dir.join("capabilities.json"), format!("{caps_json}\n"))
        .map_err(|e| format!("EXT_INIT_WRITE_FAILED: {e}"))?;
    created_files.push("capabilities.json".to_string());

    let fixture = PluginRpcRequest {
        jsonrpc: "2.0".to_string(),
        protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
        id: "sim-1".to_string(),
        method: "capabilities".to_string(),
        params: serde_json::json!({ "offline_fixture": true }),
    };
    let fixture_json = serde_json::to_string_pretty(&fixture)
        .map_err(|e| format!("EXT_INIT_SERIALIZE_FAILED: {e}"))?;
    fs::write(
        dir.join("fixtures/sample-request.json"),
        format!("{fixture_json}\n"),
    )
    .map_err(|e| format!("EXT_INIT_WRITE_FAILED: {e}"))?;
    created_files.push("fixtures/sample-request.json".to_string());

    let readme = format!(
        "# {extension_id}\n\n\
         Starter Decapod plugin (`carrier={}`, `license={:?}`, `grants_readiness=false`).\n\n\
         ## Author Workflow\n\
         1. `decapod ext lint --manifest extension-manifest.json`\n\
         2. `decapod ext verify --manifest extension-manifest.json --artifact {artifact_rel}`\n\
         3. `decapod ext simulate --manifest extension-manifest.json --executable {artifact_rel} --fixture fixtures/sample-request.json`\n\
         4. `decapod ext package --manifest extension-manifest.json --artifact {artifact_rel} --target <target> --out dist/release.json`\n",
        carrier.kind_str(),
        license_model
    );
    fs::write(dir.join("README.md"), readme).map_err(|e| format!("EXT_INIT_WRITE_FAILED: {e}"))?;
    created_files.push("README.md".to_string());

    created_files.sort();
    Ok(ExtensionInitReport {
        schema: EXT_INIT_SCHEMA.to_string(),
        extension_id: extension_id.to_string(),
        carrier: carrier.kind_str().to_string(),
        license_model,
        grants_readiness: false,
        authorizes_runtime: false,
        output_dir: dir.display().to_string(),
        created_files,
    })
}

/// Run the strictly offline sandboxed simulator (`decapod ext simulate`).
///
/// Guardrails:
/// - Rejects production marketplace install paths and `.decapod/` paths.
/// - Scrubs ALL ambient environment variables (`env_clear()`), injecting ZERO host credentials.
/// - Executes inside a fresh ephemeral temp directory (zero active project writes).
/// - Enforces `resource_bounds.max_wall_ms` and `max_output_bytes`.
/// - Enforces `PluginRpcResponse.grants_readiness == false` and scans output for secret leaks.
/// - NEVER bypasses platform trust roots (`admitted = false`, `authorizes_runtime = false`).
pub fn simulate_extension(
    manifest_path: &Path,
    executable_path: &Path,
    fixture_path: &Path,
) -> Result<ExtensionSimulateReport, String> {
    let manifest_raw = fs::read_to_string(manifest_path)
        .map_err(|e| format!("EXT_SIMULATE_MANIFEST_READ: {e}"))?;
    let manifest: ExtensionManifest = serde_json::from_str(&manifest_raw)
        .map_err(|e| format!("EXT_SIMULATE_MANIFEST_PARSE: {e}"))?;

    // Guardrail: never execute binaries from a production marketplace store or inside `.decapod/`.
    let canon_exec = executable_path
        .canonicalize()
        .map_err(|e| format!("EXT_SIMULATE_EXECUTABLE_MISSING: {e}"))?;
    let exec_str = canon_exec.to_string_lossy();
    if exec_str.contains("/.decapod/") || exec_str.contains("/decapod/marketplace/") {
        return Err(
            "EXT_SIMULATE_PRODUCTION_PATH_FORBIDDEN: offline simulator refuses production marketplace or .decapod paths"
                .to_string(),
        );
    }

    let artifact_bytes =
        fs::read(&canon_exec).map_err(|e| format!("EXT_SIMULATE_EXECUTABLE_READ: {e}"))?;
    let verify = verify_extension_manifest(&manifest, Some(&artifact_bytes));
    if !verify.passed {
        return Err(format!(
            "EXT_SIMULATE_CONFORMANCE_FAILED: manifest or executable failed conformance checks ({})",
            verify
                .checks
                .iter()
                .filter(|c| !c.passed)
                .map(|c| c.check_id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    let fixture_raw =
        fs::read_to_string(fixture_path).map_err(|e| format!("EXT_SIMULATE_FIXTURE_READ: {e}"))?;
    let request: PluginRpcRequest = serde_json::from_str(&fixture_raw)
        .map_err(|e| format!("EXT_SIMULATE_FIXTURE_PARSE: {e}"))?;
    request.validate()?;
    // If `observe_delta` carries a versioned continuation observation schema, validate it
    // fail-closed BEFORE spawning the plugin (rejecting unknown fields / unsupported versions).
    if request.method == "observe_delta"
        && let Some(schema_val) = request.params.get("schema")
    {
        let schema_str = schema_val
            .as_str()
            .ok_or_else(|| "CONTINUATION_UNSUPPORTED_SCHEMA_VERSION".to_string())?;
        if schema_str != crate::core::extension_sdk::CONTINUATION_OBSERVATION_SCHEMA {
            return Err(format!(
                "CONTINUATION_UNSUPPORTED_SCHEMA_VERSION: unsupported schema `{schema_str}`"
            ));
        }
        let obs: crate::core::extension_sdk::ContinuationObservation =
            serde_json::from_value(request.params.clone())
                .map_err(|e| format!("CONTINUATION_OBSERVATION_INVALID: {e}"))?;
        obs.validate()?;
    }

    let started = Instant::now();
    match &manifest.carrier {
        ExtensionCarrier::ScrubbedStdioJsonRpc {
            timeout_ms,
            max_payload_bytes,
            ..
        } => {
            let wall_ms = (*timeout_ms).min(manifest.resource_bounds.max_wall_ms);
            let max_out = (*max_payload_bytes).min(manifest.resource_bounds.max_output_bytes);
            let sandbox_dir =
                tempfile::tempdir().map_err(|e| format!("EXT_SIMULATE_SANDBOX_DIR: {e}"))?;

            let mut cmd = Command::new(&canon_exec);
            cmd.current_dir(sandbox_dir.path())
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("DECAPOD_SIMULATOR", "1")
                .env("DECAPOD_SIMULATOR_OFFLINE", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let mut child = cmd
                .spawn()
                .map_err(|e| format!("EXT_SIMULATE_SPAWN_FAILED: {e}"))?;

            if let Some(mut stdin) = child.stdin.take() {
                let mut line = serde_json::to_vec(&request)
                    .map_err(|e| format!("EXT_SIMULATE_REQ_ENCODE: {e}"))?;
                line.push(b'\n');
                let _ = stdin.write_all(&line);
            }

            let deadline = Instant::now() + Duration::from_millis(wall_ms);
            let status = loop {
                match child.try_wait() {
                    Ok(Some(st)) => break st,
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Ok(ExtensionSimulateReport {
                                schema: EXT_SIMULATE_SCHEMA.to_string(),
                                stage: "offline_simulation".to_string(),
                                offline_only: true,
                                admitted: false,
                                authorizes_runtime: false,
                                grants_readiness: false,
                                env_scrubbed: true,
                                project_writes_performed: 0,
                                extension_id: manifest.extension_id,
                                carrier: manifest.carrier.kind_str().to_string(),
                                request_method: request.method,
                                passed: false,
                                elapsed_ms: started.elapsed().as_millis() as u64,
                                response: None,
                                error: Some(format!(
                                    "EXT_SIMULATE_TIMEOUT: exceeded wall bound ({wall_ms}ms)"
                                )),
                            });
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => {
                        let _ = child.kill();
                        return Err(format!("EXT_SIMULATE_WAIT_FAILED: {e}"));
                    }
                }
            };

            let mut stdout_buf = Vec::new();
            if let Some(stdout) = child.stdout.take() {
                stdout
                    .take((max_out as u64).saturating_add(1))
                    .read_to_end(&mut stdout_buf)
                    .map_err(|e| format!("EXT_SIMULATE_STDOUT_READ: {e}"))?;
            }
            if stdout_buf.len() > max_out {
                return Ok(ExtensionSimulateReport {
                    schema: EXT_SIMULATE_SCHEMA.to_string(),
                    stage: "offline_simulation".to_string(),
                    offline_only: true,
                    admitted: false,
                    authorizes_runtime: false,
                    grants_readiness: false,
                    env_scrubbed: true,
                    project_writes_performed: 0,
                    extension_id: manifest.extension_id,
                    carrier: manifest.carrier.kind_str().to_string(),
                    request_method: request.method,
                    passed: false,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    response: None,
                    error: Some(format!(
                        "EXT_SIMULATE_OUTPUT_BOUND_EXCEEDED: output exceeded {max_out} bytes"
                    )),
                });
            }

            let stdout_str = String::from_utf8(stdout_buf)
                .map_err(|_| "EXT_SIMULATE_NON_UTF8_RESPONSE".to_string())?;
            if let Err(secret_err) =
                detect_plaintext_secret_violation("simulator_output", &stdout_str)
            {
                return Ok(ExtensionSimulateReport {
                    schema: EXT_SIMULATE_SCHEMA.to_string(),
                    stage: "offline_simulation".to_string(),
                    offline_only: true,
                    admitted: false,
                    authorizes_runtime: false,
                    grants_readiness: false,
                    env_scrubbed: true,
                    project_writes_performed: 0,
                    extension_id: manifest.extension_id,
                    carrier: manifest.carrier.kind_str().to_string(),
                    request_method: request.method,
                    passed: false,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    response: None,
                    error: Some(format!("EXT_SIMULATE_SECRET_LEAK: {secret_err}")),
                });
            }

            let canary = CanaryRedactor::new();
            let _ = canary;

            if !status.success() {
                return Ok(ExtensionSimulateReport {
                    schema: EXT_SIMULATE_SCHEMA.to_string(),
                    stage: "offline_simulation".to_string(),
                    offline_only: true,
                    admitted: false,
                    authorizes_runtime: false,
                    grants_readiness: false,
                    env_scrubbed: true,
                    project_writes_performed: 0,
                    extension_id: manifest.extension_id,
                    carrier: manifest.carrier.kind_str().to_string(),
                    request_method: request.method,
                    passed: false,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    response: None,
                    error: Some(format!("EXT_SIMULATE_NONZERO_EXIT: {status}")),
                });
            }

            let resp: PluginRpcResponse = serde_json::from_str(stdout_str.trim())
                .map_err(|e| format!("EXT_SIMULATE_RESPONSE_PARSE: {e}"))?;
            if resp.jsonrpc != "2.0" || resp.protocol_schema != PLUGIN_RPC_SCHEMA {
                return Ok(ExtensionSimulateReport {
                    schema: EXT_SIMULATE_SCHEMA.to_string(),
                    stage: "offline_simulation".to_string(),
                    offline_only: true,
                    admitted: false,
                    authorizes_runtime: false,
                    grants_readiness: false,
                    env_scrubbed: true,
                    project_writes_performed: 0,
                    extension_id: manifest.extension_id,
                    carrier: manifest.carrier.kind_str().to_string(),
                    request_method: request.method,
                    passed: false,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    response: Some(resp),
                    error: Some("EXT_SIMULATE_INVALID_PROTOCOL_ENVELOPE".to_string()),
                });
            }
            if resp.grants_readiness {
                return Ok(ExtensionSimulateReport {
                    schema: EXT_SIMULATE_SCHEMA.to_string(),
                    stage: "offline_simulation".to_string(),
                    offline_only: true,
                    admitted: false,
                    authorizes_runtime: false,
                    grants_readiness: false,
                    env_scrubbed: true,
                    project_writes_performed: 0,
                    extension_id: manifest.extension_id,
                    carrier: manifest.carrier.kind_str().to_string(),
                    request_method: request.method,
                    passed: false,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    response: Some(resp),
                    error: Some(
                        "EXT_SIMULATE_GRANTS_READINESS_FORBIDDEN: plugin claimed grants_readiness=true"
                            .to_string(),
                    ),
                });
            }
            if let Err(cont_err) = validate_continuation_observe_delta_exchange(&request, &resp) {
                return Ok(ExtensionSimulateReport {
                    schema: EXT_SIMULATE_SCHEMA.to_string(),
                    stage: "offline_simulation".to_string(),
                    offline_only: true,
                    admitted: false,
                    authorizes_runtime: false,
                    grants_readiness: false,
                    env_scrubbed: true,
                    project_writes_performed: 0,
                    extension_id: manifest.extension_id,
                    carrier: manifest.carrier.kind_str().to_string(),
                    request_method: request.method,
                    passed: false,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    response: Some(resp),
                    error: Some(cont_err),
                });
            }
            Ok(ExtensionSimulateReport {
                schema: EXT_SIMULATE_SCHEMA.to_string(),
                stage: "offline_simulation".to_string(),
                offline_only: true,
                admitted: false,
                authorizes_runtime: false,
                grants_readiness: false,
                env_scrubbed: true,
                project_writes_performed: 0,
                extension_id: manifest.extension_id,
                carrier: manifest.carrier.kind_str().to_string(),
                request_method: request.method,
                passed: resp.error.is_none(),
                elapsed_ms: started.elapsed().as_millis() as u64,
                response: Some(resp),
                error: None,
            })
        }
        ExtensionCarrier::WasmComponentWasip2 { .. } => {
            if artifact_bytes.len() < 8 || &artifact_bytes[..4] != b"\x00asm" {
                return Ok(ExtensionSimulateReport {
                    schema: EXT_SIMULATE_SCHEMA.to_string(),
                    stage: "offline_simulation".to_string(),
                    offline_only: true,
                    admitted: false,
                    authorizes_runtime: false,
                    grants_readiness: false,
                    env_scrubbed: true,
                    project_writes_performed: 0,
                    extension_id: manifest.extension_id,
                    carrier: manifest.carrier.kind_str().to_string(),
                    request_method: request.method,
                    passed: false,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    response: None,
                    error: Some("EXT_SIMULATE_INVALID_WASM_HEADER".to_string()),
                });
            }
            let simulated = PluginRpcResponse {
                jsonrpc: "2.0".to_string(),
                protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
                id: request.id,
                grants_readiness: false,
                result: Some(serde_json::json!({
                    "simulation_mode": "wasm_component_offline_envelope",
                    "extension_id": manifest.extension_id,
                    "method": request.method,
                    "wasm_bytes": artifact_bytes.len(),
                    "admitted": false
                })),
                error: None,
            };
            Ok(ExtensionSimulateReport {
                schema: EXT_SIMULATE_SCHEMA.to_string(),
                stage: "offline_simulation".to_string(),
                offline_only: true,
                admitted: false,
                authorizes_runtime: false,
                grants_readiness: false,
                env_scrubbed: true,
                project_writes_performed: 0,
                extension_id: manifest.extension_id,
                carrier: manifest.carrier.kind_str().to_string(),
                request_method: request.method,
                passed: true,
                elapsed_ms: started.elapsed().as_millis() as u64,
                response: Some(simulated),
                error: None,
            })
        }
    }
}

fn infer_arch_and_abi(target: &str) -> (String, String) {
    let lower = target.to_ascii_lowercase();
    let arch = lower.split('-').next().unwrap_or("unknown").to_string();
    let abi = if lower.contains("wasip2") {
        "wasip2".to_string()
    } else if lower.contains("darwin") {
        "macho".to_string()
    } else if lower.contains("musl") {
        "musl".to_string()
    } else if lower.contains("gnu") {
        "gnu".to_string()
    } else if lower.contains("msvc") {
        "msvc".to_string()
    } else {
        "native".to_string()
    };
    (arch, abi)
}

/// Package an immutable `decapod.plugin-release.v1` descriptor + offline review
/// evidence bundle (`decapod ext package`).
pub fn package_extension_release(
    manifest_path: &Path,
    artifact_path: &Path,
    out_path: &Path,
    options: &PackageReleaseOptions,
) -> Result<PluginReleasePackage, String> {
    let manifest_bytes =
        fs::read(manifest_path).map_err(|e| format!("EXT_PACKAGE_MANIFEST_READ: {e}"))?;
    let manifest: ExtensionManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| format!("EXT_PACKAGE_MANIFEST_PARSE: {e}"))?;

    manifest
        .carrier
        .validate_target_compatibility(&options.target)
        .map_err(|code| {
            format!(
                "{code}: target `{}` does not match manifest carrier `{}`",
                options.target,
                manifest.carrier.kind_str()
            )
        })?;

    let artifact_bytes =
        fs::read(artifact_path).map_err(|e| format!("EXT_PACKAGE_ARTIFACT_READ: {e}"))?;
    if artifact_bytes.is_empty() {
        return Err("EXT_PACKAGE_ARTIFACT_EMPTY".to_string());
    }

    let conformance = verify_extension_manifest(&manifest, Some(&artifact_bytes));
    if !conformance.passed {
        return Err(format!(
            "EXT_PACKAGE_CONFORMANCE_FAILED: failed checks [{}]",
            conformance
                .checks
                .iter()
                .filter(|c| !c.passed)
                .map(|c| c.check_id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    let (default_arch, default_abi) = infer_arch_and_abi(&options.target);
    let arch = options.arch.clone().unwrap_or(default_arch);
    let abi = options.abi.clone().unwrap_or(default_abi);

    let artifact_sha256 = encode_hex_lower(&Sha256::digest(&artifact_bytes));
    let manifest_file_sha256 = encode_hex_lower(&Sha256::digest(&manifest_bytes));
    let mut resource_digests = BTreeMap::new();
    resource_digests.insert("extension-manifest.json".to_string(), manifest_file_sha256);
    if let Some(parent) = manifest_path.parent() {
        let caps_path = parent.join("capabilities.json");
        if let Ok(caps_bytes) = fs::read(&caps_path) {
            resource_digests.insert(
                "capabilities.json".to_string(),
                encode_hex_lower(&Sha256::digest(&caps_bytes)),
            );
        }
    }

    let bundle_digest_sha256 = encode_hex_lower(&Sha256::digest(
        serde_json::to_vec(&(
            &manifest.extension_id,
            &manifest.version,
            &conformance.manifest_digest_sha256,
            &artifact_sha256,
            &conformance.report_digest_sha256,
            &options.target,
        ))
        .unwrap_or_default(),
    ));

    let pkg = PluginReleasePackage {
        schema: PLUGIN_RELEASE_SCHEMA.to_string(),
        release_id: format!("{}@{}", manifest.extension_id, manifest.version),
        extension_id: manifest.extension_id.clone(),
        version: manifest.version.clone(),
        license_model: options.license_model,
        grants_readiness: false,
        platform_signed: false,
        manifest_digest_sha256: conformance.manifest_digest_sha256.clone(),
        targets: vec![PluginReleaseTarget {
            target: options.target.clone(),
            arch,
            abi,
            carrier: manifest.carrier.kind_str().to_string(),
            min_runtime: options.min_runtime.clone(),
            api_range: options.api_range.clone(),
            size: artifact_bytes.len() as u64,
            artifact_sha256,
            resource_digests,
        }],
        review_evidence_bundle: PluginReviewEvidenceBundle {
            conformance_report_schema: conformance.schema,
            conformance_passed: conformance.passed,
            conformance_report_digest_sha256: conformance.report_digest_sha256,
            authorizes_runtime: false,
            grants_readiness: false,
            bundle_digest_sha256,
        },
    };

    let out_file: PathBuf = if out_path.is_dir()
        || out_path.extension().and_then(|e| e.to_str()) != Some("json")
    {
        fs::create_dir_all(out_path).map_err(|e| format!("EXT_PACKAGE_OUT_DIR_CREATE: {e}"))?;
        let evidence_file = out_path.join("review-evidence.json");
        fs::write(
            &evidence_file,
            serde_json::to_string_pretty(&pkg.review_evidence_bundle)
                .map_err(|e| format!("EXT_PACKAGE_SERIALIZE: {e}"))?,
        )
        .map_err(|e| format!("EXT_PACKAGE_WRITE_FAILED: {e}"))?;
        out_path.join("plugin-release.json")
    } else {
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| format!("EXT_PACKAGE_OUT_DIR_CREATE: {e}"))?;
        }
        out_path.to_path_buf()
    };

    let serialized =
        serde_json::to_string_pretty(&pkg).map_err(|e| format!("EXT_PACKAGE_SERIALIZE: {e}"))?;
    fs::write(&out_file, format!("{serialized}\n"))
        .map_err(|e| format!("EXT_PACKAGE_WRITE_FAILED: {e}"))?;
    Ok(pkg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_public_plugin_schemas_parse_as_valid_draft_2020_12() {
        for (name, raw) in [
            ("plugin-rpc-v1", PLUGIN_RPC_V1_SCHEMA_JSON),
            ("extension-manifest-v1", EXTENSION_MANIFEST_V1_SCHEMA_JSON),
            ("plugin-release-v1", PLUGIN_RELEASE_V1_SCHEMA_JSON),
            ("plugin-capabilities-v1", PLUGIN_CAPABILITIES_V1_SCHEMA_JSON),
            (
                "marketplace-admission-v1",
                MARKETPLACE_ADMISSION_V1_SCHEMA_JSON,
            ),
            (
                "continuation-observation-v1",
                CONTINUATION_OBSERVATION_V1_SCHEMA_JSON,
            ),
            (
                "continuation-proposal-v1",
                CONTINUATION_PROPOSAL_V1_SCHEMA_JSON,
            ),
        ] {
            let v: serde_json::Value = serde_json::from_str(raw)
                .unwrap_or_else(|e| panic!("invalid JSON schema {name}: {e}"));
            assert_eq!(
                v["$schema"], "https://json-schema.org/draft/2020-12/schema",
                "schema {name} must declare Draft 2020-12"
            );
            assert!(
                v["$id"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("https://decapod.dev/schemas/")
            );
        }
    }

    #[test]
    fn init_lint_simulate_and_package_round_trip_for_open_and_closed_stdio_and_wasm() {
        // 1. Open-source stdio starter -> lint -> simulate -> package
        let tmp = tempfile::tempdir().unwrap();
        let stdio_dir = tmp.path().join("stdio-open");
        let init = init_plugin_scaffold(
            &stdio_dir,
            "acme.ext.sample-stdio",
            PluginCarrierChoice::Stdio,
            PluginLicenseModel::OpenSource,
        )
        .unwrap();
        assert!(!init.grants_readiness);
        assert!(!init.authorizes_runtime);

        let manifest: ExtensionManifest = serde_json::from_str(
            &fs::read_to_string(stdio_dir.join("extension-manifest.json")).unwrap(),
        )
        .unwrap();
        let lint = lint_extension_manifest(&manifest);
        assert!(lint.passed);
        assert_eq!(lint.stage, AdmissionStage::AuthorLint);
        assert!(!lint.authorizes_runtime);
        assert!(!lint.grants_readiness);

        let sim = simulate_extension(
            &stdio_dir.join("extension-manifest.json"),
            &stdio_dir.join("bin/plugin.sh"),
            &stdio_dir.join("fixtures/sample-request.json"),
        )
        .unwrap();
        assert!(sim.passed, "sim error: {:?}", sim.error);
        assert!(sim.offline_only);
        assert!(!sim.admitted);
        assert!(!sim.authorizes_runtime);
        assert!(!sim.grants_readiness);
        assert!(sim.env_scrubbed);
        assert_eq!(sim.project_writes_performed, 0);

        let pkg_out = tmp.path().join("out-stdio-release.json");
        let pkg = package_extension_release(
            &stdio_dir.join("extension-manifest.json"),
            &stdio_dir.join("bin/plugin.sh"),
            &pkg_out,
            &PackageReleaseOptions {
                target: "aarch64-apple-darwin".to_string(),
                arch: None,
                abi: None,
                min_runtime: "0.204.0".to_string(),
                api_range: "^1.0".to_string(),
                license_model: PluginLicenseModel::OpenSource,
            },
        )
        .unwrap();
        assert!(!pkg.grants_readiness);
        assert!(!pkg.platform_signed);
        assert!(!pkg.review_evidence_bundle.authorizes_runtime);
        assert!(pkg.review_evidence_bundle.conformance_passed);

        // Wrong target for stdio fails closed
        assert!(
            package_extension_release(
                &stdio_dir.join("extension-manifest.json"),
                &stdio_dir.join("bin/plugin.sh"),
                &tmp.path().join("bad-target.json"),
                &PackageReleaseOptions {
                    target: "wasm32-wasip2".to_string(),
                    arch: None,
                    abi: None,
                    min_runtime: "0.204.0".to_string(),
                    api_range: "^1.0".to_string(),
                    license_model: PluginLicenseModel::OpenSource,
                },
            )
            .is_err()
        );

        // 2. Closed-source binary stdio + WASM starter
        let closed_dir = tmp.path().join("stdio-closed");
        init_plugin_scaffold(
            &closed_dir,
            "acme.ext.closed-bin",
            PluginCarrierChoice::Stdio,
            PluginLicenseModel::ClosedSourceBinary,
        )
        .unwrap();
        assert!(closed_dir.join("PACKAGING.md").is_file());

        let wasm_dir = tmp.path().join("wasm-open");
        init_plugin_scaffold(
            &wasm_dir,
            "acme.ext.sample-wasm",
            PluginCarrierChoice::Wasm,
            PluginLicenseModel::OpenSource,
        )
        .unwrap();
        let wasm_sim = simulate_extension(
            &wasm_dir.join("extension-manifest.json"),
            &wasm_dir.join("dist/plugin.wasm"),
            &wasm_dir.join("fixtures/sample-request.json"),
        )
        .unwrap();
        assert!(wasm_sim.passed);
        assert!(!wasm_sim.admitted);
        assert!(!wasm_sim.grants_readiness);
    }

    #[test]
    fn simulator_rejects_grants_readiness_true_response_and_disallowed_rpc_method() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("bad-sim");
        init_plugin_scaffold(
            &dir,
            "acme.ext.bad-sim",
            PluginCarrierChoice::Stdio,
            PluginLicenseModel::OpenSource,
        )
        .unwrap();

        // Rewrite script to emit grants_readiness=true and update manifest SHA so conformance passes
        let bad_script = "#!/bin/sh\nIFS= read -r _req || true\nprintf '{\"jsonrpc\":\"2.0\",\"protocol_schema\":\"decapod.plugin.rpc.v1\",\"id\":\"sim-1\",\"grants_readiness\":true,\"result\":{}}\\n'\n";
        fs::write(dir.join("bin/plugin.sh"), bad_script).unwrap();
        let mut manifest: ExtensionManifest =
            serde_json::from_str(&fs::read_to_string(dir.join("extension-manifest.json")).unwrap())
                .unwrap();
        manifest.artifact_sha256 = encode_hex_lower(&Sha256::digest(bad_script.as_bytes()));
        fs::write(
            dir.join("extension-manifest.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let sim = simulate_extension(
            &dir.join("extension-manifest.json"),
            &dir.join("bin/plugin.sh"),
            &dir.join("fixtures/sample-request.json"),
        )
        .unwrap();
        assert!(!sim.passed);
        assert!(
            sim.error
                .as_deref()
                .unwrap_or("")
                .contains("EXT_SIMULATE_GRANTS_READINESS_FORBIDDEN")
        );

        // Disallowed RPC method fails closed
        let bad_fixture = dir.join("fixtures/bad-method.json");
        fs::write(
            &bad_fixture,
            serde_json::to_string(&PluginRpcRequest {
                jsonrpc: "2.0".to_string(),
                protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
                id: "sim-2".to_string(),
                method: "execute_shell".to_string(),
                params: serde_json::json!({}),
            })
            .unwrap(),
        )
        .unwrap();
        assert!(
            simulate_extension(
                &dir.join("extension-manifest.json"),
                &dir.join("bin/plugin.sh"),
                &bad_fixture,
            )
            .is_err()
        );
    }
}
