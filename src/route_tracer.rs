use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

static PARAM_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\{[^}]+\}|:[a-zA-Z0-9_]+|\$\{[^}]+\}").unwrap()
});

static FETCH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:fetch|\$fetch|axios\.(?:get|post|put|delete|patch))\s*\(\s*[`'"]([^\s`'"\?\#]+)"#).unwrap()
});

static METHOD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"method\s*:\s*['"]([A-Z]+)['"]"#).unwrap()
});

static LARAVEL_ROUTE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"Route::(get|post|put|delete|patch|options)\s*\(\s*['"]([^'"]+)['"]"#).unwrap()
});

static EXPRESS_ROUTE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:app|router)\.(get|post|put|delete|patch)\s*\(\s*['"]([^'"]+)['"]"#).unwrap()
});

static TAURI_INVOKE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)(?:tauri\.)?invoke\s*(?:<[^>]+>)?\s*\(\s*['"]([a-zA-Z0-9_\-]+)['"](?:\s*,\s*\{([^}]*)\})?"#).unwrap()
});

static TAURI_COMMAND_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)#\[tauri::command(?:[^\]]*)\]\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([a-zA-Z0-9_]+)\s*(?:<[^>]+>)?\s*\(([^)]*)\)"#).unwrap()
});

static PYTHON_ROUTE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"@(?:app|router)\.(get|post|put|delete|patch)\s*\(\s*['"]([^'"]+)['"]"#).unwrap()
});

static RUST_AXUM_ROUTE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\.route\s*\(\s*['"]([^'"]+)['"]\s*,\s*(get|post|put|delete|patch)\s*\("#).unwrap()
});

static RUST_ACTIX_ROUTE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"#\[(?:actix_web::)?(get|post|put|delete|patch)\s*\(\s*['"]([^'"]+)['"]\s*\)\]"#).unwrap()
});

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RouteEndpoint {
    pub path: String,
    pub normalized_path: String,
    pub method: String,
    pub file_path: String,
    pub line_number: usize,
    pub framework: String,
    #[serde(default)]
    pub expected_params: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct FrontendCall {
    pub raw_url: String,
    pub normalized_path: String,
    pub method: String,
    pub file_path: String,
    pub line_number: usize,
    #[serde(default)]
    pub supplied_params: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct BoundaryDrift {
    pub endpoint: String,
    pub frontend_location: String,
    pub backend_location: String,
    pub drift_type: String,
    pub details: String,
    pub severity: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RouteBoundaryReport {
    pub status: String,
    pub workspace_root: String,
    pub total_frontend_calls: usize,
    pub total_backend_endpoints: usize,
    pub connected_routes_count: usize,
    pub orphaned_calls_count: usize,
    pub uncalled_endpoints_count: usize,
    pub total_drifts_count: usize,
    pub boundary_drifts: Vec<BoundaryDrift>,
    pub connected_routes: Vec<Value>,
    pub orphaned_frontend_calls: Vec<FrontendCall>,
    pub uncalled_backend_endpoints: Vec<RouteEndpoint>,
}

pub fn normalize_param_name(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else if c != '-' && c != '_' {
            out.push(c.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    out
}

pub fn normalize_route_pattern(route: &str) -> String {
    let stripped = route.trim().trim_start_matches('/');
    // Normalize path parameter syntax: {id}, :id, ${id} -> {param}
    let normalized = PARAM_RE.replace_all(stripped, "{param}").to_string();
    normalized.trim_end_matches('/').to_lowercase()
}

fn extract_cloudflare_endpoint(rel_path: &str, ext: &str) -> Option<RouteEndpoint> {
    if !rel_path.starts_with("functions/") || (ext != "ts" && ext != "js") {
        return None;
    }
    let without_prefix = rel_path.trim_start_matches("functions");
    let route_path = without_prefix.trim_end_matches(".ts").trim_end_matches(".js");
    let route_path = if route_path.ends_with("/index") {
        route_path.trim_end_matches("/index").to_string()
    } else {
        route_path.to_string()
    };

    Some(RouteEndpoint {
        path: route_path.clone(),
        normalized_path: normalize_route_pattern(&route_path),
        method: "ANY".to_string(),
        file_path: rel_path.to_string(),
        line_number: 1,
        framework: "Cloudflare Pages Functions".to_string(),
        expected_params: Vec::new(),
    })
}

fn extract_frontend_calls(content: &str, rel_path: &str, calls: &mut Vec<FrontendCall>) {
    for (line_idx, line) in content.lines().enumerate() {
        for cap in FETCH_RE.captures_iter(line) {
            let Some(m) = cap.get(1) else { continue; };
            let url = m.as_str();
            if !url.starts_with('/') && !url.starts_with("http://") && !url.starts_with("https://") && !url.starts_with("api/") {
                continue;
            }

            let clean_path = if let Some(idx) = url.find("://") {
                if let Some(path_start) = url[idx + 3..].find('/') {
                    &url[idx + 3 + path_start..]
                } else {
                    url
                }
            } else {
                url
            };

            let method = if let Some(m_cap) = METHOD_RE.captures(line) {
                m_cap.get(1).map(|s| s.as_str()).unwrap_or("GET").to_uppercase()
            } else if line.contains("axios.post") {
                "POST".to_string()
            } else if line.contains("axios.put") {
                "PUT".to_string()
            } else if line.contains("axios.delete") {
                "DELETE".to_string()
            } else {
                "GET".to_string()
            };

            calls.push(FrontendCall {
                raw_url: url.to_string(),
                normalized_path: normalize_route_pattern(clean_path),
                method,
                file_path: rel_path.to_string(),
                line_number: line_idx + 1,
                supplied_params: Vec::new(),
            });
        }

        // Cross-Language IPC: Tauri invoke calls with parameter parsing
        for cap in TAURI_INVOKE_RE.captures_iter(line) {
            if let Some(cmd) = cap.get(1) {
                let cmd_name = cmd.as_str();
                let mut supplied_params = Vec::new();
                if let Some(args_raw) = cap.get(2) {
                    for pair in args_raw.as_str().split(',') {
                        let key = pair.split(':').next().unwrap_or("").trim();
                        let clean_key = key.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
                        if !clean_key.is_empty() {
                            supplied_params.push(normalize_param_name(clean_key));
                        }
                    }
                }
                calls.push(FrontendCall {
                    raw_url: format!("tauri://ipc/{}", cmd_name),
                    normalized_path: format!("ipc/{}", cmd_name.to_lowercase()),
                    method: "IPC".to_string(),
                    file_path: rel_path.to_string(),
                    line_number: line_idx + 1,
                    supplied_params,
                });
            }
        }
    }
}

fn extract_python_routes(content: &str, rel_path: &str, endpoints: &mut Vec<RouteEndpoint>) {
    for (line_idx, line) in content.lines().enumerate() {
        for cap in PYTHON_ROUTE_RE.captures_iter(line) {
            let method = cap.get(1).map(|s| s.as_str()).unwrap_or("GET").to_uppercase();
            if let Some(r_cap) = cap.get(2) {
                let r_path = r_cap.as_str();
                endpoints.push(RouteEndpoint {
                    path: r_path.to_string(),
                    normalized_path: normalize_route_pattern(r_path),
                    method,
                    file_path: rel_path.to_string(),
                    line_number: line_idx + 1,
                    framework: "FastAPI/Flask Route".to_string(),
                    expected_params: Vec::new(),
                });
            }
        }
    }
}

fn extract_rust_endpoints(content: &str, rel_path: &str, endpoints: &mut Vec<RouteEndpoint>) {
    // Tauri IPC command handlers (multi-line attribute match with parameter signature extraction)
    for cap in TAURI_COMMAND_RE.captures_iter(content) {
        if let Some(cmd) = cap.get(1) {
            let cmd_name = cmd.as_str();
            let match_start = cap.get(0).map(|m| m.start()).unwrap_or(0);
            let line_number = content[..match_start].lines().count() + 1;
            let mut expected_params = Vec::new();
            if let Some(params_raw) = cap.get(2) {
                for param in params_raw.as_str().split(',') {
                    let parts: Vec<&str> = param.split(':').collect();
                    if parts.len() >= 2 {
                        let p_name = parts[0].trim().trim_start_matches("mut ").trim();
                        let p_type = parts[1].trim();
                        if p_type.contains("State<") || p_type.contains("AppHandle") || p_type.contains("Window") || p_type.contains("WebviewWindow") {
                            continue;
                        }
                        if !p_name.is_empty() && !p_name.starts_with('_') {
                            expected_params.push(normalize_param_name(p_name));
                        }
                    }
                }
            }
            endpoints.push(RouteEndpoint {
                path: format!("ipc/{}", cmd_name),
                normalized_path: format!("ipc/{}", cmd_name.to_lowercase()),
                method: "IPC".to_string(),
                file_path: rel_path.to_string(),
                line_number,
                framework: "Tauri IPC Command".to_string(),
                expected_params,
            });
        }
    }

    for (line_idx, line) in content.lines().enumerate() {
        // Rust Axum web routes
        for cap in RUST_AXUM_ROUTE_RE.captures_iter(line) {
            let path = cap.get(1).map(|s| s.as_str()).unwrap_or("");
            let method = cap.get(2).map(|s| s.as_str()).unwrap_or("GET").to_uppercase();
            endpoints.push(RouteEndpoint {
                path: path.to_string(),
                normalized_path: normalize_route_pattern(path),
                method,
                file_path: rel_path.to_string(),
                line_number: line_idx + 1,
                framework: "Axum Route".to_string(),
                expected_params: Vec::new(),
            });
        }

        // Rust Actix web routes
        for cap in RUST_ACTIX_ROUTE_RE.captures_iter(line) {
            let method = cap.get(1).map(|s| s.as_str()).unwrap_or("GET").to_uppercase();
            let path = cap.get(2).map(|s| s.as_str()).unwrap_or("");
            endpoints.push(RouteEndpoint {
                path: path.to_string(),
                normalized_path: normalize_route_pattern(path),
                method,
                file_path: rel_path.to_string(),
                line_number: line_idx + 1,
                framework: "Actix Route".to_string(),
                expected_params: Vec::new(),
            });
        }
    }
}

fn extract_laravel_routes(content: &str, rel_path: &str, endpoints: &mut Vec<RouteEndpoint>) {
    let is_api_file = rel_path.contains("api.php");
    for (line_idx, line) in content.lines().enumerate() {
        for cap in LARAVEL_ROUTE_RE.captures_iter(line) {
            let method = cap.get(1).map(|s| s.as_str()).unwrap_or("GET").to_uppercase();
            if let Some(r_cap) = cap.get(2) {
                let mut r_path = r_cap.as_str().to_string();
                if is_api_file && !r_path.starts_with("api/") && !r_path.starts_with("/api/") {
                    r_path = format!("api/{}", r_path.trim_start_matches('/'));
                }
                endpoints.push(RouteEndpoint {
                    path: r_path.clone(),
                    normalized_path: normalize_route_pattern(&r_path),
                    method,
                    file_path: rel_path.to_string(),
                    line_number: line_idx + 1,
                    framework: "Laravel Route".to_string(),
                    expected_params: Vec::new(),
                });
            }
        }
    }
}

fn extract_express_routes(content: &str, rel_path: &str, endpoints: &mut Vec<RouteEndpoint>) {
    for (line_idx, line) in content.lines().enumerate() {
        for cap in EXPRESS_ROUTE_RE.captures_iter(line) {
            let method = cap.get(1).map(|s| s.as_str()).unwrap_or("GET").to_uppercase();
            if let Some(r_cap) = cap.get(2) {
                let r_path = r_cap.as_str();
                endpoints.push(RouteEndpoint {
                    path: r_path.to_string(),
                    normalized_path: normalize_route_pattern(r_path),
                    method,
                    file_path: rel_path.to_string(),
                    line_number: line_idx + 1,
                    framework: "Express Route".to_string(),
                    expected_params: Vec::new(),
                });
            }
        }
    }
}

fn correlate_route_boundaries(
    frontend_calls: Vec<FrontendCall>,
    backend_endpoints: Vec<RouteEndpoint>,
    root_path: &str,
) -> RouteBoundaryReport {
    let mut connected_routes = Vec::new();
    let mut orphaned_calls = Vec::new();
    let mut boundary_drifts = Vec::new();
    let mut matched_endpoint_indices = std::collections::HashSet::new();

    for call in &frontend_calls {
        let mut matched = false;
        for (idx, ep) in backend_endpoints.iter().enumerate() {
            if call.normalized_path == ep.normalized_path
                || call.normalized_path.ends_with(&ep.normalized_path)
                || ep.normalized_path.ends_with(&call.normalized_path)
            {
                matched = true;
                matched_endpoint_indices.insert(idx);

                let mut route_drifts = Vec::new();

                // 1. Method mismatch check
                if ep.method != "ANY" && call.method != "ANY" && ep.method != call.method {
                    let d = BoundaryDrift {
                        endpoint: ep.path.clone(),
                        frontend_location: format!("{}:{}", call.file_path, call.line_number),
                        backend_location: format!("{}:{}", ep.file_path, ep.line_number),
                        drift_type: "METHOD_MISMATCH".to_string(),
                        details: format!("Backend expects method {} but frontend invokes via {}", ep.method, call.method),
                        severity: "CRITICAL".to_string(),
                    };
                    route_drifts.push(d.clone());
                    boundary_drifts.push(d);
                }

                // 2. Missing required parameters check
                for p in &ep.expected_params {
                    if !call.supplied_params.contains(p) {
                        let d = BoundaryDrift {
                            endpoint: ep.path.clone(),
                            frontend_location: format!("{}:{}", call.file_path, call.line_number),
                            backend_location: format!("{}:{}", ep.file_path, ep.line_number),
                            drift_type: "MISSING_REQUIRED_PARAM".to_string(),
                            details: format!("Backend requires parameter '{}' but frontend does not supply it", p),
                            severity: "CRITICAL".to_string(),
                        };
                        route_drifts.push(d.clone());
                        boundary_drifts.push(d);
                    }
                }

                // 3. Extra unrecognized parameters check
                if !ep.expected_params.is_empty() {
                    for p in &call.supplied_params {
                        if !ep.expected_params.contains(p) {
                            let d = BoundaryDrift {
                                endpoint: ep.path.clone(),
                                frontend_location: format!("{}:{}", call.file_path, call.line_number),
                                backend_location: format!("{}:{}", ep.file_path, ep.line_number),
                                drift_type: "EXTRA_UNRECOGNIZED_PARAM".to_string(),
                                details: format!("Frontend supplies parameter '{}' which is not declared in backend endpoint", p),
                                severity: "WARNING".to_string(),
                            };
                            route_drifts.push(d.clone());
                            boundary_drifts.push(d);
                        }
                    }
                }

                connected_routes.push(json!({
                    "url": call.raw_url,
                    "frontend": format!("{}:{}", call.file_path, call.line_number),
                    "backend": format!("{}:{} ({})", ep.file_path, ep.line_number, ep.framework),
                    "method": call.method,
                    "status": if route_drifts.is_empty() { "CONNECTED" } else { "DRIFT_DETECTED" },
                    "drifts": route_drifts
                }));
                break;
            }
        }
        if !matched {
            orphaned_calls.push(call.clone());
        }
    }

    let uncalled_endpoints: Vec<RouteEndpoint> = backend_endpoints
        .into_iter()
        .enumerate()
        .filter(|(idx, _)| !matched_endpoint_indices.contains(idx))
        .map(|(_, ep)| ep)
        .collect();

    RouteBoundaryReport {
        status: "success".to_string(),
        workspace_root: root_path.to_string(),
        total_frontend_calls: frontend_calls.len(),
        total_backend_endpoints: matched_endpoint_indices.len() + uncalled_endpoints.len(),
        connected_routes_count: connected_routes.len(),
        orphaned_calls_count: orphaned_calls.len(),
        uncalled_endpoints_count: uncalled_endpoints.len(),
        total_drifts_count: boundary_drifts.len(),
        boundary_drifts,
        connected_routes,
        orphaned_frontend_calls: orphaned_calls,
        uncalled_backend_endpoints: uncalled_endpoints,
    }
}

pub fn scan_workspace_routes(root_path: &str) -> RouteBoundaryReport {
    let root = Path::new(root_path);
    let mut frontend_calls = Vec::new();
    let mut backend_endpoints = Vec::new();

    let mut dirs_to_visit = vec![root.to_path_buf()];
    while let Some(dir) = dirs_to_visit.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue; };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");

            if file_name.starts_with('.')
                || file_name == "node_modules"
                || file_name == "target"
                || file_name == "vendor"
                || file_name == "dist"
                || file_name == "build"
                || file_name == "out"
            {
                continue;
            }

            if path.is_dir() {
                dirs_to_visit.push(path);
                continue;
            }

            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            let rel_path = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().to_string();

            if let Some(cf_ep) = extract_cloudflare_endpoint(&rel_path, &ext) {
                backend_endpoints.push(cf_ep);
            }

            let Ok(content) = fs::read_to_string(&path) else { continue; };

            if ["svelte", "vue", "ts", "tsx", "js", "jsx", "html"].contains(&ext.as_str()) && !rel_path.starts_with("functions/") {
                extract_frontend_calls(&content, &rel_path, &mut frontend_calls);
            }

            if ext == "php" && rel_path.contains("routes/") {
                extract_laravel_routes(&content, &rel_path, &mut backend_endpoints);
            }

            if (ext == "js" || ext == "ts") && (rel_path.contains("server/") || rel_path.contains("routes/")) {
                extract_express_routes(&content, &rel_path, &mut backend_endpoints);
            }

            if ext == "py" {
                extract_python_routes(&content, &rel_path, &mut backend_endpoints);
            }

            if ext == "rs" {
                extract_rust_endpoints(&content, &rel_path, &mut backend_endpoints);
            }
        }
    }

    correlate_route_boundaries(frontend_calls, backend_endpoints, root_path)
}

/// Inscribes cross-language route and IPC boundaries into KnowledgeGraph as
/// explicit CONSUMES_BOUNDARY and BINDS_BOUNDARY nodes and edges.
pub fn sync_boundaries_to_knowledge_graph(
    conn: &rusqlite::Connection,
    profile: &str,
    report: &RouteBoundaryReport,
) -> rusqlite::Result<usize> {
    crate::knowledge_graph::init_knowledge_graph_tables(conn)?;
    let mut synced = 0;
    for (i, route) in report.connected_routes.iter().enumerate() {
        let frontend_loc = route.get("frontend").and_then(|v| v.as_str()).unwrap_or("");
        let backend_loc = route.get("backend").and_then(|v| v.as_str()).unwrap_or("");
        let url = route.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let method = route.get("method").and_then(|v| v.as_str()).unwrap_or("GET");

        let consumer_id = format!("bound_consume_{}_{}", profile, i);
        let provider_id = format!("bound_bind_{}_{}", profile, i);

        let consumer_node = crate::knowledge_graph::KnowledgeNode {
            id: consumer_id.clone(),
            profile: profile.to_string(),
            entity_type: "consumes_boundary".to_string(),
            name: format!("CONSUMES: {} [{}]", url, frontend_loc),
            content: format!("Frontend boundary invocation of {} via {}", url, method),
            metadata_json: serde_json::to_string(&route).unwrap_or_default(),
            created_at: chrono::Utc::now().to_rfc3339(),
            updated_at: chrono::Utc::now().to_rfc3339(),
            evidence_tier: "verified".to_string(),
        };

        let provider_node = crate::knowledge_graph::KnowledgeNode {
            id: provider_id.clone(),
            profile: profile.to_string(),
            entity_type: "binds_boundary".to_string(),
            name: format!("BINDS: {} [{}]", url, backend_loc),
            content: format!("Backend boundary handler for {}", url),
            metadata_json: serde_json::to_string(&route).unwrap_or_default(),
            created_at: chrono::Utc::now().to_rfc3339(),
            updated_at: chrono::Utc::now().to_rfc3339(),
            evidence_tier: "verified".to_string(),
        };

        let edge = crate::knowledge_graph::KnowledgeEdge {
            id: format!("edge_bound_{}_{}", profile, i),
            profile: profile.to_string(),
            source_id: consumer_id,
            target_id: provider_id,
            relation_type: "consumes_boundary".to_string(),
            intensity: 1.0,
            metadata_json: serde_json::to_string(&route).unwrap_or_default(),
            created_at: chrono::Utc::now().to_rfc3339(),
        };

        crate::knowledge_graph::insert_knowledge_node(conn, &consumer_node)?;
        crate::knowledge_graph::insert_knowledge_node(conn, &provider_node)?;
        crate::knowledge_graph::insert_knowledge_edge(conn, &edge)?;
        synced += 1;
    }
    Ok(synced)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_route_pattern() {
        assert_eq!(normalize_route_pattern("/api/raids"), "api/raids");
        assert_eq!(normalize_route_pattern("/api/raids/{id}"), "api/raids/{param}");
        assert_eq!(normalize_route_pattern("api/raids/:id"), "api/raids/{param}");
        assert_eq!(normalize_route_pattern("/api/users/${userId}/profile"), "api/users/{param}/profile");
    }

    #[test]
    fn test_tauri_ipc_and_cross_language_correlation() {
        let frontend_svelte = r#"
            <script>
                import { invoke } from '@tauri-apps/api/core';
                async function sync() {
                    const res = await invoke('get_device_telemetry');
                }
            </script>
        "#;
        let mut calls = Vec::new();
        extract_frontend_calls(frontend_svelte, "src/routes/+page.svelte", &mut calls);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].method, "IPC");
        assert_eq!(calls[0].normalized_path, "ipc/get_device_telemetry");

        let rust_backend = r#"
            #[tauri::command]
            pub async fn get_device_telemetry() -> Result<Telemetry, String> {
                Ok(Telemetry::default())
            }
        "#;
        let mut endpoints = Vec::new();
        extract_rust_endpoints(rust_backend, "src-tauri/src/main.rs", &mut endpoints);
        assert_eq!(endpoints.len(), 1);
        assert_eq!(endpoints[0].method, "IPC");
        assert_eq!(endpoints[0].normalized_path, "ipc/get_device_telemetry");

        let report = correlate_route_boundaries(calls, endpoints, ".");
        assert_eq!(report.connected_routes_count, 1);
        assert_eq!(report.orphaned_calls_count, 0);

        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let synced = sync_boundaries_to_knowledge_graph(&conn, "altalune", &report).unwrap();
        assert_eq!(synced, 1);

        let rev_block = crate::knowledge_graph::query_reverse_block(&conn, "altalune", "bound_bind_altalune_0").unwrap();
        assert!(rev_block.is_some());
        let block = rev_block.unwrap();
        assert_eq!(block.callers.len(), 1);
        assert!(block.callers[0].relation_type.contains("consumes_boundary"));
    }

    #[test]
    fn test_tauri_ipc_parameter_drift_detection() {
        let frontend_svelte = r#"
            <script>
                import { invoke } from '@tauri-apps/api/core';
                async function sync() {
                    // Missing 'telemetry_mode' and supplies unrecognized 'extra_flag'
                    const res = await invoke('configure_sensor', { deviceId: 'sens-101', extraFlag: true });
                }
            </script>
        "#;
        let mut calls = Vec::new();
        extract_frontend_calls(frontend_svelte, "src/routes/+page.svelte", &mut calls);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].supplied_params.len(), 2);
        assert!(calls[0].supplied_params.contains(&"device_id".to_string()));
        assert!(calls[0].supplied_params.contains(&"extra_flag".to_string()));

        let rust_backend = r#"
            #[tauri::command]
            pub async fn configure_sensor(device_id: String, telemetry_mode: String, state: State<'_, AppState>) -> Result<(), String> {
                Ok(())
            }
        "#;
        let mut endpoints = Vec::new();
        extract_rust_endpoints(rust_backend, "src-tauri/src/main.rs", &mut endpoints);
        assert_eq!(endpoints.len(), 1);
        assert_eq!(endpoints[0].expected_params.len(), 2);
        assert!(endpoints[0].expected_params.contains(&"device_id".to_string()));
        assert!(endpoints[0].expected_params.contains(&"telemetry_mode".to_string()));

        let report = correlate_route_boundaries(calls, endpoints, ".");
        assert_eq!(report.connected_routes_count, 1);
        assert_eq!(report.total_drifts_count, 2);
        
        let missing = report.boundary_drifts.iter().find(|d| d.drift_type == "MISSING_REQUIRED_PARAM");
        assert!(missing.is_some());
        assert!(missing.unwrap().details.contains("telemetry_mode"));

        let extra = report.boundary_drifts.iter().find(|d| d.drift_type == "EXTRA_UNRECOGNIZED_PARAM");
        assert!(extra.is_some());
        assert!(extra.unwrap().details.contains("extra_flag"));
    }
}
