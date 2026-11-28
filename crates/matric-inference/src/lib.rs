//! # matric-inference
//!
//! LLM inference backend abstraction for matric-memory.
//!
//! This crate provides:
//! - Pluggable inference backend trait
//! - Ollama implementation (default)
//! - OpenAI-compatible implementation (optional, feature `openai`)
//! - Model-specific configuration for thinking models
//! - Model performance profiles and registry
//! - Model capability flags for knowledge management tasks
//! - Thinking model detection and response parsing
//! - Model restriction and validation
//! - Vision backend for image description
//! - Transcription backend for audio-to-text
//!
//! # Feature Flags
//!
//! - `ollama` (default): Enable Ollama backend
//! - `openai`: Enable OpenAI-compatible backend
//!
//! # Example
//!
//! ```rust,no_run
//! use matric_inference::OllamaBackend;
//! use matric_core::EmbeddingBackend;
//!
//! #[tokio::main]
//! async fn main() {
//!     let backend = OllamaBackend::from_env();
//!     let texts = vec!["Hello".to_string()];
//!     let embeddings = backend.embed_texts(&texts).await.unwrap();
//! }
//! ```

pub mod capabilities;
pub mod chat_catalog;
pub mod chat_context;
pub mod chat_ollama_cache;
pub mod circuit_breaker;
pub mod config;
pub mod destination_policy;
mod diagnostics;
pub mod diarization;
pub mod discovery;
pub mod embedding_models;
pub mod eval;
pub mod few_shot;
pub mod gliner;
pub mod hardware;
pub mod latency;
pub mod link_types;
pub mod model_config;
pub mod profiles;
pub mod provider;
pub mod provider_profiles;
pub mod refinement;
pub mod retry;
pub mod selector;
pub mod thinking;
pub mod transcription;
pub mod vision;

#[cfg(feature = "ollama")]
pub mod ollama;

#[cfg(feature = "openai")]
pub mod openai;

// Mock inference backend for testing
#[cfg(test)]
pub mod mock;

// Re-export core types
pub use matric_core::*;

#[cfg(feature = "ollama")]
pub use ollama::OllamaBackend;

#[cfg(feature = "openai")]
pub use openai::{OpenAIBackend, OpenAIConfig};

pub use capabilities::{
    known_model_capabilities, Capability, CapabilityRating, ModelCapabilities, QualityTier,
};
pub use chat_context::{
    ContextWindowConfig, ContextWindowSource, ProviderContextReport, ProviderModelEntry,
    ResolvedContextWindow, DEFAULT_CHAT_CONTEXT_WINDOW,
};
pub use circuit_breaker::{CircuitBreaker, CircuitBreakerConfig, CircuitState};
pub use destination_policy::{
    ApprovedDestination, DestinationPolicyError, DestinationProfile, DestinationSource,
    OutboundDestinationPolicy,
};
pub use diarization::{
    align_speakers, DiarizationBackend, DiarizationResult, DiarizationSegment, PyAnnoteBackend,
};
pub use discovery::{
    ConfigRecommendation, DiscoveredModel, DiscoveryError, DiscoveryResult, ModelDiscovery,
};
pub use embedding_models::{EmbeddingModelProfile, EmbeddingModelRegistry, EmbeddingSymmetry};
pub use eval::{
    content_revision_suite, cosine_similarity, evaluate_semantic, evaluate_title,
    semantic_similarity_suite, title_generation_suite, EvalReport, EvalResult, EvalSummary,
    RevisionTestCase, SemanticTestCase, TitleTestCase,
};
pub use few_shot::{
    default_revision_examples, default_title_examples, ExampleType, FewShotConfig, FewShotExample,
    FewShotPromptBuilder, SelectionStrategy,
};
pub use gliner::{GlinerBackend, NerBackend, NerEntity, NerResult};
pub use hardware::{
    cloud_comparisons, tier_model_recommendations, tier_quality_expectations, CloudComparison,
    HardwareTier, ModelRecommendation, OllamaSettings, SystemCapabilities, TierQualityExpectations,
};
pub use latency::{
    BatchEmbeddingConfig, ChunkingStrategy, ContextConfig, ContextOptimizer, LatencyOptimization,
    LatencyStats, LatencyTracker,
};
pub use link_types::{
    link_classification_prompt, parse_link_type, LinkClassification, SemanticLinkType,
};
pub use model_config::{
    is_model_restricted, validate_model, ModelRestriction, ModelValidationError, RestrictionType,
};
pub use profiles::{ModelProfile, ModelRegistry, TaskRequirements, ThinkingType};
pub use provider::{
    ParsedSlug, ProviderCapability, ProviderConfig, ProviderHealth, ProviderRegistry,
    ResolvedEmbeddingBackend,
};
pub use provider_profiles::{
    iter as provider_profiles_iter, lookup as lookup_provider_profile,
    resolve_extra_headers as resolve_provider_extra_headers, resolve_header_value,
    with_capability as provider_profiles_with_capability, BackendKind, ProfileEnvVars,
    ProfileHeaderSource, ProviderProfile, DEFAULT_PROFILE_ID, LLAMACPP_PROFILE, OLLAMA_PROFILE,
    OPENAI_PROFILE, OPENROUTER_PROFILE, PROVIDER_PROFILES,
};
pub use refinement::{
    parse_quality_score, parse_react_response, react_revision_prompt, refine_with_critique_prompt,
    reflexion_prompt, self_critique_prompt, Episode, EpisodeOutcome, ReActStep, ReActTrace,
    RefineIteration, ReflexionMemory, SelfRefineConfig, SelfRefineResult,
};
pub use retry::{with_retry, RetryConfig};
pub use selector::{KmOperation, ModelSelection, ModelSelector, RecommendedConfig};
pub use thinking::{detect_thinking_type, parse_thinking_response, ThinkingResponse};
pub use transcription::{
    TranscriptionBackend, TranscriptionResult, TranscriptionSegment, WhisperBackend, WordTimestamp,
};
pub use vision::{OllamaVisionBackend, VisionBackend};
