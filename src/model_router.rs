use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct TaskRouteRecommendation {
    pub task_type: String,
    pub recommended_tier: String,
    pub model_suggestions: Vec<String>,
    pub estimated_cost_factor: String,
    pub rationale: String,
}

/// Classifies task workload and payload size to recommend Tier 1 (Lightweight) vs Tier 2 (Pro) models.
pub fn route_task(task_type: &str, payload_bytes: usize) -> TaskRouteRecommendation {
    let lower_task = task_type.to_lowercase();

    if lower_task.contains("search")
        || lower_task.contains("schema")
        || lower_task.contains("diagram")
        || lower_task.contains("minify")
        || lower_task.contains("bound")
        || lower_task.contains("script")
        || lower_task.contains("one-liner")
        || lower_task.contains("boilerplate")
        || lower_task.contains("regex")
        || lower_task.contains("unit_test")
        || lower_task.contains("unit test")
        || (lower_task.contains("eval") && payload_bytes < 10_000)
    {
        TaskRouteRecommendation {
            task_type: task_type.to_string(),
            recommended_tier: "Tier1_Lightweight_Tailscale".to_string(),
            model_suggestions: vec![
                format!(
                    "local/qwen2.5-coder:32b ({})",
                    std::env::var("OLLAMA_HOST")
                        .unwrap_or_else(|_| "http://localhost:11434".to_string())
                ),
                "antigravity/gemini-4-hydrogen".to_string(),
                "antigravity/gpt-oss-120b".to_string(),
            ],
            estimated_cost_factor: "$0.00 Local / Ultra-Low".to_string(),
            rationale: "Task is structural, retrieval-focused, or single-file/low-latency. Routing to local GPU or Gemini 4 Hydrogen preserves frontier quota.".to_string(),
        }
    } else if lower_task.contains("frontend")
        || lower_task.contains("ui")
        || lower_task.contains("css")
        || lower_task.contains("svelte")
        || lower_task.contains("react")
        || lower_task.contains("typescript")
        || lower_task.contains("component")
    {
        TaskRouteRecommendation {
            task_type: task_type.to_string(),
            recommended_tier: "Tier2_Pro_Architect".to_string(),
            model_suggestions: vec![
                "antigravity/claude-sonnet-5.5".to_string(),
                "antigravity/orchestrator-neon".to_string(),
                "antigravity/gemini-4-neon".to_string(),
            ],
            estimated_cost_factor: "Balanced Frontend / Claude Quota".to_string(),
            rationale: "Task involves UI/CSS, TypeScript lifecycles, or strict framework contracts where Claude Sonnet 5.5 excels.".to_string(),
        }
    } else if lower_task.contains("concurrency")
        || lower_task.contains("deadlock")
        || lower_task.contains("race")
        || lower_task.contains("monolith")
        || lower_task.contains("migration")
        || lower_task.contains("math")
        || lower_task.contains("algorithm")
        || lower_task.contains("formal")
        || lower_task.contains("verus")
    {
        TaskRouteRecommendation {
            task_type: task_type.to_string(),
            recommended_tier: "Tier2_Pro_Architect".to_string(),
            model_suggestions: vec![
                "antigravity/orchestrator-argon".to_string(),
                "antigravity/claude-opus-5.5".to_string(),
                "antigravity/orchestrator-neon".to_string(),
            ],
            estimated_cost_factor: "Maximum Reasoning Depth".to_string(),
            rationale: "Task involves complex algorithms, heavy discrete logic, concurrency deadlocks, or monolith migrations requiring Orchestrator Argon / Claude Opus 5.5.".to_string(),
        }
    } else if lower_task.contains("review")
        || lower_task.contains("debug")
        || lower_task.contains("security")
        || lower_task.contains("audit")
        || lower_task.contains("triage")
    {
        TaskRouteRecommendation {
            task_type: task_type.to_string(),
            recommended_tier: "Tier2_Pro_Architect".to_string(),
            model_suggestions: vec![
                "antigravity/gemini-4-neon".to_string(),
                "antigravity/orchestrator-neon".to_string(),
                "antigravity/claude-sonnet-5.5".to_string(),
            ],
            estimated_cost_factor: "Interactive Frontier Reasoning".to_string(),
            rationale: "Task involves interactive debugging, security scanning, or PR review tuned for Gemini 4 Neon.".to_string(),
        }
    } else {
        TaskRouteRecommendation {
            task_type: task_type.to_string(),
            recommended_tier: "Tier2_Pro_Architect".to_string(),
            model_suggestions: vec![
                "antigravity/orchestrator-neon".to_string(),
                "antigravity/gemini-4-neon".to_string(),
                "antigravity/claude-sonnet-5.5".to_string(),
                "tailscale/llama3.3:70b".to_string(),
            ],
            estimated_cost_factor: "High Reasoning / Balanced Quota".to_string(),
            rationale: "Task involves multi-file feature building, refactoring, TDD, or blast radius calculation. Orchestrator Neon pairs Neon planning with Hydrogen execution.".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_route_task() {
        let r1 = route_task("search_codebase", 1000);
        assert_eq!(r1.recommended_tier, "Tier1_Lightweight_Tailscale");
        assert!(r1.model_suggestions.contains(&"antigravity/gemini-4-hydrogen".to_string()));

        let r2 = route_task("calculate_blast_radius", 50000);
        assert_eq!(r2.recommended_tier, "Tier2_Pro_Architect");
        assert_eq!(r2.model_suggestions[0], "antigravity/orchestrator-neon");

        let r3 = route_task("svelte_frontend_component", 15000);
        assert_eq!(r3.recommended_tier, "Tier2_Pro_Architect");
        assert_eq!(r3.model_suggestions[0], "antigravity/claude-sonnet-5.5");

        let r4 = route_task("concurrency_deadlock_migration", 40000);
        assert_eq!(r4.recommended_tier, "Tier2_Pro_Architect");
        assert_eq!(r4.model_suggestions[0], "antigravity/orchestrator-argon");
        assert!(r4.model_suggestions.contains(&"antigravity/claude-opus-5.5".to_string()));

        let r5 = route_task("interactive_security_review", 20000);
        assert_eq!(r5.recommended_tier, "Tier2_Pro_Architect");
        assert_eq!(r5.model_suggestions[0], "antigravity/gemini-4-neon");
    }
}
