//! Non-generative System-1 (Jev-2 style) typed probabilistic decision layer.
//! Combines deterministic subword hash embeddings, lexical/char-ngram overlap,
//! softmax choice distributions, and Platt calibration with explicit abstention.

use crate::calibration::{Calibrator, PlattParameters};
use crate::embeddings::SemanticEmbedder;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DecisionQuestion {
    Choice {
        options: Vec<String>,
    },
    Score {
        rubric: String,
    },
    Noul {
        positive_label: String,
        negative_label: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiElementLabel {
    pub id: String,
    pub role: String,
    pub label: String,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TypedDecision {
    Choice {
        selected_index: usize,
        selected_label: String,
        distribution: Vec<f32>,
        confidence: f32,
        margin: f32,
        abstain: bool,
    },
    Score {
        value: f32,
        confidence: f32,
    },
    Noul {
        affirmative: bool,
        probability: f32,
        abstain: bool,
    },
}

/// Fast local System-1 engine producing calibrated typed decisions without LLM calls.
#[derive(Debug, Clone)]
pub struct SystemOneEngine {
    embedder: SemanticEmbedder,
    platt: PlattParameters,
    temperature: f32,
    abstention_margin: f32,
    noul_abstain_band: f32,
}

impl Default for SystemOneEngine {
    fn default() -> Self {
        Self {
            embedder: SemanticEmbedder::default(),
            platt: PlattParameters::default(),
            temperature: 0.14,
            abstention_margin: 0.15,
            noul_abstain_band: 0.12,
        }
    }
}

impl SystemOneEngine {
    pub fn new(temperature: f32, abstention_margin: f32) -> Self {
        Self {
            temperature: temperature.max(0.05),
            abstention_margin: abstention_margin.clamp(0.0, 1.0),
            ..Self::default()
        }
    }

    pub fn decide(&self, context: &str, question: &DecisionQuestion) -> TypedDecision {
        match question {
            DecisionQuestion::Choice { options } => self.decide_choice(context, options),
            DecisionQuestion::Score { rubric } => self.decide_score(context, rubric),
            DecisionQuestion::Noul {
                positive_label,
                negative_label,
            } => self.decide_noul(context, positive_label, negative_label),
        }
    }

    fn decide_choice(&self, context: &str, options: &[String]) -> TypedDecision {
        if options.is_empty() {
            return TypedDecision::Choice {
                selected_index: 0,
                selected_label: String::new(),
                distribution: Vec::new(),
                confidence: 0.0,
                margin: 0.0,
                abstain: true,
            };
        }

        let raw_scores: Vec<f32> = options
            .iter()
            .map(|opt| self.pair_affinity(context, opt))
            .collect();
        let distribution = Calibrator::softmax_calibrate(&raw_scores, self.temperature);
        let (best_idx, best_prob) = distribution
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap_or((0, 0.0));
        let margin = Calibrator::compute_confidence_margin(&distribution);
        let exec_prob = Calibrator::platt_calibrate(raw_scores[best_idx], &self.platt);
        let confidence = (best_prob * exec_prob).clamp(0.0, 1.0);
        let abstain = options.len() >= 2 && margin < self.abstention_margin;

        TypedDecision::Choice {
            selected_index: best_idx,
            selected_label: options[best_idx].clone(),
            distribution,
            confidence,
            margin,
            abstain,
        }
    }

    fn decide_score(&self, context: &str, rubric: &str) -> TypedDecision {
        let raw = self.pair_affinity(context, rubric);
        let value = raw.clamp(0.0, 1.0);
        let confidence = Calibrator::platt_calibrate(raw, &self.platt).clamp(0.0, 1.0);
        TypedDecision::Score { value, confidence }
    }

    fn decide_noul(
        &self,
        context: &str,
        positive_label: &str,
        negative_label: &str,
    ) -> TypedDecision {
        let pos = self.pair_affinity(context, positive_label);
        let neg = self.pair_affinity(context, negative_label);
        let diff = pos - neg;
        let probability = Calibrator::platt_calibrate(0.5 + diff, &self.platt).clamp(0.0, 1.0);
        let abstain = (probability - 0.5).abs() < self.noul_abstain_band;
        TypedDecision::Noul {
            affirmative: probability >= 0.5,
            probability,
            abstain,
        }
    }

    /// Matches spoken target text against visible accessibility-tree UI elements.
    pub fn match_ui_target(&self, spoken: &str, elements: &[UiElementLabel]) -> TypedDecision {
        let visible: Vec<&UiElementLabel> = elements.iter().filter(|e| e.visible).collect();
        if visible.is_empty() {
            return TypedDecision::Choice {
                selected_index: 0,
                selected_label: String::new(),
                distribution: Vec::new(),
                confidence: 0.0,
                margin: 0.0,
                abstain: true,
            };
        }

        let options: Vec<String> = visible
            .iter()
            .map(|e| format!("{} {}", e.role, e.label))
            .collect();
        let raw_scores: Vec<f32> = options
            .iter()
            .map(|opt| self.pair_affinity(spoken, opt))
            .collect();
        let distribution = Calibrator::softmax_calibrate(&raw_scores, self.temperature);
        let (best_idx, best_prob) = distribution
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap_or((0, 0.0));
        let margin = Calibrator::compute_confidence_margin(&distribution);
        let exec_prob = Calibrator::platt_calibrate(raw_scores[best_idx], &self.platt);
        let confidence = (best_prob * exec_prob).clamp(0.0, 1.0);
        let abstain = visible.len() >= 2 && margin < self.abstention_margin;

        TypedDecision::Choice {
            selected_index: best_idx,
            selected_label: visible[best_idx].label.clone(),
            distribution,
            confidence,
            margin,
            abstain,
        }
    }

    fn pair_affinity(&self, query: &str, candidate: &str) -> f32 {
        let q_emb = self.embedder.embed(query);
        let c_emb = self.embedder.embed(candidate);
        let sem = ((q_emb.cosine_similarity(&c_emb) + 1.0) / 2.0).clamp(0.0, 1.0);
        let lex = token_overlap(query, candidate);
        let ngram = char_ngram_overlap(query, candidate, 3);
        (0.40 * sem + 0.40 * lex + 0.20 * ngram).clamp(0.0, 1.0)
    }
}

fn token_overlap(a: &str, b: &str) -> f32 {
    let qa: Vec<String> = a
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect();
    let cb: HashSet<String> = b
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect();
    if qa.is_empty() || cb.is_empty() {
        return 0.0;
    }

    let mut matched = 0.0f32;
    for q in &qa {
        if cb.contains(q) {
            matched += 1.0;
        } else if q.chars().count() >= 4 {
            let stem: String = q.chars().take(4).collect();
            if cb.iter().any(|tok| tok.starts_with(&stem)) {
                matched += 0.65;
            }
        }
    }
    (matched / qa.len() as f32).clamp(0.0, 1.0)
}

fn char_ngram_overlap(a: &str, b: &str, n: usize) -> f32 {
    let na = char_ngrams(a, n);
    let nb = char_ngrams(b, n);
    if na.is_empty() || nb.is_empty() {
        return 0.0;
    }
    let inter = na.intersection(&nb).count() as f32;
    let union = na.union(&nb).count() as f32;
    if union == 0.0 {
        0.0
    } else {
        (inter / union).clamp(0.0, 1.0)
    }
}

fn char_ngrams(text: &str, n: usize) -> HashSet<String> {
    let chars: Vec<char> = text
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    if chars.len() < n {
        return if chars.is_empty() {
            HashSet::new()
        } else {
            let mut set = HashSet::new();
            set.insert(chars.into_iter().collect());
            set
        };
    }
    chars
        .windows(n)
        .map(|w| w.iter().collect::<String>())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice_selects_matching_option_with_calibrated_distribution() {
        let engine = SystemOneEngine::default();
        let q = DecisionQuestion::Choice {
            options: vec![
                "open terminal shell".into(),
                "mute audio volume".into(),
                "take screenshot".into(),
            ],
        };
        match engine.decide("mute speaker volume", &q) {
            TypedDecision::Choice {
                selected_index,
                selected_label,
                distribution,
                confidence,
                margin,
                abstain,
            } => {
                assert_eq!(selected_index, 1);
                assert_eq!(selected_label, "mute audio volume");
                let sum: f32 = distribution.iter().sum();
                assert!((sum - 1.0).abs() < 1e-4);
                assert!(confidence > 0.0 && confidence <= 1.0);
                assert!(margin > 0.15);
                assert!(!abstain);
            }
            other => panic!("expected Choice, got {:?}", other),
        }
    }

    #[test]
    fn choice_abstains_when_options_tie_within_margin() {
        let engine = SystemOneEngine::new(0.2, 0.25);
        let q = DecisionQuestion::Choice {
            options: vec!["open settings panel".into(), "open settings menu".into()],
        };
        match engine.decide("open settings", &q) {
            TypedDecision::Choice {
                abstain, margin, ..
            } => {
                assert!(margin < 0.25);
                assert!(abstain);
            }
            other => panic!("expected Choice, got {:?}", other),
        }
    }

    #[test]
    fn score_and_noul_decisions_are_bounded() {
        let engine = SystemOneEngine::default();
        match engine.decide(
            "delete production database permanently",
            &DecisionQuestion::Score {
                rubric: "delete database destructive risk".into(),
            },
        ) {
            TypedDecision::Score { value, confidence } => {
                assert!(value > 0.4 && value <= 1.0);
                assert!(confidence > 0.0 && confidence <= 1.0);
            }
            other => panic!("expected Score, got {:?}", other),
        }

        match engine.decide(
            "yes approve confirmation",
            &DecisionQuestion::Noul {
                positive_label: "yes approve confirm".into(),
                negative_label: "no cancel deny".into(),
            },
        ) {
            TypedDecision::Noul {
                affirmative,
                probability,
                abstain,
            } => {
                assert!(affirmative);
                assert!(probability > 0.5);
                assert!(!abstain);
            }
            other => panic!("expected Noul, got {:?}", other),
        }
    }

    #[test]
    fn match_ui_target_filters_hidden_elements_and_matches_visible_label() {
        let engine = SystemOneEngine::default();
        let elements = vec![
            UiElementLabel {
                id: "hidden-save".into(),
                role: "button".into(),
                label: "Save Changes".into(),
                visible: false,
            },
            UiElementLabel {
                id: "visible-cancel".into(),
                role: "button".into(),
                label: "Cancel".into(),
                visible: true,
            },
            UiElementLabel {
                id: "visible-save".into(),
                role: "button".into(),
                label: "Save Document".into(),
                visible: true,
            },
        ];

        match engine.match_ui_target("click save document button", &elements) {
            TypedDecision::Choice {
                selected_index,
                selected_label,
                distribution,
                abstain,
                ..
            } => {
                assert_eq!(distribution.len(), 2);
                assert_eq!(selected_index, 1);
                assert_eq!(selected_label, "Save Document");
                assert!(!abstain);
            }
            other => panic!("expected Choice, got {:?}", other),
        }
    }
}
