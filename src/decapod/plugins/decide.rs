use crate::core::broker::DbBroker;
use crate::core::db::params;
use crate::core::error;
use crate::core::schemas;
use crate::core::store::Store;
use crate::core::todo;
use crate::plugins::federation;
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

// --- Decision Tree Data Model (compiled into binary) ---

#[derive(Debug, Clone, Serialize)]
pub struct DecisionTree {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub keywords: &'static [&'static str],
    pub questions: &'static [DecisionQuestion],
}

#[derive(Debug, Clone, Serialize)]
pub struct DecisionQuestion {
    pub id: &'static str,
    pub prompt: &'static str,
    pub context: &'static str,
    pub options: &'static [DecisionOption],
    pub depends_on: Option<&'static str>,
    pub depends_value: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DecisionOption {
    pub value: &'static str,
    pub label: &'static str,
    pub rationale: &'static str,
}

// --- Embedded Decision Trees ---

static DECISION_TREES: [&DecisionTree; 4] = [
    &TREE_WEB_APP,
    &TREE_MICROSERVICE,
    &TREE_CLI_TOOL,
    &TREE_LIBRARY,
];

pub fn decision_trees() -> &'static [&'static DecisionTree] {
    &DECISION_TREES
}

static TREE_WEB_APP: DecisionTree = DecisionTree {
    id: "web-app",
    name: "Web Application",
    description: "Browser-based application (SPA, PWA, or traditional)",
    keywords: &[
        "web",
        "app",
        "website",
        "frontend",
        "spa",
        "pwa",
        "ui",
        "dashboard",
        "page",
    ],
    questions: &[
        DecisionQuestion {
            id: "runtime",
            prompt: "Which runtime target?",
            context: "Determines the core language and execution model for your web app",
            options: &[
                DecisionOption {
                    value: "typescript",
                    label: "TypeScript",
                    rationale: "Broadest ecosystem, fastest iteration, largest talent pool",
                },
                DecisionOption {
                    value: "wasm",
                    label: "WebAssembly",
                    rationale: "Near-native performance, write in Rust/Go/C++, compile to browser",
                },
                DecisionOption {
                    value: "both",
                    label: "Hybrid (TS + WASM)",
                    rationale: "TypeScript app shell with WASM compute-heavy modules",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "framework",
            prompt: "Which TypeScript framework?",
            context: "Determines component model, state management patterns, and ecosystem",
            options: &[
                DecisionOption {
                    value: "react",
                    label: "React",
                    rationale: "Largest ecosystem, most third-party libraries, widest hiring pool",
                },
                DecisionOption {
                    value: "svelte",
                    label: "Svelte",
                    rationale: "Compile-time reactivity, minimal boilerplate, excellent DX",
                },
                DecisionOption {
                    value: "solid",
                    label: "SolidJS",
                    rationale: "Fine-grained reactivity, React-like API, excellent performance",
                },
                DecisionOption {
                    value: "vue",
                    label: "Vue",
                    rationale: "Progressive framework, gentle learning curve, strong tooling",
                },
                DecisionOption {
                    value: "vanilla",
                    label: "Vanilla (no framework)",
                    rationale: "Zero dependencies, full control, web standards only",
                },
            ],
            depends_on: Some("runtime"),
            depends_value: Some("typescript"),
        },
        DecisionQuestion {
            id: "framework_wasm",
            prompt: "Which WASM framework?",
            context: "Determines the Rust web framework for your WebAssembly application",
            options: &[
                DecisionOption {
                    value: "leptos",
                    label: "Leptos",
                    rationale: "Fine-grained reactivity, SSR support, active community",
                },
                DecisionOption {
                    value: "yew",
                    label: "Yew",
                    rationale: "React-like component model, mature ecosystem",
                },
                DecisionOption {
                    value: "dioxus",
                    label: "Dioxus",
                    rationale: "Cross-platform (web, desktop, mobile), React-like API",
                },
            ],
            depends_on: Some("runtime"),
            depends_value: Some("wasm"),
        },
        DecisionQuestion {
            id: "bundler",
            prompt: "Which bundler?",
            context: "Build tool that processes and bundles your source code for the browser",
            options: &[
                DecisionOption {
                    value: "vite",
                    label: "Vite",
                    rationale: "Fast dev server, Rollup-based production builds, framework-agnostic",
                },
                DecisionOption {
                    value: "rspack",
                    label: "Rspack",
                    rationale: "Rust-based webpack-compatible bundler, extremely fast builds",
                },
                DecisionOption {
                    value: "esbuild",
                    label: "esbuild",
                    rationale: "Go-based, fastest pure bundler, minimal configuration",
                },
                DecisionOption {
                    value: "none",
                    label: "None / framework default",
                    rationale: "Use framework's built-in build system (e.g., trunk for WASM)",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "styling",
            prompt: "Styling approach?",
            context: "How CSS is authored and organized in the project",
            options: &[
                DecisionOption {
                    value: "tailwind",
                    label: "Tailwind CSS",
                    rationale: "Utility-first, rapid prototyping, consistent design system",
                },
                DecisionOption {
                    value: "css_modules",
                    label: "CSS Modules",
                    rationale: "Scoped CSS, no runtime cost, works with any framework",
                },
                DecisionOption {
                    value: "styled_components",
                    label: "CSS-in-JS",
                    rationale: "Co-located styles, dynamic theming, component-scoped",
                },
                DecisionOption {
                    value: "vanilla_css",
                    label: "Vanilla CSS",
                    rationale: "Standard CSS, no build step, maximum browser compatibility",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "state_mgmt",
            prompt: "State management approach?",
            context: "How application state is managed across components",
            options: &[
                DecisionOption {
                    value: "built_in",
                    label: "Framework built-in",
                    rationale: "Use the framework's native state primitives (signals, stores, context)",
                },
                DecisionOption {
                    value: "zustand",
                    label: "Zustand",
                    rationale: "Minimal, hooks-based, no boilerplate (React ecosystem)",
                },
                DecisionOption {
                    value: "redux",
                    label: "Redux Toolkit",
                    rationale: "Predictable state container, time-travel debugging, mature ecosystem",
                },
                DecisionOption {
                    value: "none",
                    label: "None (local state only)",
                    rationale: "Component-local state only, no global store needed",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
    ],
};

static TREE_MICROSERVICE: DecisionTree = DecisionTree {
    id: "microservice",
    name: "Microservice",
    description: "Backend service exposing an API (REST, gRPC, or GraphQL)",
    keywords: &[
        "microservice",
        "service",
        "api",
        "backend",
        "server",
        "rest",
        "grpc",
        "endpoint",
    ],
    questions: &[
        DecisionQuestion {
            id: "language",
            prompt: "Which language?",
            context: "Primary language for the service implementation",
            options: &[
                DecisionOption {
                    value: "rust",
                    label: "Rust",
                    rationale: "Memory safety, excellent performance, strong type system (axum, actix)",
                },
                DecisionOption {
                    value: "go",
                    label: "Go",
                    rationale: "Fast compilation, built-in concurrency, simple deployment",
                },
                DecisionOption {
                    value: "typescript",
                    label: "TypeScript (Node.js)",
                    rationale: "Huge ecosystem, shared frontend/backend types, rapid iteration",
                },
                DecisionOption {
                    value: "python",
                    label: "Python",
                    rationale: "Rich ecosystem (FastAPI, Django), ML/data integration, rapid prototyping",
                },
                DecisionOption {
                    value: "java",
                    label: "Java / Kotlin",
                    rationale: "Enterprise ecosystem (Spring Boot), JVM performance, strong typing",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "api_style",
            prompt: "API style?",
            context: "Communication protocol and data exchange format",
            options: &[
                DecisionOption {
                    value: "rest",
                    label: "REST (HTTP/JSON)",
                    rationale: "Widest tooling support, human-readable, browser-friendly",
                },
                DecisionOption {
                    value: "grpc",
                    label: "gRPC (Protocol Buffers)",
                    rationale: "Strong typing, efficient binary format, streaming, code generation",
                },
                DecisionOption {
                    value: "graphql",
                    label: "GraphQL",
                    rationale: "Flexible queries, schema-first design, client-driven data fetching",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "container",
            prompt: "Container runtime?",
            context: "How the service is packaged for deployment",
            options: &[
                DecisionOption {
                    value: "docker",
                    label: "Docker",
                    rationale: "Industry standard, widest tooling and registry support",
                },
                DecisionOption {
                    value: "podman",
                    label: "Podman",
                    rationale: "Daemonless, rootless by default, Docker-compatible CLI",
                },
                DecisionOption {
                    value: "none",
                    label: "No container",
                    rationale: "Direct binary/process deployment, simpler for single-host setups",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "orchestration",
            prompt: "Orchestration platform?",
            context: "How containers are scheduled, scaled, and managed in production",
            options: &[
                DecisionOption {
                    value: "kubernetes",
                    label: "Kubernetes",
                    rationale: "Production-grade orchestration, auto-scaling, self-healing, complex",
                },
                DecisionOption {
                    value: "compose",
                    label: "Docker Compose",
                    rationale: "Simple multi-container orchestration, good for small deployments",
                },
                DecisionOption {
                    value: "none",
                    label: "None",
                    rationale: "Single binary deployment, systemd, or serverless platform",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "database",
            prompt: "Primary database?",
            context: "Main data persistence layer for the service",
            options: &[
                DecisionOption {
                    value: "postgres",
                    label: "PostgreSQL",
                    rationale: "Feature-rich relational DB, JSONB support, excellent extensions",
                },
                DecisionOption {
                    value: "mysql",
                    label: "MySQL / MariaDB",
                    rationale: "Widely deployed, good replication, strong hosting support",
                },
                DecisionOption {
                    value: "sqlite",
                    label: "SQLite",
                    rationale: "Embedded, zero-config, perfect for single-node services",
                },
                DecisionOption {
                    value: "mongodb",
                    label: "MongoDB",
                    rationale: "Document store, flexible schema, horizontal scaling",
                },
                DecisionOption {
                    value: "none",
                    label: "None / external",
                    rationale: "Stateless service, or database managed by another service",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "observability",
            prompt: "Observability stack?",
            context: "How the service exposes metrics, traces, and logs",
            options: &[
                DecisionOption {
                    value: "opentelemetry",
                    label: "OpenTelemetry",
                    rationale: "Vendor-neutral, unified traces/metrics/logs, CNCF standard",
                },
                DecisionOption {
                    value: "prometheus_grafana",
                    label: "Prometheus + Grafana",
                    rationale: "Pull-based metrics, mature dashboarding, wide adoption",
                },
                DecisionOption {
                    value: "custom",
                    label: "Custom / structured logging",
                    rationale: "JSON structured logs, custom metrics endpoint",
                },
                DecisionOption {
                    value: "none",
                    label: "None",
                    rationale: "Defer observability to a later phase",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
    ],
};

static TREE_CLI_TOOL: DecisionTree = DecisionTree {
    id: "cli-tool",
    name: "CLI Tool",
    description: "Command-line tool or utility",
    keywords: &[
        "cli", "command", "terminal", "shell", "tool", "utility", "script",
    ],
    questions: &[
        DecisionQuestion {
            id: "language",
            prompt: "Which language?",
            context: "Primary language for the CLI tool",
            options: &[
                DecisionOption {
                    value: "rust",
                    label: "Rust",
                    rationale: "Fast single binary, clap ecosystem, excellent error handling",
                },
                DecisionOption {
                    value: "go",
                    label: "Go",
                    rationale: "Fast compilation, cobra/viper ecosystem, simple cross-compilation",
                },
                DecisionOption {
                    value: "typescript",
                    label: "TypeScript (Node.js)",
                    rationale: "Rich npm ecosystem, commander/yargs, rapid development",
                },
                DecisionOption {
                    value: "python",
                    label: "Python",
                    rationale: "argparse/click/typer, rapid prototyping, extensive standard library",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "distribution",
            prompt: "Distribution strategy?",
            context: "How users will install and update the tool",
            options: &[
                DecisionOption {
                    value: "binary",
                    label: "Static binary",
                    rationale: "Single file, no runtime deps (cargo install, go install, GH releases)",
                },
                DecisionOption {
                    value: "package_manager",
                    label: "Package manager",
                    rationale: "npm/pip/brew install, version management, dependency resolution",
                },
                DecisionOption {
                    value: "both",
                    label: "Both",
                    rationale: "Binary releases + package manager for maximum reach",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "config_format",
            prompt: "Configuration file format?",
            context: "Format for the tool's configuration files",
            options: &[
                DecisionOption {
                    value: "toml",
                    label: "TOML",
                    rationale: "Human-friendly, good for config files, Rust/cargo ecosystem standard",
                },
                DecisionOption {
                    value: "yaml",
                    label: "YAML",
                    rationale: "Widely used in DevOps, supports complex structures, comments",
                },
                DecisionOption {
                    value: "json",
                    label: "JSON",
                    rationale: "Universal, no ambiguity, easy machine generation",
                },
                DecisionOption {
                    value: "none",
                    label: "None (flags only)",
                    rationale: "All configuration via CLI flags and environment variables",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "output_format",
            prompt: "Output format support?",
            context: "How the tool presents results to users and other programs",
            options: &[
                DecisionOption {
                    value: "text_json",
                    label: "Text + JSON",
                    rationale: "Human-readable by default, --format json for machine consumption",
                },
                DecisionOption {
                    value: "text_only",
                    label: "Text only",
                    rationale: "Human-oriented output, simple implementation",
                },
                DecisionOption {
                    value: "json_only",
                    label: "JSON only",
                    rationale: "Machine-first tool, piped into other programs",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
    ],
};

static TREE_LIBRARY: DecisionTree = DecisionTree {
    id: "library",
    name: "Library / Package",
    description: "Reusable library, crate, or package published to a registry",
    keywords: &[
        "library",
        "lib",
        "crate",
        "package",
        "module",
        "sdk",
        "framework",
    ],
    questions: &[
        DecisionQuestion {
            id: "language",
            prompt: "Which language?",
            context: "Primary language for the library",
            options: &[
                DecisionOption {
                    value: "rust",
                    label: "Rust",
                    rationale: "Zero-cost abstractions, crates.io ecosystem, strong type system",
                },
                DecisionOption {
                    value: "typescript",
                    label: "TypeScript",
                    rationale: "Largest package ecosystem (npm), broad reach, type safety",
                },
                DecisionOption {
                    value: "python",
                    label: "Python",
                    rationale: "PyPI distribution, wide adoption in data/ML/scripting",
                },
                DecisionOption {
                    value: "go",
                    label: "Go",
                    rationale: "Go modules, simple dependency management, fast compilation",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "packaging",
            prompt: "Package registry?",
            context: "Where the library will be published for consumption",
            options: &[
                DecisionOption {
                    value: "crates_io",
                    label: "crates.io",
                    rationale: "Rust's official registry, cargo integration",
                },
                DecisionOption {
                    value: "npm",
                    label: "npm",
                    rationale: "JavaScript/TypeScript registry, largest package count",
                },
                DecisionOption {
                    value: "pypi",
                    label: "PyPI",
                    rationale: "Python's official registry, pip/poetry integration",
                },
                DecisionOption {
                    value: "go_modules",
                    label: "Go Modules",
                    rationale: "Go's built-in module system, proxy.golang.org",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "doc_tooling",
            prompt: "Documentation tooling?",
            context: "How API documentation is generated and published",
            options: &[
                DecisionOption {
                    value: "rustdoc",
                    label: "rustdoc",
                    rationale: "Built into cargo, docs.rs hosting, inline doc comments",
                },
                DecisionOption {
                    value: "typedoc",
                    label: "TypeDoc",
                    rationale: "TypeScript API docs from JSDoc/TSDoc comments",
                },
                DecisionOption {
                    value: "sphinx",
                    label: "Sphinx",
                    rationale: "Python standard, reStructuredText/Markdown, ReadTheDocs hosting",
                },
                DecisionOption {
                    value: "mdbook",
                    label: "mdBook",
                    rationale: "Markdown-based book format, great for guides and tutorials",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
        DecisionQuestion {
            id: "testing",
            prompt: "Testing strategy?",
            context: "Primary testing approach for the library",
            options: &[
                DecisionOption {
                    value: "unit_integration",
                    label: "Unit + Integration",
                    rationale: "Standard test pyramid: unit tests + integration tests",
                },
                DecisionOption {
                    value: "property_based",
                    label: "Property-based",
                    rationale: "Generative testing (proptest, hypothesis, rapid-check)",
                },
                DecisionOption {
                    value: "snapshot",
                    label: "Snapshot testing",
                    rationale: "Assert against recorded outputs (insta, jest snapshots)",
                },
                DecisionOption {
                    value: "all",
                    label: "All of the above",
                    rationale: "Comprehensive: unit + integration + property + snapshot",
                },
            ],
            depends_on: None,
            depends_value: None,
        },
    ],
};

// --- Data Types (DB rows) ---

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DecisionSession {
    pub id: String,
    pub tree_id: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub federation_node_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub completed_at: Option<String>,
    pub actor: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decisions: Option<Vec<Decision>>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Decision {
    pub id: String,
    pub session_id: String,
    pub question_id: String,
    pub tree_id: String,
    pub question_text: String,
    pub chosen_value: String,
    pub chosen_label: String,
    pub rationale: String,
    pub user_note: String,
    pub federation_node_id: Option<String>,
    pub created_at: String,
    pub actor: String,
}

#[derive(Debug, Serialize)]
pub struct TreeSuggestion {
    pub tree_id: String,
    pub tree_name: String,
    pub score: f64,
    pub matched_keywords: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct NextQuestionResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<serde_json::Value>,
    pub complete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

// --- CLI ---

#[derive(Parser, Debug)]
#[clap(
    name = "decide",
    about = "Architecture decision prompting — curated engineering questions for AI agents."
)]
pub struct DecideCli {
    #[clap(subcommand)]
    pub command: DecideCommand,
}

#[derive(Subcommand, Debug)]
pub enum DecideCommand {
    /// Start a new decision session for a domain.
    Start {
        /// Decision tree ID (web-app, microservice, cli-tool, library)
        #[clap(long)]
        tree: String,
        /// Session title
        #[clap(long)]
        title: String,
        /// Optional description
        #[clap(long, default_value = "")]
        description: String,
        /// Actor
        #[clap(long, default_value = "decapod")]
        actor: String,
    },
    /// Record a single decision answer within a session.
    Record {
        /// Session ID
        #[clap(long)]
        session: String,
        /// Question ID within the tree
        #[clap(long)]
        question: String,
        /// Chosen option value
        #[clap(long)]
        value: String,
        /// Optional user-provided rationale
        #[clap(long, default_value = "")]
        rationale: String,
        /// Actor
        #[clap(long, default_value = "decapod")]
        actor: String,
    },
    /// Complete a session (marks it finished).
    Complete {
        /// Session ID
        #[clap(long)]
        session: String,
    },
    /// List recorded decisions.
    List {
        /// Filter by session ID
        #[clap(long)]
        session: Option<String>,
        /// Filter by tree ID
        #[clap(long)]
        tree: Option<String>,
    },
    /// Get a specific decision by ID.
    Get {
        #[clap(long)]
        id: String,
    },
    /// List or get decision sessions.
    Session {
        #[clap(subcommand)]
        command: SessionSubCommand,
    },
    /// List available decision trees.
    Trees,
    /// Suggest which decision tree to use for a given prompt.
    Suggest {
        /// User prompt describing the project
        #[clap(long)]
        prompt: String,
    },
    /// Show the next unanswered question for a session.
    Next {
        /// Session ID
        #[clap(long)]
        session: String,
    },
    /// Initialize decisions DB (no-op if exists).
    Init,
    /// Print JSON schema for the decide subsystem.
    Schema,
}

#[derive(Subcommand, Debug)]
pub enum SessionSubCommand {
    /// List all sessions
    List {
        /// Filter by status (active, completed)
        #[clap(long)]
        status: Option<String>,
    },
    /// Get a specific session with all its decisions
    Get {
        #[clap(long)]
        id: String,
    },
}

// --- Helpers ---

fn now_ts() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{secs}Z")
}

fn decide_db_path(root: &Path) -> PathBuf {
    root.join(schemas::LOCAL_DB_NAME)
}

pub fn initialize_decide_db(root: &Path) -> Result<(), error::DecapodError> {
    todo::initialize_todo_db(root)?;
    let db_path = decide_db_path(root);
    let broker = DbBroker::new(root);
    broker.with_conn(&db_path, "decapod", None, "decide.init", |conn| {
        conn.execute_batch(schemas::MEMORY_DB_SCHEMA_META)?;
        conn.execute_batch(schemas::DECIDE_DB_SCHEMA_SESSIONS)?;
        conn.execute_batch(schemas::DECIDE_DB_SCHEMA_DECISIONS)?;
        conn.execute_batch(schemas::DECIDE_DB_INDEX_DECISIONS_SESSION)?;
        conn.execute_batch(schemas::DECIDE_DB_INDEX_DECISIONS_TREE)?;
        conn.execute_batch(schemas::DECIDE_DB_INDEX_SESSIONS_TREE)?;
        conn.execute_batch(schemas::DECIDE_DB_INDEX_SESSIONS_STATUS)?;
        Ok(())
    })
}

fn find_tree(tree_id: &str) -> Result<&'static DecisionTree, error::DecapodError> {
    decision_trees()
        .iter()
        .copied()
        .find(|t| t.id == tree_id)
        .ok_or_else(|| {
            let valid: Vec<&str> = decision_trees().iter().map(|t| t.id).collect();
            error::DecapodError::ValidationError(format!(
                "Unknown tree '{}'. Available: {}",
                tree_id,
                valid.join(", ")
            ))
        })
}

fn find_question<'a>(
    tree: &'a DecisionTree,
    question_id: &str,
) -> Result<&'a DecisionQuestion, error::DecapodError> {
    tree.questions
        .iter()
        .find(|q| q.id == question_id)
        .ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "Unknown question '{}' in tree '{}'",
                question_id, tree.id
            ))
        })
}

fn find_option<'a>(
    question: &'a DecisionQuestion,
    value: &str,
) -> Result<&'a DecisionOption, error::DecapodError> {
    question
        .options
        .iter()
        .find(|o| o.value == value)
        .ok_or_else(|| {
            let valid: Vec<&str> = question.options.iter().map(|o| o.value).collect();
            error::DecapodError::ValidationError(format!(
                "Invalid value '{}' for question '{}'. Valid: {}",
                value,
                question.id,
                valid.join(", ")
            ))
        })
}

// --- Tree suggestion ---

pub fn suggest_trees(prompt: &str) -> Vec<TreeSuggestion> {
    let tokens: Vec<String> = prompt
        .to_lowercase()
        .split_whitespace()
        .map(|s| s.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .filter(|s| s.len() >= 3)
        .collect();

    let mut suggestions: Vec<TreeSuggestion> = decision_trees()
        .iter()
        .map(|tree| {
            let matched: Vec<String> = tree
                .keywords
                .iter()
                .filter(|kw| {
                    tokens
                        .iter()
                        .any(|t| t.contains(*kw) || kw.contains(t.as_str()))
                })
                .map(|s| s.to_string())
                .collect();
            let score = if tree.keywords.is_empty() {
                0.0
            } else {
                matched.len() as f64 / tree.keywords.len() as f64
            };
            TreeSuggestion {
                tree_id: tree.id.to_string(),
                tree_name: tree.name.to_string(),
                score,
                matched_keywords: matched,
            }
        })
        .collect();

    suggestions.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    suggestions.retain(|s| s.score > 0.0);
    suggestions
}

// --- Next question resolution ---

fn resolve_next_question<'a>(
    tree: &'a DecisionTree,
    answered: &std::collections::HashMap<String, String>,
) -> Option<&'a DecisionQuestion> {
    for question in tree.questions {
        // Skip already answered
        if answered.contains_key(question.id) {
            continue;
        }

        // Check dependency constraint
        if let (Some(dep_id), Some(dep_val)) = (question.depends_on, question.depends_value) {
            match answered.get(dep_id) {
                Some(val) if val == dep_val => {} // dependency satisfied
                _ => continue,                    // skip: dependency not met
            }
        }

        return Some(question);
    }
    None
}

// --- Federation integration ---

fn create_session_federation_node(
    store: &Store,
    session_id: &str,
    tree_id: &str,
    title: &str,
    actor: &str,
) -> Result<String, error::DecapodError> {
    federation::initialize_federation_db(&store.root)?;
    let node = federation::add_node(
        store,
        &format!("Decision Session: {title}"),
        "decision",
        "notable",
        "agent_inferred",
        &format!("Architecture decision session for tree '{tree_id}'. Session ID: {session_id}"),
        &format!("cmd:decide.session.start.{session_id}"),
        &format!("decide,session,{tree_id}"),
        "repo",
        None,
        actor,
    )?;
    Ok(node.id)
}

fn create_decision_federation_node(
    store: &Store,
    decision_id: &str,
    session_fed_node_id: &str,
    question_text: &str,
    chosen_label: &str,
    tree_id: &str,
    actor: &str,
) -> Result<String, error::DecapodError> {
    federation::initialize_federation_db(&store.root)?;
    let node = federation::add_node(
        store,
        &format!("{question_text} -> {chosen_label}"),
        "decision",
        "background",
        "agent_inferred",
        &format!("Chose '{chosen_label}' for '{question_text}'. Decision ID: {decision_id}"),
        &format!("cmd:decide.record.{decision_id}"),
        &format!("decide,answer,{tree_id}"),
        "repo",
        None,
        actor,
    )?;

    // Link decision node to session node
    federation::add_edge(store, &node.id, session_fed_node_id, "depends_on")?;

    Ok(node.id)
}

// --- Core operations ---

pub fn start_session(
    store: &Store,
    tree_id: &str,
    title: &str,
    description: &str,
    actor: &str,
) -> Result<DecisionSession, error::DecapodError> {
    crate::core::storage_contracts::validate_decide_session_write(
        tree_id,
        title,
        description,
        actor,
    )?;
    let tree = find_tree(tree_id)?;
    let _ = tree; // validate tree exists

    let broker = DbBroker::new(&store.root);
    let db_path = decide_db_path(&store.root);
    let now = now_ts();
    let session_id = format!("DS_{}", crate::core::ulid::new_ulid());

    // Create federation cross-link
    let fed_node_id = create_session_federation_node(store, &session_id, tree_id, title, actor)?;

    let session = broker.with_conn(&db_path, actor, None, "decide.start", |conn| {
        conn.execute(
            "INSERT INTO sessions(id, tree_id, title, description, status, federation_node_id, created_at, updated_at, dir_path, scope, actor)
             VALUES(?1, ?2, ?3, ?4, 'active', ?5, ?6, ?7, ?8, 'repo', ?9)",
            params![
                session_id,
                tree_id,
                title,
                description,
                fed_node_id,
                now,
                now,
                store.root.to_string_lossy().to_string(),
                actor,
            ],
        )?;

        Ok(DecisionSession {
            id: session_id.clone(),
            tree_id: tree_id.to_string(),
            title: title.to_string(),
            description: description.to_string(),
            status: "active".to_string(),
            federation_node_id: Some(fed_node_id),
            created_at: now.clone(),
            updated_at: now,
            completed_at: None,
            actor: actor.to_string(),
            decisions: None,
        })
    })?;

    Ok(session)
}

pub fn record_decision(
    store: &Store,
    session_id: &str,
    question_id: &str,
    value: &str,
    rationale: &str,
    actor: &str,
) -> Result<Decision, error::DecapodError> {
    record_decision_internal(
        store,
        session_id,
        question_id,
        value,
        rationale,
        actor,
        false,
    )
}

fn record_decision_internal(
    store: &Store,
    session_id: &str,
    question_id: &str,
    value: &str,
    rationale: &str,
    actor: &str,
    allow_supersession: bool,
) -> Result<Decision, error::DecapodError> {
    crate::core::storage_contracts::validate_decide_record_write(
        session_id,
        question_id,
        value,
        rationale,
        actor,
    )?;
    let broker = DbBroker::new(&store.root);
    let db_path = decide_db_path(&store.root);

    // Look up session to get tree_id and federation_node_id
    let (tree_id, session_fed_node_id) =
        broker.with_conn(&db_path, actor, None, "decide.record.lookup", |conn| {
            let mut stmt = conn.prepare(
                "SELECT tree_id, federation_node_id, status FROM sessions WHERE id = ?1",
            )?;
            let row = stmt
                .query_row(params![session_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .map_err(|_| {
                    error::DecapodError::NotFound(format!("Session '{session_id}' not found"))
                })?;

            if row.2 != "active" {
                return Err(error::DecapodError::ValidationError(format!(
                    "Session '{}' is '{}', not 'active'",
                    session_id, row.2
                )));
            }

            Ok((row.0, row.1))
        })?;

    // Validate question and option against the tree
    let tree = find_tree(&tree_id)?;
    let question = find_question(tree, question_id)?;
    let option = find_option(question, value)?;

    let now = now_ts();
    let decision_id = format!("DD_{}", crate::core::ulid::new_ulid());

    // Create federation cross-link
    let fed_node_id = if let Some(ref session_fed_id) = session_fed_node_id {
        Some(create_decision_federation_node(
            store,
            &decision_id,
            session_fed_id,
            question.prompt,
            option.label,
            &tree_id,
            actor,
        )?)
    } else {
        None
    };

    let decision = broker.with_conn(&db_path, actor, None, "decide.record", |conn| {
        // Check for duplicate (same session + question) unless explicitly superseding (#2053)
        if !allow_supersession {
            let exists: bool = conn
                .query_row(
                    "SELECT COUNT(*) FROM decisions WHERE session_id = ?1 AND question_id = ?2",
                    params![session_id, question_id],
                    |row| row.get::<_, i64>(0),
                )
                .map(|c| c > 0)?;

            if exists {
                return Err(error::DecapodError::ValidationError(format!(
                    "Question '{question_id}' already answered in session '{session_id}'"
                )));
            }
        }

        conn.execute(
            "INSERT INTO decisions(id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label, rationale, federation_node_id, created_at, actor)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                decision_id,
                session_id,
                question_id,
                tree_id,
                question.prompt,
                value,
                option.label,
                rationale,
                fed_node_id,
                now,
                actor,
            ],
        )?;

        // Update session's updated_at
        conn.execute(
            "UPDATE sessions SET updated_at = ?1 WHERE id = ?2",
            params![now, session_id],
        )?;

        Ok(Decision {
            id: decision_id,
            session_id: session_id.to_string(),
            question_id: question_id.to_string(),
            tree_id: tree_id.clone(),
            question_text: question.prompt.to_string(),
            chosen_value: value.to_string(),
            chosen_label: option.label.to_string(),
            rationale: rationale.to_string(),
            user_note: String::new(),
            federation_node_id: fed_node_id,
            created_at: now,
            actor: actor.to_string(),
        })
    })?;

    Ok(decision)
}

pub fn complete_session(store: &Store, session_id: &str) -> Result<(), error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = decide_db_path(&store.root);
    let now = now_ts();

    broker.with_conn(&db_path, "cli", None, "decide.complete", |conn| {
        let updated = conn.execute(
            "UPDATE sessions SET status = 'completed', completed_at = ?1, updated_at = ?1 WHERE id = ?2 AND status = 'active'",
            params![now, session_id],
        )?;

        if updated == 0 {
            return Err(error::DecapodError::NotFound(format!(
                "Active session '{session_id}' not found"
            )));
        }

        Ok(())
    })?;

    Ok(())
}

pub fn get_session(
    store: &Store,
    session_id: &str,
) -> Result<DecisionSession, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = decide_db_path(&store.root);

    broker.with_conn(&db_path, "cli", None, "decide.session.get", |conn| {
        let mut stmt = conn.prepare(
            "SELECT id, tree_id, title, description, status, federation_node_id, created_at, updated_at, completed_at, actor
             FROM sessions WHERE id = ?1",
        )?;
        let session = stmt
            .query_row(params![session_id], |row| {
                Ok(DecisionSession {
                    id: row.get(0)?,
                    tree_id: row.get(1)?,
                    title: row.get(2)?,
                    description: row.get(3)?,
                    status: row.get(4)?,
                    federation_node_id: row.get(5)?,
                    created_at: row.get(6)?,
                    updated_at: row.get(7)?,
                    completed_at: row.get(8)?,
                    actor: row.get(9)?,
                    decisions: None,
                })
            })
            .map_err(|_| {
                error::DecapodError::NotFound(format!("Session '{session_id}' not found"))
            })?;

        // Load decisions
        let mut dstmt = conn.prepare(
            "SELECT id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label, rationale, user_note, federation_node_id, created_at, actor
             FROM decisions WHERE session_id = ?1 ORDER BY created_at",
        )?;
        let decisions: Vec<Decision> = dstmt
            .query_map(params![session_id], |row| {
                Ok(Decision {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    question_id: row.get(2)?,
                    tree_id: row.get(3)?,
                    question_text: row.get(4)?,
                    chosen_value: row.get(5)?,
                    chosen_label: row.get(6)?,
                    rationale: row.get(7)?,
                    user_note: row.get(8)?,
                    federation_node_id: row.get(9)?,
                    created_at: row.get(10)?,
                    actor: row.get(11)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(DecisionSession {
            decisions: Some(decisions),
            ..session
        })
    })
}

pub fn list_sessions(
    store: &Store,
    status_filter: Option<&str>,
) -> Result<Vec<DecisionSession>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = decide_db_path(&store.root);

    broker.with_conn(&db_path, "cli", None, "decide.session.list", |conn| {
        let (sql, params_vec): (String, Vec<Box<dyn crate::core::db::types::ToSql>>) =
            if let Some(status) = status_filter {
                (
                    "SELECT id, tree_id, title, description, status, federation_node_id, created_at, updated_at, completed_at, actor
                     FROM sessions WHERE status = ?1 ORDER BY created_at DESC".to_string(),
                    vec![Box::new(status.to_string())],
                )
            } else {
                (
                    "SELECT id, tree_id, title, description, status, federation_node_id, created_at, updated_at, completed_at, actor
                     FROM sessions ORDER BY created_at DESC".to_string(),
                    vec![],
                )
            };

        let mut stmt = conn.prepare(&sql)?;
        let params_refs: Vec<&dyn crate::core::db::types::ToSql> =
            params_vec.iter().map(|p| p.as_ref()).collect();
        let sessions: Vec<DecisionSession> = stmt
            .query_map(params_refs.as_slice(), |row| {
                Ok(DecisionSession {
                    id: row.get(0)?,
                    tree_id: row.get(1)?,
                    title: row.get(2)?,
                    description: row.get(3)?,
                    status: row.get(4)?,
                    federation_node_id: row.get(5)?,
                    created_at: row.get(6)?,
                    updated_at: row.get(7)?,
                    completed_at: row.get(8)?,
                    actor: row.get(9)?,
                    decisions: None,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(sessions)
    })
}

pub fn list_decisions(
    store: &Store,
    session_filter: Option<&str>,
    tree_filter: Option<&str>,
) -> Result<Vec<Decision>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = decide_db_path(&store.root);

    broker.with_conn(&db_path, "cli", None, "decide.list", |conn| {
        let mut conditions: Vec<String> = vec![];
        let mut param_values: Vec<Box<dyn crate::core::db::types::ToSql>> = vec![];

        if let Some(sid) = session_filter {
            conditions.push(format!("session_id = ?{}", param_values.len() + 1));
            param_values.push(Box::new(sid.to_string()));
        }
        if let Some(tid) = tree_filter {
            conditions.push(format!("tree_id = ?{}", param_values.len() + 1));
            param_values.push(Box::new(tid.to_string()));
        }

        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conditions.join(" AND "))
        };

        let sql = format!(
            "SELECT id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label, rationale, user_note, federation_node_id, created_at, actor
             FROM decisions{where_clause} ORDER BY created_at"
        );

        let mut stmt = conn.prepare(&sql)?;
        let params_refs: Vec<&dyn crate::core::db::types::ToSql> =
            param_values.iter().map(|p| p.as_ref()).collect();
        let decisions: Vec<Decision> = stmt
            .query_map(params_refs.as_slice(), |row| {
                Ok(Decision {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    question_id: row.get(2)?,
                    tree_id: row.get(3)?,
                    question_text: row.get(4)?,
                    chosen_value: row.get(5)?,
                    chosen_label: row.get(6)?,
                    rationale: row.get(7)?,
                    user_note: row.get(8)?,
                    federation_node_id: row.get(9)?,
                    created_at: row.get(10)?,
                    actor: row.get(11)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(decisions)
    })
}

pub fn get_decision(store: &Store, decision_id: &str) -> Result<Decision, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = decide_db_path(&store.root);

    broker.with_conn(&db_path, "cli", None, "decide.get", |conn| {
        let mut stmt = conn.prepare(
            "SELECT id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label, rationale, user_note, federation_node_id, created_at, actor
             FROM decisions WHERE id = ?1",
        )?;
        stmt.query_row(params![decision_id], |row| {
            Ok(Decision {
                id: row.get(0)?,
                session_id: row.get(1)?,
                question_id: row.get(2)?,
                tree_id: row.get(3)?,
                question_text: row.get(4)?,
                chosen_value: row.get(5)?,
                chosen_label: row.get(6)?,
                rationale: row.get(7)?,
                user_note: row.get(8)?,
                federation_node_id: row.get(9)?,
                created_at: row.get(10)?,
                actor: row.get(11)?,
            })
        })
        .map_err(|_| {
            error::DecapodError::NotFound(format!("Decision '{decision_id}' not found"))
        })
    })
}

pub fn next_question(
    store: &Store,
    session_id: &str,
) -> Result<NextQuestionResult, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = decide_db_path(&store.root);

    // Get session tree_id and answered questions
    let (tree_id, answered) =
        broker.with_conn(&db_path, "cli", None, "decide.next.lookup", |conn| {
            let tree_id: String = conn
                .query_row(
                    "SELECT tree_id FROM sessions WHERE id = ?1 AND status = 'active'",
                    params![session_id],
                    |row| row.get(0),
                )
                .map_err(|_| {
                    error::DecapodError::NotFound(format!(
                        "Active session '{session_id}' not found"
                    ))
                })?;

            let mut stmt = conn
                .prepare("SELECT question_id, chosen_value FROM decisions WHERE session_id = ?1")?;
            let answered: std::collections::HashMap<String, String> = stmt
                .query_map(params![session_id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<_, _>>()?;

            Ok((tree_id, answered))
        })?;

    let tree = find_tree(&tree_id)?;

    match resolve_next_question(tree, &answered) {
        Some(question) => {
            let q_json = serde_json::json!({
                "id": question.id,
                "prompt": question.prompt,
                "context": question.context,
                "options": question.options.iter().map(|o| serde_json::json!({
                    "value": o.value,
                    "label": o.label,
                    "rationale": o.rationale,
                })).collect::<Vec<_>>(),
            });
            Ok(NextQuestionResult {
                question: Some(q_json),
                complete: false,
                message: None,
            })
        }
        None => Ok(NextQuestionResult {
            question: None,
            complete: true,
            message: Some("All questions answered for this session.".to_string()),
        }),
    }
}

// --- Schema export ---

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "name": "decide",
        "version": "0.1.0",
        "description": "Architecture decision prompting with curated engineering questions",
        "commands": [
            { "name": "trees", "description": "List available decision trees" },
            { "name": "suggest", "description": "Suggest a tree for a given prompt" },
            { "name": "start", "description": "Start a new decision session" },
            { "name": "next", "description": "Get the next unanswered question" },
            { "name": "record", "description": "Record a decision answer" },
            { "name": "complete", "description": "Complete a decision session" },
            { "name": "list", "description": "List recorded decisions" },
            { "name": "get", "description": "Get a specific decision" },
            { "name": "session list", "description": "List decision sessions" },
            { "name": "session get", "description": "Get a session with all decisions" },
            { "name": "init", "description": "Initialize decisions database" },
            { "name": "schema", "description": "Print subsystem schema" }
        ],
        "storage": ["decapod.db"],
        "trees": decision_trees().iter().map(|t| serde_json::json!({
            "id": t.id,
            "name": t.name,
            "question_count": t.questions.len(),
        })).collect::<Vec<_>>(),
    })
}

// --- CLI dispatch ---

pub fn run_decide_cli(store: &Store, cli: DecideCli) -> Result<(), error::DecapodError> {
    initialize_decide_db(&store.root)?;

    match cli.command {
        DecideCommand::Trees => {
            let trees: Vec<serde_json::Value> = decision_trees()
                .iter()
                .map(|t| {
                    serde_json::json!({
                        "id": t.id,
                        "name": t.name,
                        "description": t.description,
                        "keywords": t.keywords,
                        "question_count": t.questions.len(),
                    })
                })
                .collect();
            println!("{}", serde_json::to_string_pretty(&trees).unwrap());
        }

        DecideCommand::Suggest { prompt } => {
            let suggestions = suggest_trees(&prompt);
            println!("{}", serde_json::to_string_pretty(&suggestions).unwrap());
        }

        DecideCommand::Start {
            tree,
            title,
            description,
            actor,
        } => {
            let session = start_session(store, &tree, &title, &description, &actor)?;
            println!("{}", serde_json::to_string_pretty(&session).unwrap());
        }

        DecideCommand::Next { session } => {
            let result = next_question(store, &session)?;
            println!("{}", serde_json::to_string_pretty(&result).unwrap());
        }

        DecideCommand::Record {
            session,
            question,
            value,
            rationale,
            actor,
        } => {
            let decision = record_decision(store, &session, &question, &value, &rationale, &actor)?;
            println!("{}", serde_json::to_string_pretty(&decision).unwrap());
        }

        DecideCommand::Complete { session } => {
            complete_session(store, &session)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "session_id": session,
                    "status": "completed",
                }))
                .unwrap()
            );
        }

        DecideCommand::List { session, tree } => {
            let decisions = list_decisions(store, session.as_deref(), tree.as_deref())?;
            println!("{}", serde_json::to_string_pretty(&decisions).unwrap());
        }

        DecideCommand::Get { id } => {
            let decision = get_decision(store, &id)?;
            println!("{}", serde_json::to_string_pretty(&decision).unwrap());
        }

        DecideCommand::Session { command } => match command {
            SessionSubCommand::List { status } => {
                let sessions = list_sessions(store, status.as_deref())?;
                println!("{}", serde_json::to_string_pretty(&sessions).unwrap());
            }
            SessionSubCommand::Get { id } => {
                let session = get_session(store, &id)?;
                println!("{}", serde_json::to_string_pretty(&session).unwrap());
            }
        },

        DecideCommand::Init => {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "status": "ok",
                    "message": "Decisions database initialized",
                }))
                .unwrap()
            );
        }

        DecideCommand::Schema => {
            println!("{}", serde_json::to_string_pretty(&schema()).unwrap());
        }
    }

    Ok(())
}

// ============================================================================
// Material Delegated Decision Accounting & Supersession Lineage (#2053)
//
// Built directly on top of the existing `sessions` and `decisions` SQLite
// tables via `record_decision` and `list_decisions` (zero new tables or stores).
// Routine edits remain in Git; consequential delegated choices preserve
// alternatives, concise rationale, explicit provenance class
// (`observed | inferred | unknown`), falsifier/evidence, disposition,
// bounded reversible scope checks, proposal-only predicted follow-ups, and
// immutable supersession lineage across agent handoffs.
// ============================================================================

pub const MATERIAL_DECISION_SCHEMA_VERSION: &str = "decapod.material-decision.v1";
pub const MATERIAL_DECISION_MARKER: &str = "<!-- decapod:material-decision:v1 -->\n";
pub const MAX_MATERIAL_DECISION_BYTES: usize = 3_584;

/// Explicit epistemic provenance for a delegated decision or assumption (#2053).
/// Never collapses `inferred` or `unknown` into `observed`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DecisionProvenanceClass {
    Observed,
    Inferred,
    Unknown,
}

/// Actual disposition of a material delegated choice (#2053).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MaterialDecisionDisposition {
    /// Accepted choice aligned with current intent and scope.
    Accepted,
    /// Bounded, reversible alternative allowed ONLY within accepted scope.
    BoundedReversibleAlternative,
    /// Explicitly superseded by a successor decision in the same lineage.
    Superseded,
    /// Explicitly abandoned (preserved as history; never confers proof or authority).
    Abandoned,
    /// Deferred proposal only; not yet enacted.
    DeferredProposal,
}

/// Explicit assumption carried across agent handoffs until verified or refuted.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionAssumption {
    pub statement: String,
    pub provenance_class: DecisionProvenanceClass,
    pub verified: bool,
    pub falsifier: String,
}

/// Structured rejected alternative recorded inside an ADR / material decision (#2447).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RejectedAlternative {
    pub option: String,
    pub reason_rejected: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub falsifier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revisit_trigger: Option<String>,
}

/// Closed-loop binding from an institutional lesson / postmortem to a regression task (#2447).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LessonRegressionBinding {
    pub lesson_id: String,
    pub lesson_summary: String,
    pub regression_task_id: String,
    pub status: String,
    pub actor: String,
    pub created_at: String,
}

/// Structured material decision payload persisted inside the existing `decisions.rationale`
/// column via `record_decision`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaterialDecisionAccount {
    pub schema_version: String,
    pub concise_rationale: String,
    pub alternatives_considered: Vec<String>,
    /// Structured ADR rejected alternatives with explicit rejection rationale and revisit trigger (#2447).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected_alternatives: Vec<RejectedAlternative>,
    pub provenance_class: DecisionProvenanceClass,
    pub falsifier_or_evidence: String,
    pub disposition: MaterialDecisionDisposition,
    pub within_accepted_scope: bool,
    pub reversible_within_accepted_scope: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_decision_id: Option<String>,
    #[serde(default)]
    pub assumptions: Vec<DecisionAssumption>,
    #[serde(default)]
    pub predicted_followups: Vec<String>,
    /// Always `true`: predicted follow-ups are proposals only and never auto-authorized.
    pub followups_are_proposals_only: bool,
}

/// One materialized decision record paired with its parsed structured accounting.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaterialDecisionRecord {
    pub decision_id: String,
    pub session_id: String,
    pub question_id: String,
    pub chosen_value: String,
    pub actor: String,
    pub created_at: String,
    pub superseded_by: Option<String>,
    pub effective_disposition: MaterialDecisionDisposition,
    pub account: MaterialDecisionAccount,
}

/// Reconstructed material decision lineage for cold-resume / agent handoff (#2053).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaterialDecisionHandoffLineage {
    pub schema_version: String,
    pub session_id: String,
    pub active_decisions: Vec<MaterialDecisionRecord>,
    pub historical_superseded_or_abandoned: Vec<MaterialDecisionRecord>,
    pub unresolved_assumptions: Vec<DecisionAssumption>,
    pub proposal_only_followups: Vec<String>,
    /// Always `false`: predicted follow-ups are never automatically authorized.
    pub followups_auto_authorized: bool,
}

fn validate_material_decision_account(
    account: &MaterialDecisionAccount,
) -> Result<String, error::DecapodError> {
    if account.schema_version != MATERIAL_DECISION_SCHEMA_VERSION {
        return Err(error::DecapodError::ValidationError(format!(
            "MATERIAL_DECISION_SCHEMA_UNSUPPORTED: expected '{MATERIAL_DECISION_SCHEMA_VERSION}', got '{}'",
            account.schema_version
        )));
    }
    if account.concise_rationale.trim().is_empty()
        || account.falsifier_or_evidence.trim().is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "MATERIAL_DECISION_FIELDS_REQUIRED: concise_rationale and falsifier_or_evidence are required"
                .into(),
        ));
    }
    if account.alternatives_considered.is_empty()
        || account
            .alternatives_considered
            .iter()
            .any(|a| a.trim().is_empty())
    {
        return Err(error::DecapodError::ValidationError(
            "MATERIAL_DECISION_ALTERNATIVES_REQUIRED: consequential decisions must record at least one considered alternative"
                .into(),
        ));
    }
    if !account.followups_are_proposals_only {
        return Err(error::DecapodError::ValidationError(
            "MATERIAL_DECISION_AUTO_FOLLOWUP_DENIED: predicted follow-ups must remain proposals only (followups_are_proposals_only=true)"
                .into(),
        ));
    }
    if account.disposition == MaterialDecisionDisposition::BoundedReversibleAlternative
        && (!account.within_accepted_scope || !account.reversible_within_accepted_scope)
    {
        return Err(error::DecapodError::ValidationError(
            "MATERIAL_DECISION_OUT_OF_SCOPE_OR_IRREVERSIBLE: a bounded reversible alternative is allowed only when within_accepted_scope=true and reversible_within_accepted_scope=true"
                .into(),
        ));
    }
    if !account.within_accepted_scope
        && matches!(
            account.disposition,
            MaterialDecisionDisposition::Accepted
                | MaterialDecisionDisposition::BoundedReversibleAlternative
        )
    {
        return Err(error::DecapodError::ValidationError(
            "MATERIAL_DECISION_SCOPE_DEVIATION_DENIED: out-of-scope decisions cannot be enacted autonomously; record as deferred_proposal or escalate"
                .into(),
        ));
    }
    for assumption in &account.assumptions {
        if assumption.statement.trim().is_empty() || assumption.falsifier.trim().is_empty() {
            return Err(error::DecapodError::ValidationError(
                "MATERIAL_DECISION_ASSUMPTION_INCOMPLETE: every assumption requires statement and falsifier"
                    .into(),
            ));
        }
        if assumption.verified && assumption.provenance_class == DecisionProvenanceClass::Unknown {
            return Err(error::DecapodError::ValidationError(
                "MATERIAL_DECISION_PROVENANCE_CONTRADICTION: an assumption with provenance_class=unknown cannot be marked verified=true"
                    .into(),
            ));
        }
    }

    let serialized = serde_json::to_string(account).map_err(|e| {
        error::DecapodError::ValidationError(format!("failed to serialize material decision: {e}"))
    })?;
    if serialized.len() > MAX_MATERIAL_DECISION_BYTES {
        return Err(error::DecapodError::ValidationError(format!(
            "MATERIAL_DECISION_BUDGET_EXCEEDED: serialized payload ({} bytes) exceeds {} byte concise limit",
            serialized.len(),
            MAX_MATERIAL_DECISION_BYTES
        )));
    }
    Ok(format!("{MATERIAL_DECISION_MARKER}{serialized}"))
}

/// Parse a [`MaterialDecisionAccount`] from an existing [`Decision`].
pub fn parse_material_decision(decision: &Decision) -> Option<MaterialDecisionAccount> {
    let raw = decision.rationale.strip_prefix(MATERIAL_DECISION_MARKER)?;
    serde_json::from_str::<MaterialDecisionAccount>(raw).ok()
}

/// Record a consequential delegated decision with explicit provenance, alternatives,
/// falsifier/evidence, scope reversibility checks, and optional supersession link (#2053, #2494).
///
/// Cross-session supersession within the same repository store is permitted when
/// `prev.question_id == question_id`, preserving immutable lineage across independent
/// sessions while recording an audit event and advisory `supersedes` edge.
pub fn record_material_decision(
    store: &Store,
    session_id: &str,
    question_id: &str,
    value: &str,
    actor: &str,
    account: &MaterialDecisionAccount,
) -> Result<Decision, error::DecapodError> {
    let encoded_rationale = validate_material_decision_account(account)?;
    let prev_decision = if let Some(ref prev_id) = account.supersedes_decision_id {
        let prev = get_decision(store, prev_id)?;
        if prev.question_id != question_id {
            return Err(error::DecapodError::ValidationError(format!(
                "MATERIAL_DECISION_QUESTION_MISMATCH: decision '{prev_id}' belongs to question '{}', not '{question_id}'",
                prev.question_id
            )));
        }
        Some(prev)
    } else {
        None
    };
    let decision = record_decision_internal(
        store,
        session_id,
        question_id,
        value,
        &encoded_rationale,
        actor,
        account.supersedes_decision_id.is_some(),
    )?;
    if let Some(prev) = prev_decision {
        if let (Some(new_fed), Some(prev_fed)) = (
            decision.federation_node_id.as_deref(),
            prev.federation_node_id.as_deref(),
        ) {
            let _ = federation::add_edge(store, new_fed, prev_fed, "supersedes");
        }
        let db_path = decide_db_path(&store.root);
        let broker = DbBroker::new(&store.root);
        let new_id = decision.id.clone();
        let prev_id = prev.id.clone();
        let prev_session = prev.session_id.clone();
        let cur_session = session_id.to_string();
        let q_id = question_id.to_string();
        let actor_owned = actor.to_string();
        let ts = decision.created_at.clone();
        let _ = broker.with_conn(
            &db_path,
            actor,
            None,
            "decide.material.superseded_event",
            move |conn| {
                crate::core::events::ensure_tables(conn)?;
                crate::core::events::append_on_conn(
                    conn,
                    crate::core::events::FEDERATION,
                    &serde_json::json!({
                        "event_id": format!("ev_dsup_{}", crate::core::ulid::new_ulid()),
                        "event_type": "decision.superseded",
                        "node_id": new_id,
                        "decision_id": new_id,
                        "supersedes_decision_id": prev_id,
                        "previous_session_id": prev_session,
                        "session_id": cur_session,
                        "question_id": q_id,
                        "cross_session": prev_session != cur_session,
                        "ts": ts,
                        "actor": actor_owned,
                    }),
                )?;
                Ok(())
            },
        );
    }
    Ok(decision)
}

fn build_material_decision_lineage(
    scope_label: &str,
    all_decisions: Vec<Decision>,
    filter_session_id: Option<&str>,
) -> MaterialDecisionHandoffLineage {
    let mut parsed_all: Vec<(Decision, MaterialDecisionAccount)> = Vec::new();
    let mut superseded_by_map: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();

    for d in all_decisions {
        if let Some(acc) = parse_material_decision(&d) {
            if let Some(ref prev_id) = acc.supersedes_decision_id {
                superseded_by_map.insert(prev_id.clone(), d.id.clone());
            }
            parsed_all.push((d, acc));
        }
    }

    let mut active_decisions = Vec::new();
    let mut historical_superseded_or_abandoned = Vec::new();
    let mut unresolved_assumptions = Vec::new();
    let mut proposal_only_followups = Vec::new();

    for (d, acc) in parsed_all {
        if let Some(sid) = filter_session_id
            && d.session_id != sid
        {
            continue;
        }
        let superseded_by = superseded_by_map.get(&d.id).cloned();
        let effective_disposition = if superseded_by.is_some() {
            MaterialDecisionDisposition::Superseded
        } else {
            acc.disposition
        };
        let rec = MaterialDecisionRecord {
            decision_id: d.id,
            session_id: d.session_id,
            question_id: d.question_id,
            chosen_value: d.chosen_value,
            actor: d.actor,
            created_at: d.created_at,
            superseded_by: superseded_by.clone(),
            effective_disposition,
            account: acc,
        };
        if matches!(
            effective_disposition,
            MaterialDecisionDisposition::Superseded | MaterialDecisionDisposition::Abandoned
        ) {
            historical_superseded_or_abandoned.push(rec);
        } else {
            for assumption in &rec.account.assumptions {
                if !assumption.verified {
                    unresolved_assumptions.push(assumption.clone());
                }
            }
            for followup in &rec.account.predicted_followups {
                if !followup.trim().is_empty() && !proposal_only_followups.contains(followup) {
                    proposal_only_followups.push(followup.clone());
                }
            }
            active_decisions.push(rec);
        }
    }

    MaterialDecisionHandoffLineage {
        schema_version: MATERIAL_DECISION_SCHEMA_VERSION.to_string(),
        session_id: scope_label.to_string(),
        active_decisions,
        historical_superseded_or_abandoned,
        unresolved_assumptions,
        proposal_only_followups,
        followups_auto_authorized: false,
    }
}

/// Reconstruct active material decisions, immutable superseded/abandoned history
/// (including cross-session supersession within the same repository), unresolved
/// assumptions, and proposal-only follow-ups across agent handoffs (#2053, #2494).
pub fn reconstruct_material_decision_lineage(
    store: &Store,
    session_id: &str,
) -> Result<MaterialDecisionHandoffLineage, error::DecapodError> {
    let all_decisions = list_decisions(store, None, None)?;
    Ok(build_material_decision_lineage(
        session_id,
        all_decisions,
        Some(session_id),
    ))
}

/// Reconstruct repository-wide material decision lineage across all local sessions (#2494).
pub fn reconstruct_repository_decision_lineage(
    store: &Store,
) -> Result<MaterialDecisionHandoffLineage, error::DecapodError> {
    let all_decisions = list_decisions(store, None, None)?;
    Ok(build_material_decision_lineage(
        "repository",
        all_decisions,
        None,
    ))
}

// ============================================================================
// Adopted Repository Decisions, Advisory Source Retrievals & Check Bindings (#2494)
//
// Built directly on existing `sessions`, `decisions`, `nodes`, `node_edges`,
// and `events` tables (zero new tables or stores). Keeps external source
// retrieval strictly advisory (`authority_class = "advisory"`) and separates
// repository-authorized decision adoption (`D1`, `D2`, ...) from upstream edits
// or visibility loss.
// ============================================================================

pub const ADOPTED_DECISION_SCHEMA_VERSION: &str = "decapod.adopted-decision.v1";
pub const ADOPTED_DECISION_MARKER: &str = "<!-- decapod:adopted-decision:v1 -->\n";
pub const MAX_ADOPTED_DECISION_BYTES: usize = 8_192;

/// Explicit local policy governing how upstream source visibility loss affects a
/// pinned repository decision (#2494).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum UpstreamVisibilityPolicy {
    /// Local adoption remains pinned and valid even when the upstream reference
    /// changes, edits its title, replays feedback, or becomes unavailable.
    #[default]
    PinnedLocal,
    /// An explicit existing repository rule requires revalidation/review when
    /// upstream data loses visibility, while keeping the local decision pinned
    /// rather than revoked.
    RevalidationRequiredOnVisibilityLoss,
}

/// Lifecycle status of an authorized repository-adopted decision (#2494).
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AdoptedDecisionStatus {
    #[default]
    Active,
    Superseded,
    Revoked,
    ReviewRequired,
    /// Explicitly retired with no replacement rule (#2494 A->B->A extension, #2725).
    Retired,
}

/// Optional governed adoption, reversal, and archival metadata carried inside
/// `AdoptedDecisionAccount` (stored in the existing `decisions` table — zero second store).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdoptedDecisionGovernanceMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposer_principal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorizing_principal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_basis: Option<String>,
    /// When set on a rule lineage, ONLY this designated owner principal may accept a
    /// replacement, reversal, or retirement. Agents may propose drafts but never self-accept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_reserved_principal: Option<String>,
    /// Recording timestamp kept strictly separate from `effective_at` (future effective dates).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permitted_evidence_refs: Vec<String>,
    /// True once an archived historical decision's optional payload bytes were removed while
    /// preserving its permitted rationale chain (never recreated on audit reads).
    #[serde(default)]
    pub archived_payload_removed: bool,
}

/// Strictly advisory reference to a local document or external search result (#2494).
/// Preserves namespace, stable ID, granularity, optional version, observed byte digest,
/// scope, and observation time. Never confers repository authority or creates adoption.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdvisorySourceRef {
    pub source_namespace: String,
    pub stable_id: String,
    pub observation_granularity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_version_or_digest: Option<String>,
    /// Content digest of observed bytes — establishes byte identity only, never authority.
    pub observed_digest: String,
    pub scope: String,
    pub observed_at: String,
    /// Must be `"advisory"` (enforced fail-closed).
    pub authority_class: String,
    #[serde(default)]
    pub partial_observation: bool,
    #[serde(default)]
    pub version_missing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Structured repository-adopted decision payload stored inside `decisions.rationale`
/// using `ADOPTED_DECISION_MARKER` (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdoptedDecisionAccount {
    pub schema_version: String,
    pub repo_id: String,
    pub decision_id: String,
    pub decision_version: String,
    pub decision_digest: String,
    pub scope: String,
    pub status: AdoptedDecisionStatus,
    pub effective_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_version: Option<String>,
    pub issuer_principal: String,
    pub authority_domain: String,
    pub criterion_summary: String,
    #[serde(default)]
    pub visibility_policy: UpstreamVisibilityPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisory_source: Option<AdvisorySourceRef>,
    /// Independent governance revision coordinate (separate from evaluated software commit+tree).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_revision: Option<String>,
    /// Optional governed adoption, reversal, authority, and archival metadata (#2494, #2725, #2737).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_meta: Option<AdoptedDecisionGovernanceMeta>,
}

/// Materialized adopted decision record paired with repository-wide supersession state (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdoptedDecisionRecord {
    pub record_id: String,
    pub session_id: String,
    pub question_id: String,
    pub chosen_value: String,
    pub actor: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_record_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_version: Option<String>,
    /// All direct accepted child decision IDs referencing this record as predecessor.
    /// When `len() > 1`, an unresolved competing branch exists and must NOT be settled by clock/arrival/text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superseded_by_children: Vec<String>,
    pub effective_status: AdoptedDecisionStatus,
    pub account: AdoptedDecisionAccount,
}

/// Recorded advisory retrieval/citation event — strictly non-authoritative (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdvisoryRetrievalRecord {
    pub event_id: String,
    pub retrieval_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub actor: String,
    pub recorded_at: String,
    pub source: AdvisorySourceRef,
    /// Always `false`: retrieval or citation never creates repository adoption.
    pub creates_adoption: bool,
}

/// Upstream perturbations that must never silently replace or revoke a pinned local adoption (#2494).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UpstreamPerturbationKind {
    UpstreamVersionPublished,
    TitleOnlyEdit,
    DuplicateFeedbackReplay,
    UpstreamVisibilityLost,
}

/// Deterministic evaluation of an upstream perturbation against a pinned local adoption (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpstreamVisibilityEvaluation {
    pub decision_record_id: String,
    pub decision_id: String,
    pub decision_version: String,
    pub perturbation: UpstreamPerturbationKind,
    pub local_adoption_remains_pinned: bool,
    pub local_decision_revoked: bool,
    pub review_required: bool,
    /// Always `false`: never invents a live upstream dependency.
    pub live_dependency_invented: bool,
    pub reason: String,
}

/// Structured check-to-adopted-decision binding event persisted in `events(stream='verification')` (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionCheckBindingEvent {
    pub check_id: String,
    pub proof_id: String,
    pub obligation_id: String,
    pub decision_record_id: String,
    pub decision_id: String,
    pub decision_version: String,
    pub decision_digest: String,
    pub scope: String,
    pub candidate_commit: String,
    pub candidate_tree: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_revision: Option<String>,
    pub definition_digest: String,
    pub invocation_digest: String,
    pub observation_digest: String,
    pub verdict_hash: String,
    pub input_scope: String,
    pub historical_passed: bool,
    pub evidence_ref: String,
    pub recorded_at: String,
}

/// Independent check execution observation under a specific adopted decision version (#2494).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionCheckObservationEvent {
    pub observation_id: String,
    pub check_id: String,
    pub proof_id: String,
    pub obligation_id: String,
    pub decision_record_id: String,
    pub decision_id: String,
    pub decision_version: String,
    pub decision_digest: String,
    pub scope: String,
    pub candidate_commit: String,
    pub candidate_tree: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_revision: Option<String>,
    pub passed: bool,
    #[serde(default)]
    pub mismatch_details: Vec<String>,
    pub observation_digest: String,
    pub verdict_hash: String,
    pub evidence_ref: String,
    pub observed_at: String,
}

/// Compute the canonical SHA-256 identity digest for an adopted decision version (#2494).
pub fn compute_adopted_decision_digest(
    repo_id: &str,
    decision_id: &str,
    decision_version: &str,
    scope: &str,
    criterion_summary: &str,
) -> String {
    let payload = format!(
        "adopted-decision:v1\nrepo={}\nid={}\nversion={}\nscope={}\ncriterion={}",
        repo_id.trim(),
        decision_id.trim(),
        decision_version.trim(),
        scope.trim(),
        criterion_summary.trim()
    );
    let mut hasher = Sha256::new();
    hasher.update(payload.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

fn validate_advisory_source_ref(source: &AdvisorySourceRef) -> Result<(), error::DecapodError> {
    if source.authority_class.trim() != "advisory" {
        return Err(error::DecapodError::ValidationError(format!(
            "ADVISORY_SOURCE_AUTHORITY_DENIED: external/document sources must have authority_class='advisory', got '{}'",
            source.authority_class
        )));
    }
    if source.source_namespace.trim().is_empty()
        || source.stable_id.trim().is_empty()
        || source.observation_granularity.trim().is_empty()
        || source.observed_digest.trim().is_empty()
        || source.scope.trim().is_empty()
        || source.observed_at.trim().is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "ADVISORY_SOURCE_FIELDS_REQUIRED: source_namespace, stable_id, observation_granularity, observed_digest, scope, and observed_at are required".into(),
        ));
    }
    Ok(())
}

pub fn validate_adopted_decision_account(
    account: &AdoptedDecisionAccount,
) -> Result<String, error::DecapodError> {
    if account.schema_version != ADOPTED_DECISION_SCHEMA_VERSION {
        return Err(error::DecapodError::ValidationError(format!(
            "ADOPTED_DECISION_SCHEMA_UNSUPPORTED: expected '{ADOPTED_DECISION_SCHEMA_VERSION}', got '{}'",
            account.schema_version
        )));
    }
    if account.repo_id.trim().is_empty()
        || account.decision_id.trim().is_empty()
        || account.decision_version.trim().is_empty()
        || account.scope.trim().is_empty()
        || account.effective_at.trim().is_empty()
        || account.issuer_principal.trim().is_empty()
        || account.authority_domain.trim().is_empty()
        || account.criterion_summary.trim().is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "ADOPTED_DECISION_FIELDS_REQUIRED: repo_id, decision_id, decision_version, scope, effective_at, issuer_principal, authority_domain, and criterion_summary are required".into(),
        ));
    }
    let expected_digest = compute_adopted_decision_digest(
        &account.repo_id,
        &account.decision_id,
        &account.decision_version,
        &account.scope,
        &account.criterion_summary,
    );
    if account.decision_digest != expected_digest {
        return Err(error::DecapodError::ValidationError(format!(
            "ADOPTED_DECISION_DIGEST_MISMATCH: expected '{expected_digest}', got '{}'",
            account.decision_digest
        )));
    }
    if let Some(ref src) = account.advisory_source {
        validate_advisory_source_ref(src)?;
    }
    let serialized = serde_json::to_string(account).map_err(|e| {
        error::DecapodError::ValidationError(format!("failed to serialize adopted decision: {e}"))
    })?;
    if serialized.len() > MAX_ADOPTED_DECISION_BYTES {
        return Err(error::DecapodError::ValidationError(format!(
            "ADOPTED_DECISION_BUDGET_EXCEEDED: serialized payload ({} bytes) exceeds {} byte limit",
            serialized.len(),
            MAX_ADOPTED_DECISION_BYTES
        )));
    }
    Ok(format!("{ADOPTED_DECISION_MARKER}{serialized}"))
}

/// Parse an [`AdoptedDecisionAccount`] from an existing [`Decision`].
pub fn parse_adopted_decision(decision: &Decision) -> Option<AdoptedDecisionAccount> {
    let raw = decision.rationale.strip_prefix(ADOPTED_DECISION_MARKER)?;
    serde_json::from_str::<AdoptedDecisionAccount>(raw).ok()
}

/// Record an authorized repository-adopted decision version (`D1`, `D2`, ...) inside an
/// active decision session, allowing authorized cross-session supersession within the
/// same `(repo_id, decision_id, scope)` lineage (#2494).
pub fn record_adopted_decision(
    store: &Store,
    session_id: &str,
    actor: &str,
    account: &AdoptedDecisionAccount,
) -> Result<AdoptedDecisionRecord, error::DecapodError> {
    let encoded_rationale = validate_adopted_decision_account(account)?;
    crate::core::storage_contracts::validate_decide_record_write(
        session_id,
        &account.decision_id,
        &account.decision_version,
        &encoded_rationale,
        actor,
    )?;

    let prev_record = if let Some(ref prev_id) = account.supersedes_decision_id {
        let prev = get_decision(store, prev_id)?;
        let prev_acc = parse_adopted_decision(&prev).ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "ADOPTED_DECISION_SUPERSEDE_TARGET_INVALID: decision '{prev_id}' is not an adopted repository decision"
            ))
        })?;
        if prev_acc.repo_id != account.repo_id
            || prev_acc.decision_id != account.decision_id
            || prev_acc.scope != account.scope
        {
            return Err(error::DecapodError::ValidationError(format!(
                "ADOPTED_DECISION_SCOPE_MISMATCH: cannot supersede ({}, {}, {}) with ({}, {}, {})",
                prev_acc.repo_id,
                prev_acc.decision_id,
                prev_acc.scope,
                account.repo_id,
                account.decision_id,
                account.scope
            )));
        }
        if prev_acc.decision_version == account.decision_version {
            return Err(error::DecapodError::ValidationError(format!(
                "ADOPTED_DECISION_VERSION_CONFLICT: superseding decision must advance version beyond '{}'",
                prev_acc.decision_version
            )));
        }
        Some((prev, prev_acc))
    } else {
        None
    };

    let broker = DbBroker::new(&store.root);
    let db_path = decide_db_path(&store.root);
    let (tree_id, session_fed_node_id) =
        broker.with_conn(&db_path, actor, None, "decide.adopted.lookup", |conn| {
            let mut stmt = conn.prepare(
                "SELECT tree_id, federation_node_id, status FROM sessions WHERE id = ?1",
            )?;
            let row = stmt
                .query_row(params![session_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .map_err(|_| {
                    error::DecapodError::NotFound(format!("Session '{session_id}' not found"))
                })?;
            if row.2 != "active" {
                return Err(error::DecapodError::ValidationError(format!(
                    "Session '{}' is '{}', not 'active'",
                    session_id, row.2
                )));
            }
            Ok((row.0, row.1))
        })?;

    let now = now_ts();
    let record_id = format!("DD_{}", crate::core::ulid::new_ulid());
    let question_text = format!(
        "Adopt repository decision '{}' in scope '{}'",
        account.decision_id, account.scope
    );

    let fed_node_id = if let Some(ref session_fed_id) = session_fed_node_id {
        Some(create_decision_federation_node(
            store,
            &record_id,
            session_fed_id,
            &question_text,
            &account.criterion_summary,
            &tree_id,
            actor,
        )?)
    } else {
        None
    };

    let record_id_db = record_id.clone();
    let session_id_db = session_id.to_string();
    let question_id_db = account.decision_id.clone();
    let tree_id_db = tree_id.clone();
    let question_text_db = question_text.clone();
    let chosen_value_db = account.decision_version.clone();
    let chosen_label_db = account.criterion_summary.clone();
    let rationale_db = encoded_rationale.clone();
    let fed_node_db = fed_node_id.clone();
    let now_db = now.clone();
    let actor_db = actor.to_string();
    let account_ev = account.clone();
    let prev_id_ev = prev_record.as_ref().map(|(p, _)| p.id.clone());
    let prev_session_ev = prev_record.as_ref().map(|(p, _)| p.session_id.clone());

    broker.with_conn(&db_path, actor, None, "decide.adopted.record", move |conn| {
        conn.execute(
            "INSERT INTO decisions(id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label, rationale, federation_node_id, created_at, actor)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                record_id_db,
                session_id_db,
                question_id_db,
                tree_id_db,
                question_text_db,
                chosen_value_db,
                chosen_label_db,
                rationale_db,
                fed_node_db,
                now_db,
                actor_db,
            ],
        )?;
        conn.execute(
            "UPDATE sessions SET updated_at = ?1 WHERE id = ?2",
            params![now_db, session_id_db],
        )?;
        crate::core::events::ensure_tables(conn)?;
        crate::core::events::append_on_conn(
            conn,
            crate::core::events::FEDERATION,
            &serde_json::json!({
                "event_id": format!("ev_ad_{}", crate::core::ulid::new_ulid()),
                "event_type": if prev_id_ev.is_some() { "decision.adopted.superseded" } else { "decision.adopted" },
                "node_id": record_id_db,
                "decision_record_id": record_id_db,
                "repo_id": account_ev.repo_id,
                "decision_id": account_ev.decision_id,
                "decision_version": account_ev.decision_version,
                "decision_digest": account_ev.decision_digest,
                "scope": account_ev.scope,
                "effective_at": account_ev.effective_at,
                "supersedes_decision_id": prev_id_ev,
                "previous_session_id": prev_session_ev,
                "session_id": session_id_db,
                "issuer_principal": account_ev.issuer_principal,
                "authority_domain": account_ev.authority_domain,
                "governance_revision": account_ev.governance_revision,
                "ts": now_db,
                "actor": actor_db,
            }),
        )?;
        Ok(())
    })?;

    if let (Some((prev_d, _)), Some(new_fed)) = (prev_record.as_ref(), fed_node_id.as_deref())
        && let Some(prev_fed) = prev_d.federation_node_id.as_deref()
    {
        let _ = federation::add_edge(store, new_fed, prev_fed, "supersedes");
    }

    Ok(AdoptedDecisionRecord {
        record_id,
        session_id: session_id.to_string(),
        question_id: account.decision_id.clone(),
        chosen_value: account.decision_version.clone(),
        actor: actor.to_string(),
        created_at: now,
        superseded_by_record_id: None,
        superseded_by_version: None,
        superseded_by_children: Vec::new(),
        effective_status: account.status,
        account: account.clone(),
    })
}

/// Strictly read-only reconstruction of repository-adopted decisions across all sessions
/// from an open `PRAGMA query_only = ON` SQLite snapshot (#2494).
pub fn read_adopted_decisions_readonly(
    conn: &crate::core::db::Connection,
    scope_filter: Option<&str>,
) -> Vec<AdoptedDecisionRecord> {
    let has_table = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'decisions' LIMIT 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
        .is_some();
    if !has_table {
        return Vec::new();
    }
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label,
                COALESCE(rationale, ''), COALESCE(user_note, ''), federation_node_id, created_at, actor
         FROM decisions ORDER BY created_at ASC, id ASC LIMIT 512",
    ) else {
        return Vec::new();
    };
    let rows: Vec<Decision> = stmt
        .query_map([], |row| {
            Ok(Decision {
                id: row.get(0)?,
                session_id: row.get(1)?,
                question_id: row.get(2)?,
                tree_id: row.get(3)?,
                question_text: row.get(4)?,
                chosen_value: row.get(5)?,
                chosen_label: row.get(6)?,
                rationale: row.get(7)?,
                user_note: row.get(8)?,
                federation_node_id: row.get(9)?,
                created_at: row.get(10)?,
                actor: row.get(11)?,
            })
        })
        .map(|it| it.flatten().collect())
        .unwrap_or_default();

    let mut children_by_prev: std::collections::BTreeMap<String, Vec<(String, String)>> =
        std::collections::BTreeMap::new();
    let mut parsed: Vec<(Decision, AdoptedDecisionAccount)> = Vec::new();
    for d in rows {
        if let Some(acc) = parse_adopted_decision(&d) {
            if let Some(ref prev_id) = acc.supersedes_decision_id {
                children_by_prev
                    .entry(prev_id.clone())
                    .or_default()
                    .push((d.id.clone(), acc.decision_version.clone()));
            }
            parsed.push((d, acc));
        }
    }

    parsed
        .into_iter()
        .filter(|(_, acc)| scope_filter.is_none_or(|s| acc.scope == s))
        .map(|(d, acc)| {
            let children = children_by_prev.get(&d.id).cloned().unwrap_or_default();
            // Only emit a deterministic single successor link when there is exactly one child;
            // competing branches stay preserved in `superseded_by_children` without settling by arrival/clock.
            let single_sup = (children.len() == 1).then(|| children[0].clone());
            let effective_status = if !children.is_empty() {
                AdoptedDecisionStatus::Superseded
            } else {
                acc.status
            };
            AdoptedDecisionRecord {
                record_id: d.id,
                session_id: d.session_id,
                question_id: d.question_id,
                chosen_value: d.chosen_value,
                actor: d.actor,
                created_at: d.created_at,
                superseded_by_record_id: single_sup.as_ref().map(|(id, _)| id.clone()),
                superseded_by_version: single_sup.map(|(_, ver)| ver),
                superseded_by_children: children.into_iter().map(|(id, _)| id).collect(),
                effective_status,
                account: acc,
            }
        })
        .collect()
}

/// Record an advisory retrieval or citation of a local document or external search result.
/// Strictly writes an advisory event only and NEVER creates an adopted repository decision (#2494).
pub fn record_advisory_source_retrieval(
    store: &Store,
    task_id: Option<&str>,
    actor: &str,
    source: &AdvisorySourceRef,
) -> Result<AdvisoryRetrievalRecord, error::DecapodError> {
    validate_advisory_source_ref(source)?;
    let db_path = decide_db_path(&store.root);
    let broker = DbBroker::new(&store.root);
    let event_id = format!("ev_adv_{}", crate::core::ulid::new_ulid());
    let retrieval_id = format!("AR_{}", crate::core::ulid::new_ulid());
    let recorded_at = crate::core::time::now_epoch_z();
    let rec = AdvisoryRetrievalRecord {
        event_id: event_id.clone(),
        retrieval_id: retrieval_id.clone(),
        task_id: task_id.map(str::to_string),
        actor: actor.to_string(),
        recorded_at: recorded_at.clone(),
        source: source.clone(),
        creates_adoption: false,
    };
    let rec_for_db = rec.clone();
    broker.with_conn(
        &db_path,
        actor,
        None,
        "decide.advisory_source_retrieval",
        move |conn| {
            crate::core::events::ensure_tables(conn)?;
            crate::core::events::append_on_conn(
                conn,
                crate::core::events::FEDERATION,
                &serde_json::json!({
                    "event_id": rec_for_db.event_id,
                    "event_type": "advisory.source.retrieved",
                    "retrieval_id": rec_for_db.retrieval_id,
                    "task_id": rec_for_db.task_id,
                    "creates_adoption": false,
                    "source": rec_for_db.source,
                    "ts": rec_for_db.recorded_at,
                    "actor": rec_for_db.actor,
                }),
            )?;
            Ok(())
        },
    )?;
    Ok(rec)
}

/// Evaluate how an upstream source perturbation affects a pinned local repository adoption (#2494).
/// Upstream v2 publication, title-only edits, duplicate feedback replays, and visibility loss
/// NEVER silently replace or revoke a pinned local decision and NEVER invent a live dependency.
pub fn evaluate_upstream_perturbation(
    record: &AdoptedDecisionRecord,
    perturbation: UpstreamPerturbationKind,
) -> UpstreamVisibilityEvaluation {
    match perturbation {
        UpstreamPerturbationKind::UpstreamVersionPublished => UpstreamVisibilityEvaluation {
            decision_record_id: record.record_id.clone(),
            decision_id: record.account.decision_id.clone(),
            decision_version: record.account.decision_version.clone(),
            perturbation,
            local_adoption_remains_pinned: true,
            local_decision_revoked: false,
            review_required: false,
            live_dependency_invented: false,
            reason: "Upstream version publication is advisory only and never replaces pinned local adoption without authorized repository supersession.".to_string(),
        },
        UpstreamPerturbationKind::TitleOnlyEdit => UpstreamVisibilityEvaluation {
            decision_record_id: record.record_id.clone(),
            decision_id: record.account.decision_id.clone(),
            decision_version: record.account.decision_version.clone(),
            perturbation,
            local_adoption_remains_pinned: true,
            local_decision_revoked: false,
            review_required: false,
            live_dependency_invented: false,
            reason: "Upstream title-only edit does not alter or replace the pinned local adopted decision.".to_string(),
        },
        UpstreamPerturbationKind::DuplicateFeedbackReplay => UpstreamVisibilityEvaluation {
            decision_record_id: record.record_id.clone(),
            decision_id: record.account.decision_id.clone(),
            decision_version: record.account.decision_version.clone(),
            perturbation,
            local_adoption_remains_pinned: true,
            local_decision_revoked: false,
            review_required: false,
            live_dependency_invented: false,
            reason: "Duplicate advisory feedback replay is idempotent/non-authoritative and does not replace pinned local adoption.".to_string(),
        },
        UpstreamPerturbationKind::UpstreamVisibilityLost => match record.account.visibility_policy {
            UpstreamVisibilityPolicy::PinnedLocal => UpstreamVisibilityEvaluation {
                decision_record_id: record.record_id.clone(),
                decision_id: record.account.decision_id.clone(),
                decision_version: record.account.decision_version.clone(),
                perturbation,
                local_adoption_remains_pinned: true,
                local_decision_revoked: false,
                review_required: false,
                live_dependency_invented: false,
                reason: "Upstream visibility loss does not revoke pinned local adoption and never invents a live dependency.".to_string(),
            },
            UpstreamVisibilityPolicy::RevalidationRequiredOnVisibilityLoss => {
                UpstreamVisibilityEvaluation {
                    decision_record_id: record.record_id.clone(),
                    decision_id: record.account.decision_id.clone(),
                    decision_version: record.account.decision_version.clone(),
                    perturbation,
                    local_adoption_remains_pinned: true,
                    local_decision_revoked: false,
                    review_required: true,
                    live_dependency_invented: false,
                    reason: "Existing repository rule requires review when upstream data loses visibility; local adoption remains pinned and is NOT revoked.".to_string(),
                }
            }
        },
    }
}

/// Record an explicit check binding to a specific adopted repository decision version
/// on `events(stream='verification', event_type='decision.check.bound')` (#2494).
pub fn record_decision_check_binding(
    store: &Store,
    binding: &DecisionCheckBindingEvent,
    actor: &str,
) -> Result<String, error::DecapodError> {
    if binding.check_id.trim().is_empty()
        || binding.obligation_id.trim().is_empty()
        || binding.decision_id.trim().is_empty()
        || binding.decision_version.trim().is_empty()
        || binding.decision_digest.trim().is_empty()
        || binding.scope.trim().is_empty()
        || binding.candidate_commit.trim().is_empty()
        || binding.candidate_tree.trim().is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "DECISION_CHECK_BINDING_INVALID: check_id, obligation_id, decision coordinates, scope, and pinned commit/tree are required".into(),
        ));
    }
    let db_path = decide_db_path(&store.root);
    let broker = DbBroker::new(&store.root);
    let event_id = format!("ev_dcb_{}", crate::core::ulid::new_ulid());
    let ev_id_db = event_id.clone();
    let binding_db = binding.clone();
    let actor_db = actor.to_string();
    broker.with_conn(
        &db_path,
        actor,
        None,
        "decide.check_binding.record",
        move |conn| {
            crate::core::events::ensure_tables(conn)?;
            crate::core::events::append_on_conn(
                conn,
                crate::core::events::VERIFICATION,
                &serde_json::json!({
                    "event_id": ev_id_db,
                    "event_type": "decision.check.bound",
                    "check_id": binding_db.check_id,
                    "proof_id": binding_db.proof_id,
                    "obligation_id": binding_db.obligation_id,
                    "decision_record_id": binding_db.decision_record_id,
                    "decision_id": binding_db.decision_id,
                    "decision_version": binding_db.decision_version,
                    "decision_digest": binding_db.decision_digest,
                    "scope": binding_db.scope,
                    "candidate_commit": binding_db.candidate_commit,
                    "candidate_tree": binding_db.candidate_tree,
                    "governance_revision": binding_db.governance_revision,
                    "definition_digest": binding_db.definition_digest,
                    "invocation_digest": binding_db.invocation_digest,
                    "observation_digest": binding_db.observation_digest,
                    "verdict_hash": binding_db.verdict_hash,
                    "input_scope": binding_db.input_scope,
                    "historical_passed": binding_db.historical_passed,
                    "evidence_ref": binding_db.evidence_ref,
                    "ts": binding_db.recorded_at,
                    "actor": actor_db,
                }),
            )?;
            Ok(())
        },
    )?;
    Ok(event_id)
}

/// Record an independent check observation evaluated against an adopted repository
/// decision version on `events(stream='verification', event_type='decision.check.observed')` (#2494).
pub fn record_decision_check_observation(
    store: &Store,
    observation: &DecisionCheckObservationEvent,
    actor: &str,
) -> Result<String, error::DecapodError> {
    if observation.observation_id.trim().is_empty()
        || observation.check_id.trim().is_empty()
        || observation.decision_id.trim().is_empty()
        || observation.decision_version.trim().is_empty()
        || observation.decision_digest.trim().is_empty()
        || observation.scope.trim().is_empty()
        || observation.candidate_commit.trim().is_empty()
        || observation.candidate_tree.trim().is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "DECISION_CHECK_OBSERVATION_INVALID: observation_id, check_id, decision coordinates, scope, and pinned commit/tree are required".into(),
        ));
    }
    let db_path = decide_db_path(&store.root);
    let broker = DbBroker::new(&store.root);
    let event_id = format!("ev_dco_{}", crate::core::ulid::new_ulid());
    let ev_id_db = event_id.clone();
    let obs_db = observation.clone();
    let actor_db = actor.to_string();
    broker.with_conn(
        &db_path,
        actor,
        None,
        "decide.check_observation.record",
        move |conn| {
            crate::core::events::ensure_tables(conn)?;
            crate::core::events::append_on_conn(
                conn,
                crate::core::events::VERIFICATION,
                &serde_json::json!({
                    "event_id": ev_id_db,
                    "event_type": "decision.check.observed",
                    "observation_id": obs_db.observation_id,
                    "check_id": obs_db.check_id,
                    "proof_id": obs_db.proof_id,
                    "obligation_id": obs_db.obligation_id,
                    "decision_record_id": obs_db.decision_record_id,
                    "decision_id": obs_db.decision_id,
                    "decision_version": obs_db.decision_version,
                    "decision_digest": obs_db.decision_digest,
                    "scope": obs_db.scope,
                    "candidate_commit": obs_db.candidate_commit,
                    "candidate_tree": obs_db.candidate_tree,
                    "governance_revision": obs_db.governance_revision,
                    "passed": obs_db.passed,
                    "mismatch_details": obs_db.mismatch_details,
                    "observation_digest": obs_db.observation_digest,
                    "verdict_hash": obs_db.verdict_hash,
                    "evidence_ref": obs_db.evidence_ref,
                    "ts": obs_db.observed_at,
                    "actor": actor_db,
                }),
            )?;
            Ok(())
        },
    )?;
    Ok(event_id)
}

// ============================================================================
// Governed Decision Reversal (A -> B -> A), Authority Enforcement,
// Competing Branches, Retirement & Read-Only Separation (#2494, #2725, #2737)
//
// Operates strictly on the EXISTING `decisions` and `events` tables (plus
// SidecarStateRepo ControlPlane streams when local sidecar runs without SQLite).
// Introduces ZERO second decision store.
// ============================================================================

/// Non-governing draft decision proposal stored in `events(stream='federation')` (#2494, #2725).
/// A proposal can NEVER govern, supersede, or appoint a successor until explicitly accepted
/// under current authority and expected predecessor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionProposalAccount {
    pub proposal_id: String,
    pub repo_id: String,
    pub decision_id: String,
    pub proposed_version: String,
    pub scope: String,
    pub expected_predecessor_record_id: String,
    pub criterion_summary: String,
    pub reason: String,
    pub proposer_principal: String,
    pub effective_at: String,
    pub recorded_at: String,
    #[serde(default)]
    pub status: AdoptedDecisionStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permitted_evidence_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_revision: Option<String>,
}

/// Explicit owner/principal consent cryptographically bound to one exact proposal digest
/// and expected predecessor (#2494, #2725). An edited proposal carrying old consent fails
/// digest verification fail-closed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionConsentAttestation {
    pub proposal_id: String,
    pub proposal_digest: String,
    pub expected_predecessor_record_id: String,
    pub authorizing_principal: String,
    pub authority_basis: String,
    pub granted_at: String,
    pub decision_id: String,
    pub scope: String,
}

/// Governed adoption/reversal/retirement request processed atomically against the existing
/// `decisions` table (#2494, #2725).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GovernedDecisionAdoptionRequest {
    pub account: AdoptedDecisionAccount,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_predecessor_record_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<DecisionProposalAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent: Option<DecisionConsentAttestation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// Optional explicit record ID replay probe (rejected if already present in lineage).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_record_id: Option<String>,
}

/// Canonical status for fresh-reader query **(a) "what governs now?"** (#2494, #2725).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GoverningDecisionStatus {
    Governing,
    RetiredNoActiveRule,
    ConflictUnresolved,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompetingBranchSummary {
    pub record_id: String,
    pub decision_version: String,
    pub criterion_summary: String,
    pub supersedes_decision_id: Option<String>,
    pub effective_at: String,
    pub recorded_at: Option<String>,
}

/// Strictly read-only answer to **(a) "what governs now?"** (#2494, #2725).
/// Never emits a former rule, draft proposal, or not-yet-effective rule as `current_rule`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GoverningDecisionResolution {
    pub repo_id: String,
    pub decision_id: String,
    pub scope: String,
    pub as_of_ts: String,
    pub status: GoverningDecisionStatus,
    pub reason_code: String,
    /// Strictly at most ONE currently in-force rule. Former rules NEVER appear here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_rule: Option<AdoptedDecisionRecord>,
    /// Accepted future-effective adoptions (`effective_at > as_of_ts`) held separate from `current_rule`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_future_adoptions: Vec<AdoptedDecisionRecord>,
    /// Unresolved competing accepted branches preserved without settling by clock, arrival, or text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub competing_heads: Vec<CompetingBranchSummary>,
    /// Always `false`: structurally impossible for former rules to be emitted as current instructions.
    pub former_rules_emitted_as_current: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_max_event_seq: Option<u64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DecisionPayloadAvailability {
    Available,
    ArchivedPayloadRemoved,
    WithheldUnavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionLineageStep {
    pub record_id: String,
    pub decision_id: String,
    pub decision_version: String,
    pub decision_digest: String,
    pub scope: String,
    pub status: AdoptedDecisionStatus,
    pub criterion_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposer_principal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorizing_principal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_basis: Option<String>,
    pub effective_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permitted_evidence_refs: Vec<String>,
    pub payload_availability: DecisionPayloadAvailability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisory_source: Option<AdvisorySourceRef>,
}

/// Strictly read-only answer to **(b) "why was the earlier choice made?"** in either direction
/// (#2494, #2725, #2737), keeping historical reliance strictly separate from current governance.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionLineageExplanation {
    pub repo_id: String,
    pub decision_id: String,
    pub scope: String,
    pub as_of_ts: String,
    pub start_selector: String,
    pub governing_status: GoverningDecisionStatus,
    /// Exact version actually used at `start_selector` (never overwritten by later wording).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_version: Option<DecisionLineageStep>,
    /// Currently applicable governing rule kept strictly separate from `used_version`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currently_applicable_successor: Option<DecisionLineageStep>,
    /// Ordered rationale chain walking backward from `start_selector` to its exact predecessors
    /// (e.g., `[D3, D2, D1]`), preserving permitted rationale even when D2's payload was archived.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rationale_chain: Vec<DecisionLineageStep>,
    pub payload_recreated_for_audit: bool,
}

/// Compute the deterministic SHA-256 digest binding explicit owner consent to one exact
/// proposal payload and expected predecessor (#2494, #2725).
pub fn compute_decision_proposal_digest(proposal: &DecisionProposalAccount) -> String {
    let payload = format!(
        "decision-proposal:v1\nproposal_id={}\nrepo={}\ndecision_id={}\nversion={}\nscope={}\npredecessor={}\nstatus={:?}\ncriterion={}\nreason={}\nproposer={}\neffective_at={}",
        proposal.proposal_id.trim(),
        proposal.repo_id.trim(),
        proposal.decision_id.trim(),
        proposal.proposed_version.trim(),
        proposal.scope.trim(),
        proposal.expected_predecessor_record_id.trim(),
        proposal.status,
        proposal.criterion_summary.trim(),
        proposal.reason.trim(),
        proposal.proposer_principal.trim(),
        proposal.effective_at.trim(),
    );
    let mut hasher = Sha256::new();
    hasher.update(payload.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

/// Record a non-governing draft decision proposal in `events(stream='federation')` (#2494, #2725).
/// Draft proposals NEVER modify `decisions` and NEVER govern or appoint a successor.
pub fn submit_decision_proposal(
    store: &Store,
    session_id: &str,
    actor: &str,
    proposal: &DecisionProposalAccount,
) -> Result<(String, String), error::DecapodError> {
    if proposal.proposal_id.trim().is_empty()
        || proposal.repo_id.trim().is_empty()
        || proposal.decision_id.trim().is_empty()
        || proposal.proposed_version.trim().is_empty()
        || proposal.scope.trim().is_empty()
        || proposal.expected_predecessor_record_id.trim().is_empty()
        || proposal.criterion_summary.trim().is_empty()
        || proposal.proposer_principal.trim().is_empty()
        || proposal.effective_at.trim().is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "DECISION_PROPOSAL_INVALID: required proposal fields must be non-empty".into(),
        ));
    }
    let digest = compute_decision_proposal_digest(proposal);
    let db_path = decide_db_path(&store.root);
    let broker = DbBroker::new(&store.root);
    let event_id = format!("ev_dp_{}", crate::core::ulid::new_ulid());
    let ev_id_db = event_id.clone();
    let digest_db = digest.clone();
    let prop_db = proposal.clone();
    let sess_db = session_id.to_string();
    let actor_db = actor.to_string();
    broker.with_conn(
        &db_path,
        actor,
        None,
        "decide.proposal.submit",
        move |conn| {
            crate::core::events::ensure_tables(conn)?;
            crate::core::events::append_on_conn(
                conn,
                crate::core::events::FEDERATION,
                &serde_json::json!({
                    "event_id": ev_id_db,
                    "event_type": "decision.proposal.created",
                    "session_id": sess_db,
                    "proposal_id": prop_db.proposal_id,
                    "proposal_digest": digest_db,
                    "governs_current_rule": false,
                    "proposal": prop_db,
                    "ts": prop_db.recorded_at,
                    "actor": actor_db,
                }),
            )?;
            Ok(())
        },
    )?;
    Ok((event_id, digest))
}

/// Record explicit rejection of a draft proposal (`decision.proposal.rejected`).
/// A rejected proposal can NEVER govern or be accepted later.
pub fn reject_decision_proposal(
    store: &Store,
    actor: &str,
    proposal_id: &str,
    reason: &str,
) -> Result<String, error::DecapodError> {
    if proposal_id.trim().is_empty() || reason.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "DECISION_PROPOSAL_REJECTION_INVALID: proposal_id and reason are required".into(),
        ));
    }
    let db_path = decide_db_path(&store.root);
    let broker = DbBroker::new(&store.root);
    let event_id = format!("ev_dpr_{}", crate::core::ulid::new_ulid());
    let ev_id_db = event_id.clone();
    let pid_db = proposal_id.to_string();
    let reason_db = reason.to_string();
    let actor_db = actor.to_string();
    let ts = now_ts();
    broker.with_conn(
        &db_path,
        actor,
        None,
        "decide.proposal.reject",
        move |conn| {
            crate::core::events::ensure_tables(conn)?;
            crate::core::events::append_on_conn(
                conn,
                crate::core::events::FEDERATION,
                &serde_json::json!({
                    "event_id": ev_id_db,
                    "event_type": "decision.proposal.rejected",
                    "proposal_id": pid_db,
                    "reason": reason_db,
                    "governs_current_rule": false,
                    "ts": ts,
                    "actor": actor_db,
                }),
            )?;
            Ok(())
        },
    )?;
    Ok(event_id)
}

fn canonical_governed_adoption_fingerprint(account: &AdoptedDecisionAccount) -> String {
    let meta = account.governance_meta.as_ref();
    let payload = format!(
        "gov-adopt:v1|repo={}|id={}|ver={}|scope={}|status={:?}|eff={}|prev={}|crit={}|reason={}|prop={}|auth={}|basis={}",
        account.repo_id.trim(),
        account.decision_id.trim(),
        account.decision_version.trim(),
        account.scope.trim(),
        account.status,
        account.effective_at.trim(),
        account.supersedes_decision_id.as_deref().unwrap_or(""),
        account.criterion_summary.trim(),
        meta.and_then(|m| m.reason.as_deref()).unwrap_or("").trim(),
        meta.and_then(|m| m.proposer_principal.as_deref())
            .unwrap_or("")
            .trim(),
        meta.and_then(|m| m.authorizing_principal.as_deref())
            .unwrap_or("")
            .trim(),
        meta.and_then(|m| m.authority_basis.as_deref())
            .unwrap_or("")
            .trim(),
    );
    let mut hasher = Sha256::new();
    hasher.update(payload.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

/// Atomically accept a governed repository decision adoption, reversal (e.g. 30 -> 7 -> 30),
/// future-effective adoption, or retirement without replacement inside the existing `decisions`
/// table (#2494, #2725).
///
/// Enforces:
/// - Idempotent duplicate delivery (returns existing record; rejects conflicting payload).
/// - Non-empty reason for every supersession, reversal, or retirement.
/// - Distinct decision version and record ID across lineage (replayed D1 cannot become D3).
/// - Owner-reserved authority (agents may propose but never self-accept; rejected proposals fail;
///   edited proposals carrying old consent fail digest verification).
/// - Expected predecessor CAS (refuses stale attempts when predecessor is already superseded).
pub fn accept_governed_decision_adoption(
    store: &Store,
    session_id: &str,
    actor: &str,
    req: &GovernedDecisionAdoptionRequest,
) -> Result<AdoptedDecisionRecord, error::DecapodError> {
    let mut account = req.account.clone();
    if let Some(ref idem) = req.idempotency_key {
        let meta = account
            .governance_meta
            .get_or_insert_with(AdoptedDecisionGovernanceMeta::default);
        if meta.idempotency_key.is_none() {
            meta.idempotency_key = Some(idem.clone());
        }
    }
    let encoded_rationale = validate_adopted_decision_account(&account)?;
    crate::core::storage_contracts::validate_decide_record_write(
        session_id,
        &account.decision_id,
        &account.decision_version,
        &encoded_rationale,
        actor,
    )?;

    let effective_idem = req
        .idempotency_key
        .as_deref()
        .or_else(|| {
            account
                .governance_meta
                .as_ref()
                .and_then(|m| m.idempotency_key.as_deref())
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let req_fp = canonical_governed_adoption_fingerprint(&account);
    let expected_prev_id = req
        .expected_predecessor_record_id
        .clone()
        .or_else(|| account.supersedes_decision_id.clone());

    if let (Some(exp), Some(sup)) = (
        req.expected_predecessor_record_id.as_deref(),
        account.supersedes_decision_id.as_deref(),
    ) && exp != sup
    {
        return Err(error::DecapodError::ValidationError(format!(
            "DECISION_PREDECESSOR_MISMATCH: expected_predecessor '{exp}' != supersedes_decision_id '{sup}'"
        )));
    }

    // Require explicit non-empty reason for any supersession, reversal, or retirement.
    let reason_text = account
        .governance_meta
        .as_ref()
        .and_then(|m| m.reason.as_deref())
        .map(str::trim)
        .unwrap_or("");
    if (expected_prev_id.is_some() || account.status == AdoptedDecisionStatus::Retired)
        && reason_text.is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "DECISION_REASON_REQUIRED: superseding, reversing, or retiring a decision requires a non-empty reason".into(),
        ));
    }

    // Verify proposal/consent cryptographic binding if either is supplied.
    if let Some(ref prop) = req.proposal {
        let computed = compute_decision_proposal_digest(prop);
        if prop.repo_id != account.repo_id
            || prop.decision_id != account.decision_id
            || prop.scope != account.scope
            || prop.proposed_version != account.decision_version
            || prop.criterion_summary != account.criterion_summary
            || prop.effective_at != account.effective_at
            || prop.reason.trim() != reason_text
        {
            return Err(error::DecapodError::ValidationError(
                "DECISION_PROPOSAL_CONTENT_MISMATCH: adoption account diverges from referenced proposal".into(),
            ));
        }
        if let Some(ref consent) = req.consent {
            if consent.proposal_id != prop.proposal_id || consent.proposal_digest != computed {
                return Err(error::DecapodError::ValidationError(
                    "DECISION_CONSENT_PROPOSAL_MISMATCH: consent attestation does not match the current proposal digest (edited proposal carrying old consent rejected)".into(),
                ));
            }
            if expected_prev_id.as_deref() != Some(consent.expected_predecessor_record_id.as_str())
                || consent.decision_id != account.decision_id
                || consent.scope != account.scope
            {
                return Err(error::DecapodError::ValidationError(
                    "DECISION_CONSENT_PREDECESSOR_MISMATCH: consent attestation does not match expected predecessor or scope".into(),
                ));
            }
        }
    } else if let Some(ref consent) = req.consent {
        // Consent supplied without proposal struct: still enforce proposal_digest in governance_meta.
        let meta_digest = account
            .governance_meta
            .as_ref()
            .and_then(|m| m.proposal_digest.as_deref())
            .unwrap_or("");
        if meta_digest.is_empty() || meta_digest != consent.proposal_digest {
            return Err(error::DecapodError::ValidationError(
                "DECISION_CONSENT_PROPOSAL_MISMATCH: consent digest does not match account proposal_digest".into(),
            ));
        }
    }

    let db_path = decide_db_path(&store.root);
    let broker = DbBroker::new(&store.root);

    let session_id_s = session_id.to_string();
    let actor_s = actor.to_string();
    let proposal_opt = req.proposal.clone();
    let consent_opt = req.consent.clone();
    let requested_rec_id = req.requested_record_id.clone();

    let (inserted, prev_fed_link) = broker.with_conn(
        &db_path,
        actor,
        None,
        "decide.adopted.governed_accept",
        move |conn| {
            let mut stmt = conn.prepare(
                "SELECT tree_id, federation_node_id, status FROM sessions WHERE id = ?1",
            )?;
            let (tree_id, _session_fed, sess_status) = stmt
                .query_row(params![session_id_s], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .map_err(|_| {
                    error::DecapodError::NotFound(format!("Session '{session_id_s}' not found"))
                })?;
            if sess_status != "active" {
                return Err(error::DecapodError::ValidationError(format!(
                    "Session '{session_id_s}' is '{sess_status}', not 'active'"
                )));
            }

            let all_lineage: Vec<AdoptedDecisionRecord> =
                read_adopted_decisions_readonly(conn, Some(&account.scope))
                    .into_iter()
                    .filter(|r| {
                        r.account.repo_id == account.repo_id
                            && r.account.decision_id == account.decision_id
                    })
                    .collect();

            // 1. Idempotency / duplicate delivery check -> strictly ONE adoption.
            if let Some(ref idem) = effective_idem {
                for existing in &all_lineage {
                    if existing
                        .account
                        .governance_meta
                        .as_ref()
                        .and_then(|m| m.idempotency_key.as_deref())
                        == Some(idem.as_str())
                    {
                        let existing_fp =
                            canonical_governed_adoption_fingerprint(&existing.account);
                        if existing_fp == req_fp {
                            return Ok((existing.clone(), None));
                        }
                        return Err(error::DecapodError::ValidationError(format!(
                            "DECISION_IDEMPOTENCY_CONFLICT: idempotency_key '{idem}' already adopted a different payload"
                        )));
                    }
                }
            }

            // 2. Reject replayed proposal that was explicitly rejected.
            if let Some(ref prop) = proposal_opt {
                let rejected_exists: bool = conn
                    .query_row(
                        "SELECT 1 FROM events WHERE stream = 'federation' AND event_type = 'decision.proposal.rejected' AND payload LIKE ?1 LIMIT 1",
                        params![format!("%\"proposal_id\":\"{}\"%", prop.proposal_id)],
                        |_| Ok(true),
                    )
                    .unwrap_or(false);
                if rejected_exists {
                    return Err(error::DecapodError::ValidationError(format!(
                        "DECISION_PROPOSAL_REJECTED: proposal '{}' was rejected and cannot govern or be accepted",
                        prop.proposal_id
                    )));
                }
            }

            // 3. Reject replayed decision_version OR replayed record_id anywhere in lineage!
            if let Some(ref req_id) = requested_rec_id
                && all_lineage.iter().any(|r| r.record_id == *req_id)
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "DECISION_IDENTITY_REPLAY_DENIED: record_id '{req_id}' already exists in lineage; a reversal must create a distinct decision record"
                )));
            }
            if all_lineage
                .iter()
                .any(|r| r.account.decision_version == account.decision_version)
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "DECISION_IDENTITY_REPLAY_DENIED: decision_version '{}' already exists in ({}, {}, {}); a reversal back to prior wording must use a new distinct version",
                    account.decision_version, account.repo_id, account.decision_id, account.scope
                )));
            }

            // 4. Determine owner-reserved authority from lineage / predecessor and check expected predecessor CAS.
            let mut prev_fed_id: Option<String> = None;
            let mut inherited_owner: Option<String> = None;
            if let Some(ref prev_id) = expected_prev_id {
                let prev = all_lineage
                    .iter()
                    .find(|r| r.record_id == *prev_id)
                    .ok_or_else(|| {
                        error::DecapodError::ValidationError(format!(
                            "DECISION_PREDECESSOR_NOT_FOUND: expected predecessor '{prev_id}' not found in ({}, {}, {})",
                            account.repo_id, account.decision_id, account.scope
                        ))
                    })?;

                // Expected predecessor CAS: refuse stale attempts when predecessor already has a successor!
                if !prev.superseded_by_children.is_empty() {
                    return Err(error::DecapodError::ValidationError(format!(
                        "DECISION_STALE_PREDECESSOR: predecessor '{}' ({}) has already been superseded by {:?}; reconcile before retrying",
                        prev.record_id, prev.account.decision_version, prev.superseded_by_children
                    )));
                }

                // Walk backward to collect any owner_reserved_principal bound to this lineage.
                inherited_owner = prev
                    .account
                    .governance_meta
                    .as_ref()
                    .and_then(|m| m.owner_reserved_principal.clone());
                if inherited_owner.is_none() {
                    for anc in all_lineage.iter().rev() {
                        if let Some(o) = anc
                            .account
                            .governance_meta
                            .as_ref()
                            .and_then(|m| m.owner_reserved_principal.clone())
                        {
                            inherited_owner = Some(o);
                            break;
                        }
                    }
                }
                prev_fed_id = conn
                    .query_row(
                        "SELECT federation_node_id FROM decisions WHERE id = ?1",
                        params![prev_id],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .ok()
                    .flatten();
            } else if !all_lineage.is_empty() {
                return Err(error::DecapodError::ValidationError(format!(
                    "DECISION_PREDECESSOR_REQUIRED: lineage ({}, {}, {}) already has {} adoption(s); specify expected_predecessor_record_id",
                    account.repo_id,
                    account.decision_id,
                    account.scope,
                    all_lineage.len()
                )));
            }

            if let Some(ref owner) = inherited_owner {
                let auth_principal = consent_opt
                    .as_ref()
                    .map(|c| c.authorizing_principal.as_str())
                    .or_else(|| {
                        account
                            .governance_meta
                            .as_ref()
                            .and_then(|m| m.authorizing_principal.as_deref())
                    })
                    .unwrap_or("");
                let actor_is_owner = actor_s == *owner;
                let has_owner_consent = consent_opt
                    .as_ref()
                    .is_some_and(|c| c.authorizing_principal == *owner);
                if auth_principal != owner || (!actor_is_owner && !has_owner_consent) {
                    return Err(error::DecapodError::ValidationError(format!(
                        "DECISION_OWNER_AUTHORITY_REQUIRED: rule '{}' in scope '{}' is owner-reserved to '{}'; principal '{}' (authorizing='{}') cannot self-accept or replace it",
                        account.decision_id, account.scope, owner, actor_s, auth_principal
                    )));
                }
                // Carry owner_reserved_principal forward across every accepted revision in lineage.
                let meta = account
                    .governance_meta
                    .get_or_insert_with(AdoptedDecisionGovernanceMeta::default);
                if meta.owner_reserved_principal.is_none() {
                    meta.owner_reserved_principal = Some(owner.clone());
                }
            }

            let now = now_ts();
            {
                let meta = account
                    .governance_meta
                    .get_or_insert_with(AdoptedDecisionGovernanceMeta::default);
                if meta.recorded_at.is_none() {
                    meta.recorded_at = Some(now.clone());
                }
                if let Some(ref prop) = proposal_opt {
                    meta.proposal_id = Some(prop.proposal_id.clone());
                    meta.proposal_digest = Some(compute_decision_proposal_digest(prop));
                    if meta.proposer_principal.is_none() {
                        meta.proposer_principal = Some(prop.proposer_principal.clone());
                    }
                }
                if let Some(ref consent) = consent_opt {
                    meta.authorizing_principal = Some(consent.authorizing_principal.clone());
                    meta.authority_basis = Some(consent.authority_basis.clone());
                }
            }
            account.supersedes_decision_id = expected_prev_id.clone();

            let final_encoded = validate_adopted_decision_account(&account)?;
            let record_id = requested_rec_id
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("DD_{}", crate::core::ulid::new_ulid()));
            let question_text = format!(
                "Adopt repository decision '{}' in scope '{}'",
                account.decision_id, account.scope
            );

            conn.execute(
                "INSERT INTO decisions(id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label, rationale, federation_node_id, created_at, actor)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10)",
                params![
                    record_id,
                    session_id_s,
                    account.decision_id,
                    tree_id,
                    question_text,
                    account.decision_version,
                    account.criterion_summary,
                    final_encoded,
                    now,
                    actor_s,
                ],
            )?;
            conn.execute(
                "UPDATE sessions SET updated_at = ?1 WHERE id = ?2",
                params![now, session_id_s],
            )?;
            crate::core::events::ensure_tables(conn)?;
            crate::core::events::append_on_conn(
                conn,
                crate::core::events::FEDERATION,
                &serde_json::json!({
                    "event_id": format!("ev_ad_{}", crate::core::ulid::new_ulid()),
                    "event_type": match account.status {
                        AdoptedDecisionStatus::Retired => "decision.adopted.retired",
                        _ if expected_prev_id.is_some() => "decision.adopted.superseded",
                        _ => "decision.adopted",
                    },
                    "node_id": record_id,
                    "decision_record_id": record_id,
                    "repo_id": account.repo_id,
                    "decision_id": account.decision_id,
                    "decision_version": account.decision_version,
                    "decision_digest": account.decision_digest,
                    "scope": account.scope,
                    "status": account.status,
                    "effective_at": account.effective_at,
                    "supersedes_decision_id": expected_prev_id,
                    "session_id": session_id_s,
                    "issuer_principal": account.issuer_principal,
                    "authority_domain": account.authority_domain,
                    "governance_revision": account.governance_revision,
                    "ts": now,
                    "actor": actor_s,
                }),
            )?;

            Ok((
                AdoptedDecisionRecord {
                    record_id,
                    session_id: session_id_s,
                    question_id: account.decision_id.clone(),
                    chosen_value: account.decision_version.clone(),
                    actor: actor_s,
                    created_at: now,
                    superseded_by_record_id: None,
                    superseded_by_version: None,
                    superseded_by_children: Vec::new(),
                    effective_status: account.status,
                    account,
                },
                prev_fed_id,
            ))
        },
    )?;
    let _ = prev_fed_link;
    Ok(inserted)
}

/// Record a partitioned / concurrent competing branch pointing at an existing predecessor
/// so readers MUST preserve the unresolved conflict without choosing by clock, arrival, or text (#2494).
pub fn record_competing_decision_branch(
    store: &Store,
    session_id: &str,
    actor: &str,
    account: &AdoptedDecisionAccount,
) -> Result<AdoptedDecisionRecord, error::DecapodError> {
    record_adopted_decision(store, session_id, actor, account)
}

/// Archive/compact a historical decision's optional payload bytes (`advisory_source = None`,
/// `archived_payload_removed = true`) while preserving its permitted rationale chain
/// (`record_id`, `decision_version`, `supersedes_decision_id`, `reason`, `proposer_principal`,
/// `authorizing_principal`, `authority_basis`, `effective_at`, `recorded_at`, `permitted_evidence_refs`).
/// Audits MUST report `ArchivedPayloadRemoved` and NEVER recreate removed payload bytes (#2494).
pub fn archive_decision_payload_preserving_lineage(
    store: &Store,
    actor: &str,
    record_id: &str,
) -> Result<AdoptedDecisionRecord, error::DecapodError> {
    let db_path = decide_db_path(&store.root);
    let broker = DbBroker::new(&store.root);
    let rec_id = record_id.to_string();
    let actor_s = actor.to_string();
    broker.with_conn(
        &db_path,
        actor,
        None,
        "decide.adopted.archive_payload",
        move |conn| {
            let d = conn
                .query_row(
                    "SELECT id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label,
                            COALESCE(rationale, ''), COALESCE(user_note, ''), federation_node_id, created_at, actor
                     FROM decisions WHERE id = ?1",
                    params![rec_id],
                    |row| {
                        Ok(Decision {
                            id: row.get(0)?,
                            session_id: row.get(1)?,
                            question_id: row.get(2)?,
                            tree_id: row.get(3)?,
                            question_text: row.get(4)?,
                            chosen_value: row.get(5)?,
                            chosen_label: row.get(6)?,
                            rationale: row.get(7)?,
                            user_note: row.get(8)?,
                            federation_node_id: row.get(9)?,
                            created_at: row.get(10)?,
                            actor: row.get(11)?,
                        })
                    },
                )
                .map_err(|_| {
                    error::DecapodError::NotFound(format!("Decision '{rec_id}' not found"))
                })?;
            let mut acc = parse_adopted_decision(&d).ok_or_else(|| {
                error::DecapodError::ValidationError(format!(
                    "Decision '{rec_id}' is not an adopted repository decision"
                ))
            })?;
            // Remove optional payload bytes while keeping permitted rationale & lineage intact.
            acc.advisory_source = None;
            let meta = acc
                .governance_meta
                .get_or_insert_with(AdoptedDecisionGovernanceMeta::default);
            meta.archived_payload_removed = true;
            let encoded = validate_adopted_decision_account(&acc)?;
            conn.execute(
                "UPDATE decisions SET rationale = ?1 WHERE id = ?2",
                params![encoded, rec_id],
            )?;
            crate::core::events::ensure_tables(conn)?;
            crate::core::events::append_on_conn(
                conn,
                crate::core::events::FEDERATION,
                &serde_json::json!({
                    "event_id": format!("ev_arch_{}", crate::core::ulid::new_ulid()),
                    "event_type": "decision.adopted.payload_archived",
                    "decision_record_id": rec_id,
                    "decision_id": acc.decision_id,
                    "decision_version": acc.decision_version,
                    "scope": acc.scope,
                    "archived_payload_removed": true,
                    "ts": now_ts(),
                    "actor": actor_s,
                }),
            )?;
            let all = read_adopted_decisions_readonly(conn, Some(&acc.scope));
            all.into_iter()
                .find(|r| r.record_id == rec_id)
                .ok_or_else(|| error::DecapodError::NotFound(format!("Decision '{rec_id}' not found")))
        },
    )
}

fn decision_record_to_lineage_step(rec: &AdoptedDecisionRecord) -> DecisionLineageStep {
    let meta = rec.account.governance_meta.as_ref();
    let payload_availability = if meta.is_some_and(|m| m.archived_payload_removed) {
        DecisionPayloadAvailability::ArchivedPayloadRemoved
    } else {
        DecisionPayloadAvailability::Available
    };
    DecisionLineageStep {
        record_id: rec.record_id.clone(),
        decision_id: rec.account.decision_id.clone(),
        decision_version: rec.account.decision_version.clone(),
        decision_digest: rec.account.decision_digest.clone(),
        scope: rec.account.scope.clone(),
        status: rec.effective_status,
        criterion_summary: rec.account.criterion_summary.clone(),
        supersedes_decision_id: rec.account.supersedes_decision_id.clone(),
        supersedes_version: rec.account.supersedes_version.clone(),
        reason: meta.and_then(|m| m.reason.clone()),
        proposer_principal: meta
            .and_then(|m| m.proposer_principal.clone())
            .or_else(|| Some(rec.actor.clone())),
        authorizing_principal: meta
            .and_then(|m| m.authorizing_principal.clone())
            .or_else(|| Some(rec.account.issuer_principal.clone())),
        authority_basis: meta
            .and_then(|m| m.authority_basis.clone())
            .or_else(|| Some(rec.account.authority_domain.clone())),
        effective_at: rec.account.effective_at.clone(),
        recorded_at: meta
            .and_then(|m| m.recorded_at.clone())
            .or_else(|| Some(rec.created_at.clone())),
        permitted_evidence_refs: meta
            .map(|m| m.permitted_evidence_refs.clone())
            .unwrap_or_default(),
        payload_availability,
        advisory_source: if payload_availability == DecisionPayloadAvailability::Available {
            rec.account.advisory_source.clone()
        } else {
            None
        },
    }
}

/// Strictly read-only answer to **(a) "what governs now?"** at `as_of_ts` (#2494, #2725).
///
/// Guarantees:
/// - Never emits a former rule, draft proposal, or future-effective adoption as `current_rule`.
/// - Future-effective adoptions (`effective_at > as_of_ts`) stay in `pending_future_adoptions`.
/// - Retirement with no replacement (`AdoptedDecisionStatus::Retired`) returns `RetiredNoActiveRule`
///   with `current_rule = None` once `as_of_ts >= effective_at`.
/// - Unresolved competing heads return `ConflictUnresolved` with `current_rule = None` (never
///   choosing by clock, arrival order, or text).
/// - Stale/unreconciled snapshots (`observed_max_event_seq < expected_min_event_seq`) or broken
///   predecessor links return `Unavailable` (`current_rule = None`).
pub fn resolve_governing_decision_readonly(
    conn: &crate::core::db::Connection,
    repo_id: &str,
    decision_id: &str,
    scope: &str,
    as_of_ts: &str,
    expected_min_event_seq: Option<u64>,
) -> GoverningDecisionResolution {
    let observed_max_event_seq = conn
        .query_row("SELECT MAX(seq) FROM events", [], |r| {
            r.get::<_, Option<u64>>(0)
        })
        .ok()
        .flatten();

    if let Some(min_seq) = expected_min_event_seq
        && observed_max_event_seq.unwrap_or(0) < min_seq
    {
        return GoverningDecisionResolution {
            repo_id: repo_id.to_string(),
            decision_id: decision_id.to_string(),
            scope: scope.to_string(),
            as_of_ts: as_of_ts.to_string(),
            status: GoverningDecisionStatus::Unavailable,
            reason_code: "DECISION_CURRENT_APPLICABILITY_UNAVAILABLE_STALE_SNAPSHOT".to_string(),
            current_rule: None,
            pending_future_adoptions: Vec::new(),
            competing_heads: Vec::new(),
            former_rules_emitted_as_current: false,
            observed_max_event_seq,
        };
    }

    let lineage: Vec<AdoptedDecisionRecord> = read_adopted_decisions_readonly(conn, Some(scope))
        .into_iter()
        .filter(|r| r.account.repo_id == repo_id && r.account.decision_id == decision_id)
        .collect();

    if lineage.is_empty() {
        return GoverningDecisionResolution {
            repo_id: repo_id.to_string(),
            decision_id: decision_id.to_string(),
            scope: scope.to_string(),
            as_of_ts: as_of_ts.to_string(),
            status: GoverningDecisionStatus::Unavailable,
            reason_code: "DECISION_LINEAGE_NOT_FOUND".to_string(),
            current_rule: None,
            pending_future_adoptions: Vec::new(),
            competing_heads: Vec::new(),
            former_rules_emitted_as_current: false,
            observed_max_event_seq,
        };
    }

    let all_ids: std::collections::BTreeSet<&str> =
        lineage.iter().map(|r| r.record_id.as_str()).collect();
    // Broken lineage check: if any decision references a missing predecessor, applicability is unavailable.
    for rec in &lineage {
        if let Some(ref prev_id) = rec.account.supersedes_decision_id
            && !all_ids.contains(prev_id.as_str())
        {
            return GoverningDecisionResolution {
                repo_id: repo_id.to_string(),
                decision_id: decision_id.to_string(),
                scope: scope.to_string(),
                as_of_ts: as_of_ts.to_string(),
                status: GoverningDecisionStatus::Unavailable,
                reason_code: "DECISION_LINEAGE_BROKEN_PREDECESSOR".to_string(),
                current_rule: None,
                pending_future_adoptions: Vec::new(),
                competing_heads: Vec::new(),
                former_rules_emitted_as_current: false,
                observed_max_event_seq,
            };
        }
    }

    let mut effective_records: Vec<AdoptedDecisionRecord> = Vec::new();
    let mut pending_future: Vec<AdoptedDecisionRecord> = Vec::new();
    for rec in lineage {
        if rec.account.effective_at.as_str() <= as_of_ts {
            effective_records.push(rec);
        } else {
            pending_future.push(rec);
        }
    }

    if effective_records.is_empty() {
        return GoverningDecisionResolution {
            repo_id: repo_id.to_string(),
            decision_id: decision_id.to_string(),
            scope: scope.to_string(),
            as_of_ts: as_of_ts.to_string(),
            status: GoverningDecisionStatus::Unavailable,
            reason_code: "DECISION_NOT_YET_EFFECTIVE".to_string(),
            current_rule: None,
            pending_future_adoptions: pending_future,
            competing_heads: Vec::new(),
            former_rules_emitted_as_current: false,
            observed_max_event_seq,
        };
    }

    // Only effective records can supersede another effective record as of `as_of_ts`.
    let superseded_effective: std::collections::BTreeSet<String> = effective_records
        .iter()
        .filter_map(|r| r.account.supersedes_decision_id.clone())
        .collect();
    let effective_heads: Vec<AdoptedDecisionRecord> = effective_records
        .into_iter()
        .filter(|r| !superseded_effective.contains(&r.record_id))
        .collect();

    if effective_heads.len() > 1 {
        let competing = effective_heads
            .iter()
            .map(|r| CompetingBranchSummary {
                record_id: r.record_id.clone(),
                decision_version: r.account.decision_version.clone(),
                criterion_summary: r.account.criterion_summary.clone(),
                supersedes_decision_id: r.account.supersedes_decision_id.clone(),
                effective_at: r.account.effective_at.clone(),
                recorded_at: r
                    .account
                    .governance_meta
                    .as_ref()
                    .and_then(|m| m.recorded_at.clone())
                    .or_else(|| Some(r.created_at.clone())),
            })
            .collect();
        return GoverningDecisionResolution {
            repo_id: repo_id.to_string(),
            decision_id: decision_id.to_string(),
            scope: scope.to_string(),
            as_of_ts: as_of_ts.to_string(),
            status: GoverningDecisionStatus::ConflictUnresolved,
            reason_code: "DECISION_CONFLICT_UNRESOLVED_COMPETING_BRANCHES".to_string(),
            current_rule: None,
            pending_future_adoptions: pending_future,
            competing_heads: competing,
            former_rules_emitted_as_current: false,
            observed_max_event_seq,
        };
    }

    let head = effective_heads.into_iter().next().unwrap();
    if head.account.status == AdoptedDecisionStatus::Retired
        || head.account.status == AdoptedDecisionStatus::Revoked
    {
        return GoverningDecisionResolution {
            repo_id: repo_id.to_string(),
            decision_id: decision_id.to_string(),
            scope: scope.to_string(),
            as_of_ts: as_of_ts.to_string(),
            status: GoverningDecisionStatus::RetiredNoActiveRule,
            reason_code: if head.account.status == AdoptedDecisionStatus::Retired {
                "DECISION_RETIRED_NO_REPLACEMENT".to_string()
            } else {
                "DECISION_REVOKED_NO_REPLACEMENT".to_string()
            },
            current_rule: None,
            pending_future_adoptions: pending_future,
            competing_heads: Vec::new(),
            former_rules_emitted_as_current: false,
            observed_max_event_seq,
        };
    }

    let mut current = head;
    // Reflect current in-force status at `as_of_ts` (even if a future-dated decision exists in DB).
    current.effective_status = current.account.status;
    GoverningDecisionResolution {
        repo_id: repo_id.to_string(),
        decision_id: decision_id.to_string(),
        scope: scope.to_string(),
        as_of_ts: as_of_ts.to_string(),
        status: GoverningDecisionStatus::Governing,
        reason_code: "DECISION_GOVERNING_RESOLVED".to_string(),
        current_rule: Some(current),
        pending_future_adoptions: pending_future,
        competing_heads: Vec::new(),
        former_rules_emitted_as_current: false,
        observed_max_event_seq,
    }
}

/// Strictly read-only answer to **(b) "why was the earlier choice made?"** in EITHER direction
/// (#2494, #2725, #2737):
/// - Pass `start_record_or_version` as today's rule (e.g. `"D3"` or `d3.record_id`) to walk backward
///   through exact predecessors (`D3 -> D2 -> D1`) with rationale, authority, and archival state.
/// - Pass `start_record_or_version` as earlier work's rule (e.g. `"D1"` or `d1.record_id`) to
///   receive `used_version` (`D1`) strictly separate from `currently_applicable_successor` (`D3` or `None`).
pub fn explain_decision_lineage_readonly(
    conn: &crate::core::db::Connection,
    repo_id: &str,
    decision_id: &str,
    scope: &str,
    start_record_or_version: &str,
    as_of_ts: &str,
    expected_min_event_seq: Option<u64>,
) -> DecisionLineageExplanation {
    let governing = resolve_governing_decision_readonly(
        conn,
        repo_id,
        decision_id,
        scope,
        as_of_ts,
        expected_min_event_seq,
    );
    let lineage: Vec<AdoptedDecisionRecord> = read_adopted_decisions_readonly(conn, Some(scope))
        .into_iter()
        .filter(|r| r.account.repo_id == repo_id && r.account.decision_id == decision_id)
        .collect();
    let by_id: std::collections::BTreeMap<String, AdoptedDecisionRecord> = lineage
        .iter()
        .map(|r| (r.record_id.clone(), r.clone()))
        .collect();

    let start_rec = lineage
        .iter()
        .find(|r| {
            r.record_id == start_record_or_version
                || r.account.decision_version == start_record_or_version
        })
        .cloned();

    let mut chain = Vec::new();
    let mut visited = std::collections::BTreeSet::new();
    let mut cursor = start_rec.clone();
    while let Some(rec) = cursor {
        if !visited.insert(rec.record_id.clone()) {
            break;
        }
        chain.push(decision_record_to_lineage_step(&rec));
        cursor = rec
            .account
            .supersedes_decision_id
            .as_deref()
            .and_then(|pid| by_id.get(pid).cloned());
    }

    let used_version = start_rec.as_ref().map(decision_record_to_lineage_step);
    let currently_applicable_successor = governing
        .current_rule
        .as_ref()
        .map(decision_record_to_lineage_step);

    DecisionLineageExplanation {
        repo_id: repo_id.to_string(),
        decision_id: decision_id.to_string(),
        scope: scope.to_string(),
        as_of_ts: as_of_ts.to_string(),
        start_selector: start_record_or_version.to_string(),
        governing_status: governing.status,
        used_version,
        currently_applicable_successor,
        rationale_chain: chain,
        payload_recreated_for_audit: false,
    }
}

/// Persist an adopted decision record to `SidecarStateRepo` Plane 2 `ControlPlane`
/// (`adopted_decisions` stream) for local sidecar repositories operating without legacy SQLite (#2737).
pub fn record_adopted_decision_sidecar(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
    session_id: &str,
    actor: &str,
    account: &AdoptedDecisionAccount,
) -> Result<AdoptedDecisionRecord, error::DecapodError> {
    use crate::core::state_backend::{AuditDatasetLog, GovernanceAuditRecord};
    let _ = validate_adopted_decision_account(account)?;
    let record_id = format!("DD_{}", crate::core::ulid::new_ulid());
    let now = now_ts();
    let rec = AdoptedDecisionRecord {
        record_id: record_id.clone(),
        session_id: session_id.to_string(),
        question_id: account.decision_id.clone(),
        chosen_value: account.decision_version.clone(),
        actor: actor.to_string(),
        created_at: now,
        superseded_by_record_id: None,
        superseded_by_version: None,
        superseded_by_children: Vec::new(),
        effective_status: account.status,
        account: account.clone(),
    };
    let payload_json = serde_json::to_string(&rec).map_err(|e| {
        error::DecapodError::ValidationError(format!("serialize sidecar adopted decision: {e}"))
    })?;
    let audit = GovernanceAuditRecord {
        stream: "adopted_decisions".to_string(),
        event_id: format!("ev_sad_{}", crate::core::ulid::new_ulid()),
        actor: actor.to_string(),
        op: "decision.adopted".to_string(),
        subject_id: Some(record_id),
        recorded_at_secs: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        payload_json,
        metadata: std::collections::BTreeMap::new(),
    };
    let _ = sidecar.append_control_record(&audit)?;
    Ok(rec)
}

/// Strictly read-only read of adopted decision records from `SidecarStateRepo` Plane 2
/// (`adopted_decisions` stream) with zero SQLite fallback (#2737).
pub fn read_adopted_decisions_sidecar(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
    scope_filter: Option<&str>,
) -> Result<Vec<AdoptedDecisionRecord>, error::DecapodError> {
    use crate::core::state_backend::AuditDatasetLog;
    let raw = sidecar.list_control_records("adopted_decisions", 512)?;
    let mut parsed: Vec<AdoptedDecisionRecord> = Vec::new();
    let mut children_by_prev: std::collections::BTreeMap<String, Vec<(String, String)>> =
        std::collections::BTreeMap::new();
    for entry in raw {
        if let Ok(rec) = serde_json::from_str::<AdoptedDecisionRecord>(&entry.payload_json) {
            if let Some(ref prev_id) = rec.account.supersedes_decision_id {
                children_by_prev
                    .entry(prev_id.clone())
                    .or_default()
                    .push((rec.record_id.clone(), rec.account.decision_version.clone()));
            }
            parsed.push(rec);
        }
    }
    Ok(parsed
        .into_iter()
        .filter(|r| scope_filter.is_none_or(|s| r.account.scope == s))
        .map(|mut r| {
            let children = children_by_prev
                .get(&r.record_id)
                .cloned()
                .unwrap_or_default();
            let single_sup = (children.len() == 1).then(|| children[0].clone());
            r.superseded_by_record_id = single_sup.as_ref().map(|(id, _)| id.clone());
            r.superseded_by_version = single_sup.map(|(_, ver)| ver);
            r.superseded_by_children = children.into_iter().map(|(id, _)| id).collect();
            if !r.superseded_by_children.is_empty() {
                r.effective_status = AdoptedDecisionStatus::Superseded;
            }
            r
        })
        .collect())
}

/// Persist an independent check observation to `SidecarStateRepo` Plane 2 (`decision_checks` stream)
/// for local sidecar repositories without legacy SQLite (#2737).
pub fn record_decision_check_observation_sidecar(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
    observation: &DecisionCheckObservationEvent,
    actor: &str,
) -> Result<String, error::DecapodError> {
    use crate::core::state_backend::{AuditDatasetLog, GovernanceAuditRecord};
    let event_id = format!("ev_sdco_{}", crate::core::ulid::new_ulid());
    let payload_json = serde_json::to_string(observation).map_err(|e| {
        error::DecapodError::ValidationError(format!("serialize sidecar check observation: {e}"))
    })?;
    let audit = GovernanceAuditRecord {
        stream: "decision_checks".to_string(),
        event_id: event_id.clone(),
        actor: actor.to_string(),
        op: "decision.check.observed".to_string(),
        subject_id: Some(observation.decision_record_id.clone()),
        recorded_at_secs: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        payload_json,
        metadata: std::collections::BTreeMap::new(),
    };
    let _ = sidecar.append_control_record(&audit)?;
    Ok(event_id)
}

/// Strictly read-only read of check observations from `SidecarStateRepo` Plane 2 (`decision_checks`).
pub fn read_decision_check_observations_sidecar(
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
) -> Result<Vec<(String, DecisionCheckObservationEvent)>, error::DecapodError> {
    use crate::core::state_backend::AuditDatasetLog;
    let raw = sidecar.list_control_records("decision_checks", 2048)?;
    let mut out = Vec::new();
    for entry in raw {
        if let Ok(obs) = serde_json::from_str::<DecisionCheckObservationEvent>(&entry.payload_json)
        {
            out.push((entry.event_id, obs));
        }
    }
    Ok(out)
}

/// Close the institutional feedback loop by binding a recorded lesson to a
/// governed regression task via the canonical append-only `events` table (#2447).
pub fn link_lesson_to_regression_task(
    store: &Store,
    lesson_id: &str,
    lesson_summary: &str,
    regression_task_id: &str,
    actor: &str,
) -> Result<LessonRegressionBinding, error::DecapodError> {
    if lesson_id.trim().is_empty()
        || lesson_summary.trim().is_empty()
        || regression_task_id.trim().is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "LESSON_REGRESSION_BINDING_INVALID: lesson_id, lesson_summary, and regression_task_id must be non-empty".into(),
        ));
    }
    let db_path = decide_db_path(&store.root);
    let broker = DbBroker::new(&store.root);
    let created_at = crate::core::time::now_epoch_z();
    let binding = LessonRegressionBinding {
        lesson_id: lesson_id.trim().to_string(),
        lesson_summary: lesson_summary.trim().to_string(),
        regression_task_id: regression_task_id.trim().to_string(),
        status: "linked".to_string(),
        actor: actor.to_string(),
        created_at: created_at.clone(),
    };
    let binding_for_db = binding.clone();
    broker.with_conn(
        &db_path,
        actor,
        None,
        "decide.lesson_regression_link",
        move |conn| {
            crate::core::events::ensure_tables(conn)?;
            crate::core::events::append_on_conn(
                conn,
                crate::core::events::FEDERATION,
                &serde_json::json!({
                    "event_id": format!("ev_lr_{}", crate::core::ulid::new_ulid()),
                    "event_type": "lesson.regression_task.linked",
                    "node_id": binding_for_db.lesson_id,
                    "lesson_id": binding_for_db.lesson_id,
                    "lesson_summary": binding_for_db.lesson_summary,
                    "regression_task_id": binding_for_db.regression_task_id,
                    "status": binding_for_db.status,
                    "ts": binding_for_db.created_at,
                    "actor": binding_for_db.actor,
                }),
            )?;
            Ok(())
        },
    )?;
    Ok(binding)
}

/// Strictly read-only reconstruction of material decisions and rejected ADR
/// alternatives from an open `PRAGMA query_only = ON` SQLite snapshot (#2447).
pub fn read_material_decisions_readonly(
    conn: &crate::core::db::Connection,
    session_id: Option<&str>,
) -> Vec<MaterialDecisionRecord> {
    let has_table = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'decisions' LIMIT 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
        .is_some();
    if !has_table {
        return Vec::new();
    }
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, session_id, question_id, tree_id, question_text, chosen_value, chosen_label,
                COALESCE(rationale, ''), COALESCE(user_note, ''), federation_node_id, created_at, actor
         FROM decisions ORDER BY created_at ASC, id ASC LIMIT 512",
    ) else {
        return Vec::new();
    };
    let rows: Vec<Decision> = stmt
        .query_map([], |row| {
            Ok(Decision {
                id: row.get(0)?,
                session_id: row.get(1)?,
                question_id: row.get(2)?,
                tree_id: row.get(3)?,
                question_text: row.get(4)?,
                chosen_value: row.get(5)?,
                chosen_label: row.get(6)?,
                rationale: row.get(7)?,
                user_note: row.get(8)?,
                federation_node_id: row.get(9)?,
                created_at: row.get(10)?,
                actor: row.get(11)?,
            })
        })
        .map(|it| it.flatten().collect())
        .unwrap_or_default();

    let mut superseded_by = std::collections::BTreeMap::<String, String>::new();
    let mut parsed = Vec::new();
    for d in rows {
        if let Some(acc) = parse_material_decision(&d) {
            if let Some(prev) = &acc.supersedes_decision_id {
                superseded_by.insert(prev.clone(), d.id.clone());
            }
            parsed.push((d, acc));
        }
    }
    parsed
        .into_iter()
        .filter(|(d, _)| session_id.is_none_or(|sid| d.session_id == sid))
        .map(|(d, acc)| {
            let sup = superseded_by.get(&d.id).cloned();
            let eff = if sup.is_some() {
                MaterialDecisionDisposition::Superseded
            } else {
                acc.disposition
            };
            MaterialDecisionRecord {
                decision_id: d.id,
                session_id: d.session_id,
                question_id: d.question_id,
                chosen_value: d.chosen_value,
                actor: d.actor,
                created_at: d.created_at,
                superseded_by: sup,
                effective_disposition: eff,
                account: acc,
            }
        })
        .collect()
}

/// Strictly read-only reader for `lesson -> regression_task` loop-closure bindings (#2447).
pub fn read_lesson_regression_bindings_readonly(
    conn: &crate::core::db::Connection,
) -> Vec<LessonRegressionBinding> {
    let has_table = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'events' LIMIT 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
        .is_some();
    if !has_table {
        return Vec::new();
    }
    let Ok(mut stmt) = conn.prepare(
        "SELECT payload, ts, actor FROM events WHERE event_type = 'lesson.regression_task.linked' ORDER BY seq ASC LIMIT 128",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (payload_str, ts, actor) in rows.flatten() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload_str) {
            let lesson_id = v
                .get("lesson_id")
                .or_else(|| v.pointer("/payload/lesson_id"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let lesson_summary = v
                .get("lesson_summary")
                .or_else(|| v.pointer("/payload/lesson_summary"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let regression_task_id = v
                .get("regression_task_id")
                .or_else(|| v.pointer("/payload/regression_task_id"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let status = v
                .get("status")
                .or_else(|| v.pointer("/payload/status"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("linked")
                .to_string();
            if !lesson_id.is_empty() && !regression_task_id.is_empty() {
                out.push(LessonRegressionBinding {
                    lesson_id,
                    lesson_summary,
                    regression_task_id,
                    status,
                    actor,
                    created_at: ts,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod material_decision_tests {
    use super::*;
    use crate::core::store::StoreKind;

    #[test]
    fn material_decision_2053_lineage_provenance_reversibility_and_handoff() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store {
            kind: StoreKind::Repo,
            root: tmp.path().to_path_buf(),
        };
        initialize_decide_db(&store.root).unwrap();
        federation::initialize_federation_db(&store.root).unwrap();

        let session = start_session(
            &store,
            "web-app",
            "Select runtime for bounded handoff",
            "Material delegated decision test (#2053)",
            "decapod",
        )
        .unwrap();

        // 1. Out-of-scope or irreversible bounded alternative fails closed.
        let bad_scope = MaterialDecisionAccount {
            schema_version: MATERIAL_DECISION_SCHEMA_VERSION.to_string(),
            concise_rationale: "Switch to unrequested backend".to_string(),
            alternatives_considered: vec!["Keep existing runtime".to_string()],
            rejected_alternatives: vec![],
            provenance_class: DecisionProvenanceClass::Inferred,
            falsifier_or_evidence: "tests/runtime_check.rs".to_string(),
            disposition: MaterialDecisionDisposition::BoundedReversibleAlternative,
            within_accepted_scope: false,
            reversible_within_accepted_scope: false,
            supersedes_decision_id: None,
            assumptions: vec![],
            predicted_followups: vec![],
            followups_are_proposals_only: true,
        };
        assert!(
            record_material_decision(
                &store,
                &session.id,
                "runtime",
                "wasm",
                "agent-handoff-1",
                &bad_scope
            )
            .is_err()
        );

        // 2. Auto-authorized followups and unknown+verified provenance contradiction fail closed.
        let mut bad_followup = bad_scope.clone();
        bad_followup.within_accepted_scope = true;
        bad_followup.reversible_within_accepted_scope = true;
        bad_followup.followups_are_proposals_only = false;
        assert!(
            record_material_decision(
                &store,
                &session.id,
                "runtime",
                "wasm",
                "agent-handoff-1",
                &bad_followup
            )
            .is_err()
        );

        let bad_assumption = MaterialDecisionAccount {
            schema_version: MATERIAL_DECISION_SCHEMA_VERSION.to_string(),
            concise_rationale: "Try TS first".to_string(),
            alternatives_considered: vec!["wasm".to_string()],
            rejected_alternatives: vec![],
            provenance_class: DecisionProvenanceClass::Observed,
            falsifier_or_evidence: "bench".to_string(),
            disposition: MaterialDecisionDisposition::Accepted,
            within_accepted_scope: true,
            reversible_within_accepted_scope: true,
            supersedes_decision_id: None,
            assumptions: vec![DecisionAssumption {
                statement: "Latency under 10ms".to_string(),
                provenance_class: DecisionProvenanceClass::Unknown,
                verified: true,
                falsifier: "benchmark > 10ms".to_string(),
            }],
            predicted_followups: vec![],
            followups_are_proposals_only: true,
        };
        assert!(
            record_material_decision(
                &store,
                &session.id,
                "runtime",
                "typescript",
                "agent-handoff-1",
                &bad_assumption
            )
            .is_err()
        );

        // 3. Agent 1 records an initial bounded reversible alternative with unresolved assumption.
        let initial = MaterialDecisionAccount {
            schema_version: MATERIAL_DECISION_SCHEMA_VERSION.to_string(),
            concise_rationale:
                "Start with TypeScript shell while WASM SIMD compatibility is unverified"
                    .to_string(),
            alternatives_considered: vec!["Pure WASM".to_string(), "Hybrid TS+WASM".to_string()],
            rejected_alternatives: vec![],
            provenance_class: DecisionProvenanceClass::Inferred,
            falsifier_or_evidence: "Re-evaluate if client compute loop exceeds 50ms p95"
                .to_string(),
            disposition: MaterialDecisionDisposition::BoundedReversibleAlternative,
            within_accepted_scope: true,
            reversible_within_accepted_scope: true,
            supersedes_decision_id: None,
            assumptions: vec![DecisionAssumption {
                statement: "TS compute latency stays under 50ms p95".to_string(),
                provenance_class: DecisionProvenanceClass::Unknown,
                verified: false,
                falsifier: "Measured p95 > 50ms in benchmark fixture".to_string(),
            }],
            predicted_followups: vec!["Benchmark compute hot loop before adding WASM".to_string()],
            followups_are_proposals_only: true,
        };
        let d1 = record_material_decision(
            &store,
            &session.id,
            "runtime",
            "typescript",
            "decapod",
            &initial,
        )
        .unwrap();

        // 4. Agent 2 takes over handoff, observes benchmark failure, and supersedes d1 cleanly.
        let successor = MaterialDecisionAccount {
            schema_version: MATERIAL_DECISION_SCHEMA_VERSION.to_string(),
            concise_rationale:
                "Measured 120ms p95 in TS loop; adopt hybrid TS+WASM for compute kernel".to_string(),
            alternatives_considered: vec![
                "Keep pure TypeScript (falsified: 120ms p95 > 50ms)".to_string(),
                "Pure WASM rewrite".to_string(),
            ],
            rejected_alternatives: vec![],
            provenance_class: DecisionProvenanceClass::Observed,
            falsifier_or_evidence: "Measured benchmark p95=120ms in TS vs 8ms in WASM kernel"
                .to_string(),
            disposition: MaterialDecisionDisposition::Accepted,
            within_accepted_scope: true,
            reversible_within_accepted_scope: true,
            supersedes_decision_id: Some(d1.id.clone()),
            assumptions: vec![DecisionAssumption {
                statement: "Browser target supports WASM MVP".to_string(),
                provenance_class: DecisionProvenanceClass::Observed,
                verified: true,
                falsifier: "Target runtime lacks WebAssembly global".to_string(),
            }],
            predicted_followups: vec![
                "Add WASM bundle size check in next sprint (proposal only)".to_string(),
            ],
            followups_are_proposals_only: true,
        };
        let d2 = record_material_decision(
            &store,
            &session.id,
            "runtime",
            "both",
            "operator",
            &successor,
        )
        .unwrap();

        // 5. Reconstruct handoff lineage: d2 is active (Observed), d1 is preserved as immutable
        //    Superseded history (Inferred), unresolved assumptions from superseded d1 do not
        //    masquerade as active, and predicted follow-ups stay proposal-only.
        let lineage = reconstruct_material_decision_lineage(&store, &session.id).unwrap();
        assert_eq!(lineage.schema_version, MATERIAL_DECISION_SCHEMA_VERSION);
        assert!(!lineage.followups_auto_authorized);
        assert_eq!(lineage.active_decisions.len(), 1);
        assert_eq!(lineage.active_decisions[0].decision_id, d2.id);
        assert_eq!(
            lineage.active_decisions[0].account.provenance_class,
            DecisionProvenanceClass::Observed
        );
        assert_eq!(lineage.historical_superseded_or_abandoned.len(), 1);
        assert_eq!(
            lineage.historical_superseded_or_abandoned[0].decision_id,
            d1.id
        );
        assert_eq!(
            lineage.historical_superseded_or_abandoned[0].effective_disposition,
            MaterialDecisionDisposition::Superseded
        );
        assert_eq!(
            lineage.historical_superseded_or_abandoned[0]
                .superseded_by
                .as_deref(),
            Some(d2.id.as_str())
        );
        assert!(lineage.unresolved_assumptions.is_empty());
        assert_eq!(
            lineage.proposal_only_followups,
            vec!["Add WASM bundle size check in next sprint (proposal only)".to_string()]
        );
    }
}
