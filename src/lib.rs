#![recursion_limit = "256"]

pub mod db;
pub mod llm;
pub mod parser;
pub mod search;
pub mod scraper;
pub mod watcher;
pub mod license;
pub mod protocol;
pub mod tools;
pub mod path_utils;
pub mod unslop_sanitizer;
pub mod handoff;
pub mod pattern_miner;
pub mod git_indexer;
pub mod terminal_bounder;
pub mod pinned_memory;
pub mod payload_minifier;
pub mod doc_cleaner;
pub mod model_router;
pub mod refactor_decision;
pub mod memory_integrity;
pub mod web_ingest;
pub mod refactor_recommender;
pub mod task_ledger;
pub mod semver_advisor;
pub mod ui_design_studio;
pub mod tailscale_roster;
pub mod solution_vault;
pub mod adversarial_test;
pub mod adaptive_paste;
pub mod solution_miner;
pub mod failure_vault;
pub mod knowledge_graph;
pub mod profiles;
pub mod mesh_sync;
pub mod community_vault;
pub mod private_vault;
pub mod memory_delta;
pub mod research_vault;
pub mod session_observations;
pub mod route_tracer;
pub mod complexity_radar;
pub mod token_meter;
pub mod worktree_manager;
pub mod domain_gates;
pub mod grimoire;
pub mod installer;
pub mod persona_catalog;
pub mod squad_catalog;
pub use bifrost_neuralese;
pub mod neuralese_wire;
pub mod operator;
pub mod pyramid_memory;
pub mod broken_pipe;

pub fn get_home_dir() -> String {
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return home;
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        if !profile.is_empty() {
            return profile;
        }
    }
    std::env::temp_dir().to_string_lossy().to_string()
}

pub fn get_ollama_host() -> String {
    std::env::var("OLLAMA_HOST")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "http://localhost:11434".to_string())
}

pub fn get_db_path() -> String {
    if let Ok(custom) = std::env::var("CMP_DB_PATH") {
        if !custom.trim().is_empty() {
            return custom;
        }
    }
    let base = get_home_dir();
    let new_path = format!("{}/.codememory_prime.db", base);
    let old_path = format!("{}/.coder_memory.db", base);
    if !std::path::Path::new(&new_path).exists() && std::path::Path::new(&old_path).exists() {
        old_path
    } else {
        new_path
    }
}
