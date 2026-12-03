//! Engine-level auto-effort selection and virtual model routing.
//!
//! Lifts deterministic reasoning-effort selection into `miao-engine` so headless,
//! CLI, ACP, and TUI callers share the same policy, and adds logical virtual
//! tiers (`auto`, `fast`, `balanced`, `deep`) that resolve to concrete
//! `session_model::Binding` targets based on turn complexity.

use crate::session_model::Binding;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const LADDER: [&str; 5] = ["minimal", "low", "medium", "high", "max"];

const HARD_WORDS: [&str; 18] = [
    "refactor",
    "重构",
    "migrate",
    "迁移",
    "architecture",
    "架构",
    "implement",
    "实现",
    "debug",
    "排查",
    "root cause",
    "根因",
    "concurrency",
    "并发",
    "optimize",
    "优化",
    "design",
    "设计",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VirtualTier {
    Auto,
    Fast,
    Balanced,
    Deep,
}

impl VirtualTier {
    pub fn parse(model: &str) -> Option<Self> {
        let normalized = model
            .trim()
            .strip_prefix("virtual/")
            .unwrap_or(model.trim())
            .to_ascii_lowercase();
        match normalized.as_str() {
            "auto" => Some(Self::Auto),
            "fast" => Some(Self::Fast),
            "balanced" => Some(Self::Balanced),
            "deep" => Some(Self::Deep),
            _ => None,
        }
    }
}

/// Turn-level signals used to classify reasoning effort and virtual tier.
#[derive(Debug, Clone, Copy, Default)]
pub struct TurnSignals<'a> {
    pub prompt: &'a str,
    pub recent_tool_calls: usize,
    pub context_percent: u8,
}

/// Pick the best reasoning effort rung from `variants` for a turn, or `None`
/// when the route does not register at least two ladder variants.
pub fn pick_effort(signals: TurnSignals<'_>, variants: &[String]) -> Option<String> {
    let mut available: Vec<&str> = variants
        .iter()
        .map(String::as_str)
        .filter(|variant| rank_of(variant).is_some())
        .collect();
    available.sort_unstable_by_key(|name| rank(name));
    available.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    if available.len() < 2 {
        return None;
    }
    let target = target_rung(signals);
    Some(nearest(&available, target).to_string())
}

/// Classify a turn into a concrete non-Auto virtual tier (`Fast`, `Balanced`,
/// or `Deep`) using deterministic prompt, tool-chain, and context signals.
pub fn classify_tier(signals: TurnSignals<'_>) -> VirtualTier {
    match target_rung(signals) {
        "low" | "minimal" => VirtualTier::Fast,
        "high" | "max" => VirtualTier::Deep,
        _ => VirtualTier::Balanced,
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VirtualRouter {
    #[serde(default)]
    pub routes: HashMap<VirtualTier, Binding>,
}

impl VirtualRouter {
    pub fn from_env() -> Self {
        let Ok(raw) = std::env::var("MIAO_VIRTUAL_ROUTES") else {
            return Self::default();
        };
        serde_json::from_str::<HashMap<VirtualTier, Binding>>(&raw)
            .map(|routes| Self { routes })
            .unwrap_or_default()
    }

    pub fn with_route(mut self, tier: VirtualTier, binding: Binding) -> Self {
        self.routes.insert(tier, binding);
        self
    }

    /// Resolve a virtual tier name (`auto`, `fast`, `balanced`, `deep`, with or
    /// without `virtual/` prefix) to a concrete `Binding`, falling back cleanly
    /// toward `Balanced` -> `Deep` -> `Fast` if the exact tier is unconfigured.
    pub fn resolve(&self, model: &str, signals: TurnSignals<'_>) -> Option<Binding> {
        let requested = VirtualTier::parse(model)?;
        let effective = match requested {
            VirtualTier::Auto => classify_tier(signals),
            concrete => concrete,
        };
        let fallback_order = match effective {
            VirtualTier::Fast => [VirtualTier::Fast, VirtualTier::Balanced, VirtualTier::Deep],
            VirtualTier::Balanced => [VirtualTier::Balanced, VirtualTier::Deep, VirtualTier::Fast],
            VirtualTier::Deep | VirtualTier::Auto => {
                [VirtualTier::Deep, VirtualTier::Balanced, VirtualTier::Fast]
            }
        };
        fallback_order
            .into_iter()
            .find_map(|tier| self.routes.get(&tier).cloned())
    }
}

fn target_rung(signals: TurnSignals<'_>) -> &'static str {
    if is_hard(signals.prompt) || signals.recent_tool_calls >= 6 || signals.context_percent >= 75 {
        return "high";
    }
    if signals.prompt.chars().count() <= 60 && signals.recent_tool_calls == 0 {
        return "low";
    }
    "medium"
}

fn is_hard(prompt: &str) -> bool {
    if prompt.chars().count() >= 400 || prompt.matches("```").count() >= 2 {
        return true;
    }
    let lowered = prompt.to_lowercase();
    HARD_WORDS.iter().any(|word| lowered.contains(word))
}

fn nearest<'a>(available: &[&'a str], target: &str) -> &'a str {
    let want = rank(target);
    available
        .iter()
        .copied()
        .min_by_key(|name| (rank(name).abs_diff(want), std::cmp::Reverse(rank(name))))
        .expect("callers pass a non-empty ladder")
}

fn rank(name: &str) -> usize {
    rank_of(name).unwrap_or(LADDER.len())
}

fn rank_of(name: &str) -> Option<usize> {
    LADDER
        .iter()
        .position(|rung| rung.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::{classify_tier, pick_effort, TurnSignals, VirtualRouter, VirtualTier};
    use crate::session_model::Binding;

    fn binding(model: &str) -> Binding {
        Binding {
            protocol: "openai_responses".into(),
            model: model.into(),
            route_id: None,
            variant: None,
        }
    }

    #[test]
    fn auto_effort_escalates_on_complexity_tool_depth_and_context_pressure() {
        let variants: Vec<String> = ["low", "medium", "high"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            pick_effort(
                TurnSignals {
                    prompt: "what is 2+2?",
                    recent_tool_calls: 0,
                    context_percent: 10,
                },
                &variants,
            )
            .as_deref(),
            Some("low")
        );
        assert_eq!(
            pick_effort(
                TurnSignals {
                    prompt: "check why tests fail",
                    recent_tool_calls: 7,
                    context_percent: 20,
                },
                &variants,
            )
            .as_deref(),
            Some("high")
        );
        assert_eq!(
            pick_effort(
                TurnSignals {
                    prompt: "continue",
                    recent_tool_calls: 0,
                    context_percent: 80,
                },
                &variants,
            )
            .as_deref(),
            Some("high")
        );
    }

    #[test]
    fn virtual_router_resolves_auto_and_explicit_tiers_with_fallback() {
        let router = VirtualRouter::default()
            .with_route(VirtualTier::Fast, binding("gpt-fast"))
            .with_route(VirtualTier::Balanced, binding("gpt-balanced"))
            .with_route(VirtualTier::Deep, binding("gpt-deep"));

        let simple = TurnSignals {
            prompt: "hi",
            recent_tool_calls: 0,
            context_percent: 5,
        };
        let hard = TurnSignals {
            prompt: "请重构并发调度器并排查根因",
            recent_tool_calls: 2,
            context_percent: 40,
        };
        assert_eq!(classify_tier(simple), VirtualTier::Fast);
        assert_eq!(classify_tier(hard), VirtualTier::Deep);
        assert_eq!(
            router.resolve("virtual/auto", simple).unwrap().model,
            "gpt-fast"
        );
        assert_eq!(router.resolve("auto", hard).unwrap().model, "gpt-deep");
        assert_eq!(
            router.resolve("virtual/balanced", simple).unwrap().model,
            "gpt-balanced"
        );
        assert!(router.resolve("claude-sonnet-4", simple).is_none());
    }
}
