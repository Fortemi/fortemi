//! Hybrid search combining FTS and semantic vector search.
//!
//! Supports multilingual search via:
//! - Script detection for automatic search strategy selection
//! - Language hints for explicit routing
//! - Trigram/bigram fallback for CJK, emoji, and symbols

use std::fmt;
use std::time::Instant;

use async_trait::async_trait;
use pgvector::Vector;
use tracing::{debug, info, instrument};
use uuid::Uuid;

use matric_core::{EmbeddingRepository, Result, SearchHit, StrictFilter, StrictTagFilter};
use matric_db::Database;

use crate::deduplication::{
    deduplicate_search_results, deduplicate_search_results_in_order, DeduplicationConfig,
    EnhancedSearchHit,
};
use crate::fts_flags::FtsFeatureFlags;
use crate::mmr::mmr_rerank;
use crate::rrf::rrf_fuse;
use crate::script_detection::{detect_script, DetectedScript};

/// Minimum raw cosine similarity for semantic results to enter RRF fusion.
///
/// Minimum cosine similarity for semantic results when FTS also has matches.
/// When FTS confirms keyword relevance, we can accept weaker semantic matches
/// since the combined signal is still useful.
const MIN_SEMANTIC_SIMILARITY: f32 = 0.3;

/// Stricter threshold when FTS returns zero results (semantic-only mode).
/// Without FTS confirmation, semantic matches must be strong to avoid returning
/// noise for nonsense queries. In small corpora, embedding models produce
/// cosine similarity 0.3-0.5 even for completely unrelated text because all
/// vectors occupy a similar region of the embedding manifold.
const MIN_SEMANTIC_SIMILARITY_NO_FTS: f32 = 0.55;

fn telemetry_text_len(value: &str) -> usize {
    value.chars().count()
}

fn search_query_telemetry_class(query: &str) -> &'static str {
    if query.is_empty() {
        "empty"
    } else if query.chars().any(char::is_control) {
        "contains_control"
    } else {
        "present"
    }
}

/// Configuration for hybrid search.
#[derive(Clone)]
pub struct HybridSearchConfig {
    /// Weight for FTS results (0.0 to 1.0)
    pub fts_weight: f32,
    /// Weight for semantic results (0.0 to 1.0)
    pub semantic_weight: f32,
    /// Whether to exclude archived notes
    pub exclude_archived: bool,
    /// Minimum score threshold (0.0 to 1.0)
    pub min_score: f32,
    /// Optional embedding set to search within (None = default/all embeddings)
    pub embedding_set_id: Option<Uuid>,
    /// Deduplication configuration for handling chunked documents
    pub deduplication: DeduplicationConfig,
    /// Strict tag filter for precise taxonomy-based filtering (legacy - prefer unified_filter)
    pub strict_filter: Option<StrictTagFilter>,
    /// Unified strict filter for multi-dimensional filtering.
    /// When set, takes precedence over strict_filter for FTS.
    pub unified_filter: Option<StrictFilter>,
    /// Validated indexed metadata predicates, applied before candidate ranking.
    pub metadata_predicates: Option<matric_core::metadata_search::MetadataPredicates>,
    /// Optional ISO 639-1 language hint (e.g., "en", "zh", "ja", "de")
    pub lang_hint: Option<String>,
    /// Optional script hint (e.g., "latin", "han", "cyrillic")
    pub script_hint: Option<String>,
    /// Feature flags for multilingual search (controls which features are enabled)
    pub fts_flags: FtsFeatureFlags,
    /// MMR diversity weight (0.0 = pure relevance, 1.0 = max diversity).
    /// When None or 0.0, MMR re-ranking is skipped.
    pub diversity: Option<f32>,
    /// Adaptive lexical query policy; explicit syntax always takes precedence.
    pub query_policy: crate::query_policy::QueryPolicyConfig,
}

impl fmt::Debug for HybridSearchConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HybridSearchConfig")
            .field("fts_weight", &self.fts_weight)
            .field("semantic_weight", &self.semantic_weight)
            .field("exclude_archived", &self.exclude_archived)
            .field("min_score", &self.min_score)
            .field("embedding_set_id_set", &self.embedding_set_id.is_some())
            .field(
                "deduplication_deduplicate_chains",
                &self.deduplication.deduplicate_chains,
            )
            .field(
                "deduplication_expand_chains",
                &self.deduplication.expand_chains,
            )
            .field("strict_filter_set", &self.strict_filter.is_some())
            .field("unified_filter_set", &self.unified_filter.is_some())
            .field("metadata_predicates", &self.metadata_predicates)
            .field("lang_hint_len", &self.lang_hint.as_ref().map(String::len))
            .field(
                "script_hint_len",
                &self.script_hint.as_ref().map(String::len),
            )
            .field(
                "fts_flags_websearch_to_tsquery",
                &self.fts_flags.websearch_to_tsquery,
            )
            .field(
                "fts_flags_trigram_fallback",
                &self.fts_flags.trigram_fallback,
            )
            .field("fts_flags_bigram_cjk", &self.fts_flags.bigram_cjk)
            .field(
                "fts_flags_script_detection",
                &self.fts_flags.script_detection,
            )
            .field(
                "fts_flags_multilingual_configs",
                &self.fts_flags.multilingual_configs,
            )
            .field("diversity", &self.diversity)
            .finish()
    }
}

impl Default for HybridSearchConfig {
    fn default() -> Self {
        Self {
            fts_weight: 0.5,
            semantic_weight: 0.5,
            exclude_archived: true,
            min_score: 0.0,
            embedding_set_id: None,
            deduplication: DeduplicationConfig::default(),
            strict_filter: None,
            unified_filter: None,
            metadata_predicates: None,
            lang_hint: None,
            script_hint: None,
            fts_flags: FtsFeatureFlags::default(),
            diversity: None,
            query_policy: crate::query_policy::QueryPolicyConfig::from_env(),
        }
    }
}

impl HybridSearchConfig {
    /// Create a new config with custom weights.
    pub fn with_weights(fts_weight: f32, semantic_weight: f32) -> Self {
        Self {
            fts_weight,
            semantic_weight,
            ..Default::default()
        }
    }

    /// Create a config for FTS-only search.
    pub fn fts_only() -> Self {
        Self {
            fts_weight: 1.0,
            semantic_weight: 0.0,
            ..Default::default()
        }
    }

    /// Create a config for semantic-only search.
    pub fn semantic_only() -> Self {
        Self {
            fts_weight: 0.0,
            semantic_weight: 1.0,
            ..Default::default()
        }
    }

    /// Set minimum score threshold.
    pub fn with_min_score(mut self, min_score: f32) -> Self {
        self.min_score = min_score;
        self
    }

    /// Set whether to exclude archived notes.
    pub fn with_exclude_archived(mut self, exclude: bool) -> Self {
        self.exclude_archived = exclude;
        self
    }

    /// Set embedding set to search within.
    pub fn with_embedding_set(mut self, set_id: Uuid) -> Self {
        self.embedding_set_id = Some(set_id);
        self
    }

    /// Set deduplication configuration.
    pub fn with_deduplication(mut self, config: DeduplicationConfig) -> Self {
        self.deduplication = config;
        self
    }

    /// Enable deduplication (on by default).
    pub fn with_deduplication_enabled(mut self, enabled: bool) -> Self {
        self.deduplication.deduplicate_chains = enabled;
        self
    }

    /// Enable chain expansion.
    pub fn with_chain_expansion(mut self, expand: bool) -> Self {
        self.deduplication.expand_chains = expand;
        self
    }

    /// Set strict tag filter for taxonomy-based filtering.
    pub fn with_strict_filter(mut self, filter: StrictTagFilter) -> Self {
        self.strict_filter = Some(filter);
        self
    }

    /// Set unified strict filter for multi-dimensional filtering.
    /// This takes precedence over strict_filter when both are set.
    pub fn with_unified_filter(mut self, filter: StrictFilter) -> Self {
        self.unified_filter = Some(filter);
        self
    }

    /// Set ISO 639-1 language hint (e.g., "en", "zh", "ja", "de").
    /// Overrides automatic script detection.
    pub fn with_lang_hint(mut self, lang: impl Into<String>) -> Self {
        self.lang_hint = Some(lang.into());
        self
    }

    /// Set script hint (e.g., "latin", "han", "cyrillic").
    /// Overrides automatic script detection.
    pub fn with_script_hint(mut self, script: impl Into<String>) -> Self {
        self.script_hint = Some(script.into());
        self
    }

    /// Set feature flags for multilingual search.
    pub fn with_fts_flags(mut self, flags: FtsFeatureFlags) -> Self {
        self.fts_flags = flags;
        self
    }

    /// Set MMR diversity weight (0.0 = pure relevance, 1.0 = max diversity).
    pub fn with_diversity(mut self, diversity: f32) -> Self {
        self.diversity = Some(diversity.clamp(0.0, 1.0));
        self
    }
}

/// Trait for hybrid search operations.
#[async_trait]
pub trait HybridSearch: Send + Sync {
    /// Perform hybrid search with text query and optional embedding.
    /// Returns enhanced search results with deduplication and chain info.
    async fn search(
        &self,
        query: &str,
        query_embedding: Option<&Vector>,
        limit: i64,
        config: &HybridSearchConfig,
    ) -> Result<Vec<EnhancedSearchHit>>;

    /// Perform filtered hybrid search.
    /// Returns enhanced search results with deduplication and chain info.
    async fn search_filtered(
        &self,
        query: &str,
        query_embedding: Option<&Vector>,
        filters: &str,
        limit: i64,
        config: &HybridSearchConfig,
    ) -> Result<Vec<EnhancedSearchHit>>;

    /// Find similar notes by embedding only.
    async fn find_similar(
        &self,
        query_embedding: &Vector,
        limit: i64,
        exclude_archived: bool,
    ) -> Result<Vec<SearchHit>>;

    /// Find similar notes within a specific embedding set.
    async fn find_similar_in_set(
        &self,
        query_embedding: &Vector,
        embedding_set_id: Uuid,
        limit: i64,
        exclude_archived: bool,
    ) -> Result<Vec<SearchHit>>;

    /// Search by keyword (FTS only).
    async fn search_by_keyword(&self, term: &str, limit: i64) -> Result<Vec<Uuid>>;
}

/// Search strategy based on script detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchStrategy {
    /// Standard FTS with matric_english (default for Latin)
    FtsEnglish,
    /// Simple FTS without stemming (for unknown languages)
    FtsSimple,
    /// Trigram-based search (for emoji, symbols, fallback)
    Trigram,
    /// Bigram-based search (optimized for CJK)
    Bigram,
    /// Combined CJK strategy (bigram if available, else trigram)
    Cjk,
}

/// Metadata about the search operation.
#[derive(Debug, Clone)]
pub struct SearchMetadata {
    /// Detected script of the query
    pub detected_script: DetectedScript,
    /// Search strategy used
    pub strategy: SearchStrategy,
    /// FTS configuration used (if applicable)
    pub fts_config: Option<String>,
    /// Number of FTS hits
    pub fts_hits: usize,
    /// Number of semantic hits
    pub semantic_hits: usize,
    /// Total search time in milliseconds
    pub search_time_ms: u64,
}

/// Hybrid search engine implementation.
pub struct HybridSearchEngine {
    db: Database,
    or_reruns: std::sync::atomic::AtomicU64,
}

impl HybridSearchEngine {
    /// Execute retrieval and reranking entirely on the caller's authorized
    /// tenant/archive connection, with identical candidate scope in every mode.
    #[instrument(skip_all, fields(
        subsystem = "search",
        component = "hybrid_search",
        op = "search_on_connection",
        query_len = telemetry_text_len(query),
        query_class = %search_query_telemetry_class(query),
        limit,
        fts_weight = config.fts_weight,
        semantic_weight = config.semantic_weight,
    ))]
    pub async fn search_on_connection(
        &self,
        connection: &mut sqlx::PgConnection,
        query: &str,
        query_embedding: Option<&Vector>,
        filters: &str,
        limit: i64,
        config: &HybridSearchConfig,
    ) -> Result<Vec<EnhancedSearchHit>> {
        use matric_db::search_candidates::{
            classify_lexical_matches, lexical_compiled_on_connection, normalize_expression,
            normalize_query, query_terms, vector_on_connection, LexicalStrategy,
            SearchCandidateScope,
        };
        let start = Instant::now();
        if !(0..=1000).contains(&limit) {
            return Err(matric_core::Error::InvalidInput(
                "search limit must be between 0 and 1000".into(),
            ));
        }
        if limit == 0 {
            return Ok(Vec::new());
        }
        let parsed = matric_db::search_query::ParsedQuery::parse(query)?;
        let mut scope = SearchCandidateScope {
            metadata: config.metadata_predicates.clone(),
            strict: config.strict_filter.clone(),
            unified: config.unified_filter.clone(),
            legacy_filters: filters.to_string(),
            embedding_set_id: config.embedding_set_id,
            exclude_archived: config.exclude_archived,
            lexical_constraint: None,
            admission: None,
            admission_cap: None,
        };
        let (strategy, detected_script) = Self::select_strategy(query, config);
        debug!(
            ?detected_script,
            ?strategy,
            "Selected search strategy based on script detection"
        );
        let mut strategy = match strategy {
            SearchStrategy::FtsEnglish => LexicalStrategy::English,
            SearchStrategy::FtsSimple => LexicalStrategy::Simple,
            SearchStrategy::Trigram => LexicalStrategy::Trigram,
            SearchStrategy::Bigram | SearchStrategy::Cjk => LexicalStrategy::Bigram,
        };
        if parsed.explicit
            && !matches!(strategy, LexicalStrategy::English | LexicalStrategy::Simple)
        {
            strategy = LexicalStrategy::Simple;
        }
        let lexical_policy = matches!(strategy, LexicalStrategy::English | LexicalStrategy::Simple);
        let analysis_start = Instant::now();
        let strict_query = if parsed.explicit {
            let expression = normalize_expression(connection, &parsed, strategy).await?;
            let compiled = expression.tsquery()?;
            scope.lexical_constraint = Some((expression, strategy));
            compiled
        } else if lexical_policy {
            normalize_query(connection, &parsed.tsquery()?, strategy).await?
        } else {
            query.to_string()
        };
        let terms = if lexical_policy && !parsed.explicit {
            query_terms(connection, query, strategy)
                .await?
                .iter()
                .map(|term| matric_db::search_query::quote_term(term))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let analysis_ms = analysis_start.elapsed().as_millis() as u64;
        let candidate_limit = config.query_policy.bounded_limit(limit);
        let mut exact_ms = 0_u64;
        let mut or_rerun_ms = 0_u64;
        let mut or_rerun = "not_needed";
        let mut exact_hits = 0_usize;
        let mut decision = crate::query_policy::QueryPolicyConfig {
            enabled: false,
            ..config.query_policy.clone()
        }
        .decide(parsed.explicit, terms.len(), 0);
        let mut lists = Vec::new();
        let mut fts_count = 0;
        let mut semantic_count = 0;
        if config.fts_weight > 0.0 && !query.trim().is_empty() {
            let fts_start = Instant::now();
            let reranked = query_embedding.is_some()
                && (config.semantic_weight > 0.0 || config.diversity.unwrap_or(0.0) > 0.0);
            // Strict SQL returns unique notes in rank order. Without another
            // ranker, a full page needs neither extra evidence nor an OR rerun.
            // Keep the larger reservoir for expansion when the page is short.
            let strict_limit = if reranked {
                candidate_limit
            } else {
                limit.min(candidate_limit)
            };
            let strict_hits = lexical_compiled_on_connection(
                connection,
                &strict_query,
                strict_limit,
                strategy,
                &scope,
            )
            .await?;
            exact_ms = fts_start.elapsed().as_millis() as u64;
            exact_hits = strict_hits.len();
            decision = config
                .query_policy
                .decide(parsed.explicit, terms.len(), strict_hits.len());
            // The OR rerun only appends lower-tiered partial matches; with enough
            // exact (full) hits to fill the page of a lexical-only search it cannot
            // change the result, so skip it. A fused semantic list or MMR re-ranks
            // across lists, so the rerun is kept there.
            let hits = if decision.policy == "minimum_should_match"
                && !config
                    .query_policy
                    .skips_expansion(strict_hits.len(), limit, reranked)
            {
                let or_start = Instant::now();
                or_rerun = "ran";
                self.or_reruns
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let expanded = lexical_compiled_on_connection(
                    connection,
                    &terms.join(" | "),
                    candidate_limit,
                    strategy,
                    &scope,
                )
                .await?;
                // Preserve the strict reservoir even if OR scoring fills the expansion cap.
                let mut hits = strict_hits;
                let mut seen = hits
                    .iter()
                    .map(|h| h.note_id)
                    .collect::<std::collections::HashSet<_>>();
                hits.extend(expanded.into_iter().filter(|h| seen.insert(h.note_id)));
                or_rerun_ms = or_start.elapsed().as_millis() as u64;
                hits
            } else {
                if decision.policy == "minimum_should_match" {
                    or_rerun = "skipped_enough_exact_hits";
                }
                strict_hits
            };
            fts_count = hits.len();
            debug!(
                fts_hits = fts_count,
                ?strategy,
                duration_ms = fts_start.elapsed().as_millis() as u64,
                "FTS retrieval complete"
            );
            if !hits.is_empty() {
                lists.push(Self::apply_weights(hits, config.fts_weight));
            }
        }
        if config.semantic_weight > 0.0 {
            if let Some(vector) = query_embedding {
                let sem_start = Instant::now();
                let threshold = if fts_count == 0 {
                    MIN_SEMANTIC_SIMILARITY_NO_FTS
                } else {
                    MIN_SEMANTIC_SIMILARITY
                };
                let hits = vector_on_connection(connection, vector, candidate_limit, &scope)
                    .await?
                    .into_iter()
                    .filter(|hit| hit.score >= threshold)
                    .collect::<Vec<_>>();
                semantic_count = hits.len();
                debug!(semantic_hits = semantic_count, threshold = %threshold, fts_gate = fts_count == 0, duration_ms = sem_start.elapsed().as_millis() as u64, "Semantic retrieval complete");
                if !hits.is_empty() {
                    lists.push(Self::apply_weights(hits, config.semantic_weight));
                }
            }
        }
        let fusion_start = Instant::now();
        // Strict lexical hits already satisfied the same unit predicate in SQL.
        // Only an expanded or semantic list can introduce partial matches.
        let strict_only = semantic_count == 0 && fts_count == exact_hits;
        let classify_start = Instant::now();
        let mut classify_ids = 0;
        let matches = if lexical_policy && !parsed.explicit && !strict_only {
            let ids = lists
                .iter()
                .flatten()
                .map(|h| h.note_id)
                .collect::<Vec<_>>();
            classify_ids = ids.len();
            classify_lexical_matches(connection, &ids, &strict_query, &terms, strategy).await?
        } else {
            Vec::new()
        };
        let classify_ms = classify_start.elapsed().as_millis() as u64;
        let full_ids = matches
            .iter()
            .filter(|(_, full, _)| *full)
            .map(|(id, _, _)| *id)
            .collect::<std::collections::HashSet<_>>();
        if !strict_only && decision.policy == "minimum_should_match" && config.fts_weight > 0.0 {
            let eligible = matches
                .iter()
                .filter(|(_, full, count)| *full || *count >= decision.required_terms as i64)
                .map(|(id, _, _)| *id)
                .collect::<std::collections::HashSet<_>>();
            for list in &mut lists {
                list.retain(|h| eligible.contains(&h.note_id));
            }
        }
        let fusion_stage_start = Instant::now();
        let mut results = rrf_fuse(lists, candidate_limit as usize * 3);
        debug!(
            fusion_method = "rrf",
            result_count = results.len(),
            duration_ms = fusion_start.elapsed().as_millis() as u64,
            "Fusion complete"
        );
        let diversity = config.diversity.unwrap_or(0.0);
        let mut mmr_applied = false;
        if diversity > 0.0 {
            if let Some(vector) = query_embedding {
                let mmr_start = Instant::now();
                use sqlx::Row;
                let ids = results.iter().map(|h| h.note_id).collect::<Vec<_>>();
                // The set and transaction remain pinned during MMR lookup; no
                // second pool checkout or cross-set vector can affect ranking.
                // Same vector-kind rule as candidate retrieval (#1217); profiles only from the
                // resolved set, so unscoped searches never borrow another external set's profile.
                let sql = format!(
                    "SELECT DISTINCT ON (e.note_id) e.note_id, e.vector FROM embedding e JOIN note n ON n.id = e.note_id AND n.tenant_id = e.tenant_id WHERE e.note_id = ANY($1) AND ($2::uuid IS NULL OR e.embedding_set_id = $2) AND n.deleted_at IS NULL AND {} AND (e.vector_kind = 'body_chunk' OR e.embedding_set_id = COALESCE($2::uuid, get_default_embedding_set_id())) AND e.vector IS NOT NULL ORDER BY e.note_id, e.id",
                    matric_db::searchable_vector_predicate("e", "embedding_set")
                );
                let rows = sqlx::query(&sql)
                    .bind(&ids)
                    .bind(config.embedding_set_id)
                    .fetch_all(&mut *connection)
                    .await?;
                let vectors = rows.into_iter().map(|row| Ok((row.try_get("note_id")?, row.try_get("vector")?)))
                    .collect::<std::result::Result<std::collections::HashMap<Uuid, Vector>, sqlx::Error>>()?;
                results = mmr_rerank(
                    results,
                    &vectors,
                    vector,
                    diversity,
                    candidate_limit as usize * 3,
                );
                mmr_applied = true;
                debug!(diversity = %diversity, vectors_fetched = vectors.len(), result_count = results.len(), duration_ms = mmr_start.elapsed().as_millis() as u64, "MMR diversity re-ranking complete");
            }
        }
        if config.min_score > 0.0 {
            results.retain(|hit| hit.score >= config.min_score);
        }
        // A score re-sort here would discard the MMR ordering (#1219).
        let mut results = if mmr_applied {
            deduplicate_search_results_in_order(results, &config.deduplication)
        } else {
            deduplicate_search_results(results, &config.deduplication)
        };
        // Stable partition after every rank-changing step. Within each tier,
        // retain fused/MMR order, including the UUID tie break from fusion.
        if !strict_only && lexical_policy && !parsed.explicit && config.fts_weight > 0.0 {
            results.sort_by_key(|hit| !full_ids.contains(&hit.hit.note_id));
        }
        results.truncate(limit as usize);
        let match_tiers = results
            .iter()
            .map(|hit| {
                if parsed.explicit || strict_only || full_ids.contains(&hit.hit.note_id) {
                    "full"
                } else {
                    "partial"
                }
            })
            .collect::<Vec<_>>();
        debug!(
            policy = decision.policy,
            trigger = decision.trigger,
            required_terms = decision.required_terms,
            analyzed_terms = terms.len(),
            candidate_limit,
            ?match_tiers,
            "Lexical query policy diagnostics"
        );
        // Per-stage timings and counts only: never the query text or terms.
        info!(
            admission_path = matric_db::fts_admission::active_path().as_str(),
            analysis_ms,
            exact_ms,
            exact_hits,
            or_rerun,
            or_rerun_ms,
            classify_ms,
            classify_ids,
            fusion_ms = fusion_stage_start.elapsed().as_millis() as u64,
            fts_hits = fts_count,
            semantic_hits = semantic_count,
            result_count = results.len(),
            "Hybrid search stage timings"
        );
        info!(
            fts_hits = fts_count,
            semantic_hits = semantic_count,
            result_count = results.len(),
            duration_ms = start.elapsed().as_millis() as u64,
            "Hybrid search completed"
        );
        Ok(results)
    }

    /// Create a new hybrid search engine.
    pub fn new(db: Database) -> Self {
        Self {
            db,
            or_reruns: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// How many times this engine executed the OR/minimum-should-match rerun.
    #[doc(hidden)]
    pub fn or_rerun_count(&self) -> u64 {
        self.or_reruns.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Get a reference to the underlying database.
    pub fn db(&self) -> &Database {
        &self.db
    }

    /// Apply score weighting to search results.
    fn apply_weights(hits: Vec<SearchHit>, weight: f32) -> Vec<SearchHit> {
        hits.into_iter()
            .map(|mut hit| {
                hit.score *= weight;
                hit
            })
            .collect()
    }

    /// Select search strategy based on query script and feature flags.
    fn select_strategy(
        query: &str,
        config: &HybridSearchConfig,
    ) -> (SearchStrategy, DetectedScript) {
        // Check if script detection is enabled
        if !config.fts_flags.script_detection {
            return (SearchStrategy::FtsEnglish, DetectedScript::Latin);
        }

        // Script hint takes priority
        if let Some(ref script) = config.script_hint {
            let detected = match script.to_lowercase().as_str() {
                "han" | "cjk" | "chinese" | "japanese" | "korean" => DetectedScript::Cjk,
                "cyrillic" | "russian" => DetectedScript::Cyrillic,
                "arabic" => DetectedScript::Arabic,
                "latin" | "english" => DetectedScript::Latin,
                _ => detect_script(query).primary,
            };
            return (Self::strategy_for_script(&detected, config), detected);
        }

        // Language hint
        if let Some(ref lang) = config.lang_hint {
            let detected = match lang.to_lowercase().as_str() {
                "zh" | "ja" | "ko" => DetectedScript::Cjk,
                "ru" => DetectedScript::Cyrillic,
                "ar" => DetectedScript::Arabic,
                "en" | "de" | "fr" | "es" | "pt" => DetectedScript::Latin,
                _ => detect_script(query).primary,
            };
            return (Self::strategy_for_script(&detected, config), detected);
        }

        // Auto-detect script
        let detection = detect_script(query);
        let strategy = Self::strategy_for_script(&detection.primary, config);
        (strategy, detection.primary)
    }

    /// Get search strategy for a detected script.
    fn strategy_for_script(script: &DetectedScript, config: &HybridSearchConfig) -> SearchStrategy {
        match script {
            DetectedScript::Latin => SearchStrategy::FtsEnglish,
            DetectedScript::Cjk => {
                if config.fts_flags.bigram_cjk {
                    SearchStrategy::Bigram
                } else if config.fts_flags.trigram_fallback {
                    SearchStrategy::Cjk
                } else {
                    SearchStrategy::FtsSimple
                }
            }
            DetectedScript::Emoji | DetectedScript::Symbol => {
                // Emoji and math symbols require trigram search - FTS doesn't tokenize them
                if config.fts_flags.trigram_fallback {
                    SearchStrategy::Trigram
                } else {
                    SearchStrategy::FtsSimple
                }
            }
            DetectedScript::Cyrillic
            | DetectedScript::Arabic
            | DetectedScript::Greek
            | DetectedScript::Hebrew
            | DetectedScript::Devanagari
            | DetectedScript::Thai => {
                // TODO: When multilingual_configs is true, could select language-specific config
                // based on detected script (e.g., matric_russian for Cyrillic)
                SearchStrategy::FtsSimple
            }
            DetectedScript::Mixed => {
                // For mixed scripts, use trigram if available for best coverage
                if config.fts_flags.trigram_fallback {
                    SearchStrategy::Trigram
                } else {
                    SearchStrategy::FtsSimple
                }
            }
            DetectedScript::Unknown => SearchStrategy::FtsSimple,
        }
    }
}

#[async_trait]
impl HybridSearch for HybridSearchEngine {
    #[instrument(skip(self, query, query_embedding, config), fields(
        subsystem = "search",
        component = "hybrid_search",
        op = "search",
        query_len = telemetry_text_len(query),
        query_class = %search_query_telemetry_class(query),
        fts_weight = config.fts_weight,
        semantic_weight = config.semantic_weight,
    ))]
    async fn search(
        &self,
        query: &str,
        query_embedding: Option<&Vector>,
        limit: i64,
        config: &HybridSearchConfig,
    ) -> Result<Vec<EnhancedSearchHit>> {
        let mut tx = self.db.pool.begin().await?;
        let results = self
            .search_on_connection(&mut tx, query, query_embedding, "", limit, config)
            .await?;
        tx.commit().await?;
        Ok(results)
    }

    #[instrument(skip(self, query, query_embedding, filters, config), fields(
        subsystem = "search",
        component = "hybrid_search",
        op = "search_filtered",
        query_len = telemetry_text_len(query),
        query_class = %search_query_telemetry_class(query),
    ))]
    async fn search_filtered(
        &self,
        query: &str,
        query_embedding: Option<&Vector>,
        filters: &str,
        limit: i64,
        config: &HybridSearchConfig,
    ) -> Result<Vec<EnhancedSearchHit>> {
        let mut tx = self.db.pool.begin().await?;
        let results = self
            .search_on_connection(&mut tx, query, query_embedding, filters, limit, config)
            .await?;
        tx.commit().await?;
        Ok(results)
    }

    async fn find_similar(
        &self,
        query_embedding: &Vector,
        limit: i64,
        exclude_archived: bool,
    ) -> Result<Vec<SearchHit>> {
        self.db
            .embeddings
            .find_similar(query_embedding, limit, exclude_archived)
            .await
    }

    async fn find_similar_in_set(
        &self,
        query_embedding: &Vector,
        embedding_set_id: Uuid,
        limit: i64,
        exclude_archived: bool,
    ) -> Result<Vec<SearchHit>> {
        self.db
            .embeddings
            .find_similar_in_set(query_embedding, embedding_set_id, limit, exclude_archived)
            .await
    }

    async fn search_by_keyword(&self, term: &str, limit: i64) -> Result<Vec<Uuid>> {
        self.db.search.search_by_keyword(term, limit).await
    }
}

/// Builder for creating hybrid search requests.
#[derive(Clone)]
pub struct SearchRequest {
    query: String,
    embedding: Option<Vector>,
    filters: Option<String>,
    limit: i64,
    pub config: HybridSearchConfig,
    /// Filter: notes created after this timestamp
    created_after: Option<chrono::DateTime<chrono::Utc>>,
    /// Filter: notes created before this timestamp
    created_before: Option<chrono::DateTime<chrono::Utc>>,
    /// Filter: notes updated after this timestamp
    updated_after: Option<chrono::DateTime<chrono::Utc>>,
    /// Filter: notes updated before this timestamp
    updated_before: Option<chrono::DateTime<chrono::Utc>>,
    /// Sort field: "relevance", "created_at", "updated_at", "title"
    sort_by: Option<String>,
    /// Sort order: "asc" or "desc"
    sort_order: Option<String>,
}

impl fmt::Debug for SearchRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchRequest")
            .field("query_len", &self.query.len())
            .field(
                "embedding_dimensions",
                &self
                    .embedding
                    .as_ref()
                    .map(|embedding| embedding.as_slice().len()),
            )
            .field("filters_len", &self.filters.as_ref().map(String::len))
            .field("limit", &self.limit)
            .field("config_fts_weight", &self.config.fts_weight)
            .field("config_semantic_weight", &self.config.semantic_weight)
            .field("config_exclude_archived", &self.config.exclude_archived)
            .field("config_min_score", &self.config.min_score)
            .field(
                "config_embedding_set_id_set",
                &self.config.embedding_set_id.is_some(),
            )
            .field(
                "config_strict_filter_set",
                &self.config.strict_filter.is_some(),
            )
            .field(
                "config_unified_filter_set",
                &self.config.unified_filter.is_some(),
            )
            .field(
                "config_lang_hint_len",
                &self.config.lang_hint.as_ref().map(String::len),
            )
            .field(
                "config_script_hint_len",
                &self.config.script_hint.as_ref().map(String::len),
            )
            .field("created_after_set", &self.created_after.is_some())
            .field("created_before_set", &self.created_before.is_some())
            .field("updated_after_set", &self.updated_after.is_some())
            .field("updated_before_set", &self.updated_before.is_some())
            .field("sort_by_len", &self.sort_by.as_ref().map(String::len))
            .field("sort_order_len", &self.sort_order.as_ref().map(String::len))
            .finish()
    }
}

impl SearchRequest {
    /// Create a new search request with a text query.
    pub fn new(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            embedding: None,
            filters: None,
            limit: 20,
            config: HybridSearchConfig::default(),
            created_after: None,
            created_before: None,
            updated_after: None,
            updated_before: None,
            sort_by: None,
            sort_order: None,
        }
    }

    /// Filter to notes created after this timestamp.
    pub fn with_created_after(mut self, ts: chrono::DateTime<chrono::Utc>) -> Self {
        self.created_after = Some(ts);
        self
    }

    /// Filter to notes created before this timestamp.
    pub fn with_created_before(mut self, ts: chrono::DateTime<chrono::Utc>) -> Self {
        self.created_before = Some(ts);
        self
    }

    /// Filter to notes updated after this timestamp.
    pub fn with_updated_after(mut self, ts: chrono::DateTime<chrono::Utc>) -> Self {
        self.updated_after = Some(ts);
        self
    }

    /// Filter to notes updated before this timestamp.
    pub fn with_updated_before(mut self, ts: chrono::DateTime<chrono::Utc>) -> Self {
        self.updated_before = Some(ts);
        self
    }

    /// Set the sort field (relevance, created_at, updated_at, title).
    pub fn with_sort_by(mut self, sort_by: impl Into<String>) -> Self {
        self.sort_by = Some(sort_by.into());
        self
    }

    /// Set the sort order (asc or desc).
    pub fn with_sort_order(mut self, order: impl Into<String>) -> Self {
        self.sort_order = Some(order.into());
        self
    }

    /// Add an embedding for semantic search.
    pub fn with_embedding(mut self, embedding: Vector) -> Self {
        self.embedding = Some(embedding);
        self
    }

    /// Add filters (e.g., "tag:rust collection:uuid").
    pub fn with_filters(mut self, filters: impl Into<String>) -> Self {
        self.filters = Some(filters.into());
        self
    }

    /// Set the result limit.
    pub fn with_limit(mut self, limit: i64) -> Self {
        self.limit = limit;
        self
    }

    /// Set the search configuration.
    pub fn with_config(mut self, config: HybridSearchConfig) -> Self {
        self.config = config;
        self
    }

    /// Set FTS-only mode.
    pub fn fts_only(mut self) -> Self {
        self.config = HybridSearchConfig::fts_only();
        self
    }

    /// Set semantic-only mode.
    pub fn semantic_only(mut self) -> Self {
        self.config = HybridSearchConfig::semantic_only();
        self
    }

    /// Restrict semantic search to a specific embedding set.
    pub fn with_embedding_set(mut self, set_id: Uuid) -> Self {
        self.config.embedding_set_id = Some(set_id);
        self
    }

    /// Enable or disable deduplication.
    pub fn with_deduplication(mut self, enabled: bool) -> Self {
        self.config.deduplication.deduplicate_chains = enabled;
        self
    }

    /// Set strict tag filter for taxonomy-based filtering.
    pub fn with_strict_filter(mut self, filter: StrictTagFilter) -> Self {
        self.config.strict_filter = Some(filter);
        self
    }

    /// Execute the search request.
    fn combined_filters(&self) -> String {
        let mut filter_parts: Vec<String> = Vec::new();
        if let Some(f) = &self.filters {
            filter_parts.push(f.clone());
        }
        if let Some(ts) = &self.created_after {
            filter_parts.push(format!("created_after:{}", ts.to_rfc3339()));
        }
        if let Some(ts) = &self.created_before {
            filter_parts.push(format!("created_before:{}", ts.to_rfc3339()));
        }
        if let Some(ts) = &self.updated_after {
            filter_parts.push(format!("updated_after:{}", ts.to_rfc3339()));
        }
        if let Some(ts) = &self.updated_before {
            filter_parts.push(format!("updated_before:{}", ts.to_rfc3339()));
        }

        filter_parts.join(" ")
    }

    pub async fn execute_on_connection(
        self,
        engine: &HybridSearchEngine,
        connection: &mut sqlx::PgConnection,
    ) -> Result<Vec<EnhancedSearchHit>> {
        let filters = self.combined_filters();
        engine
            .search_on_connection(
                connection,
                &self.query,
                self.embedding.as_ref(),
                &filters,
                self.limit,
                &self.config,
            )
            .await
    }

    pub async fn execute(self, engine: &HybridSearchEngine) -> Result<Vec<EnhancedSearchHit>> {
        let mut tx = engine.db.pool.begin().await?;
        let results = self.execute_on_connection(engine, &mut tx).await?;
        tx.commit().await?;
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_defaults() {
        let config = HybridSearchConfig::default();
        assert_eq!(config.fts_weight, 0.5);
        assert_eq!(config.semantic_weight, 0.5);
        assert!(config.exclude_archived);
        assert_eq!(config.min_score, 0.0);
        assert!(config.embedding_set_id.is_none());
        assert!(config.deduplication.deduplicate_chains);
        assert!(!config.deduplication.expand_chains);
        assert!(config.strict_filter.is_none());
    }

    #[test]
    fn test_config_fts_only() {
        let config = HybridSearchConfig::fts_only();
        assert_eq!(config.fts_weight, 1.0);
        assert_eq!(config.semantic_weight, 0.0);
    }

    #[test]
    fn test_config_semantic_only() {
        let config = HybridSearchConfig::semantic_only();
        assert_eq!(config.fts_weight, 0.0);
        assert_eq!(config.semantic_weight, 1.0);
    }

    #[test]
    fn test_apply_weights() {
        let hits = vec![
            SearchHit {
                evidence: None,
                note_id: Uuid::new_v4(),
                score: 1.0,
                snippet: None,
                title: None,
                tags: Vec::new(),
                embedding_status: None,
            },
            SearchHit {
                evidence: None,
                note_id: Uuid::new_v4(),
                score: 0.5,
                snippet: None,
                title: None,
                tags: Vec::new(),
                embedding_status: None,
            },
        ];

        let weighted = HybridSearchEngine::apply_weights(hits, 0.5);
        assert_eq!(weighted[0].score, 0.5);
        assert_eq!(weighted[1].score, 0.25);
    }

    #[test]
    fn test_search_request_builder() {
        let request = SearchRequest::new("test query")
            .with_limit(10)
            .with_filters("tag:rust")
            .fts_only();

        assert_eq!(request.query, "test query");
        assert_eq!(request.limit, 10);
        assert_eq!(request.filters, Some("tag:rust".to_string()));
        assert_eq!(request.config.fts_weight, 1.0);
        assert_eq!(request.config.semantic_weight, 0.0);
    }

    #[test]
    fn test_search_request_debug_redacts_query_filters_and_vectors() {
        let request =
            SearchRequest::new("private query includes private@example.test and sk-live-secret")
                .with_embedding(Vector::from(vec![0.12345, 0.67891, 0.22222]))
                .with_filters("tag:private path:/tmp/customer/note.md token=secret")
                .with_limit(15)
                .with_config(HybridSearchConfig {
                    lang_hint: Some("private-language-hint".to_string()),
                    script_hint: Some("private-script-hint".to_string()),
                    ..HybridSearchConfig::default()
                })
                .with_sort_by("private-title-sort")
                .with_sort_order("private-desc-order");

        let debug = format!("{request:?}");

        for secret in [
            "private query",
            "private@example.test",
            "sk-live-secret",
            "0.12345",
            "0.67891",
            "0.22222",
            "tag:private",
            "/tmp/customer/note.md",
            "token=secret",
            "private-language-hint",
            "private-script-hint",
            "private-title-sort",
            "private-desc-order",
        ] {
            assert!(
                !debug.contains(secret),
                "SearchRequest Debug output leaked sensitive value {secret:?}: {debug}"
            );
        }

        for expected in [
            "query_len",
            "embedding_dimensions",
            "filters_len",
            "limit",
            "config_fts_weight",
            "config_semantic_weight",
            "config_lang_hint_len",
            "config_script_hint_len",
            "sort_by_len",
            "sort_order_len",
        ] {
            assert!(
                debug.contains(expected),
                "SearchRequest Debug output should retain safe metadata field {expected:?}: {debug}"
            );
        }
    }

    #[test]
    fn search_query_telemetry_metadata_redacts_raw_query() {
        let query =
            "private@example.test postgres://user:pass@db.internal /srv/private sk-live-secret\n";

        assert_eq!(telemetry_text_len(query), query.chars().count());
        assert_eq!(search_query_telemetry_class(""), "empty");
        assert_eq!(search_query_telemetry_class("ordinary query"), "present");
        assert_eq!(search_query_telemetry_class(query), "contains_control");

        let telemetry = format!(
            "query_len={} query_class={}",
            telemetry_text_len(query),
            search_query_telemetry_class(query)
        );

        for secret in [
            "private@example.test",
            "postgres://user:pass@db.internal",
            "/srv/private",
            "sk-live-secret",
        ] {
            assert!(
                !telemetry.contains(secret),
                "Search query telemetry metadata leaked sensitive value {secret:?}: {telemetry}"
            );
        }
    }

    #[test]
    fn test_hybrid_search_config_debug_redacts_filter_and_hint_values() {
        let mut strict_filter = StrictTagFilter::new();
        strict_filter
            .required_string_tags
            .push("private-tag@example.test".to_string());
        strict_filter
            .any_string_tags
            .push("/tmp/private/search-tag".to_string());
        strict_filter
            .excluded_string_tags
            .push("sk-live-filter-secret".to_string());

        let mut unified_tags = StrictTagFilter::new();
        unified_tags
            .required_string_tags
            .push("private-unified-tag".to_string());
        unified_tags
            .any_string_tags
            .push("https://example.test/path?token=secret".to_string());
        let unified_filter = StrictFilter::new().with_tags(unified_tags);

        let config = HybridSearchConfig::default()
            .with_strict_filter(strict_filter)
            .with_unified_filter(unified_filter)
            .with_lang_hint("private-language@example.test")
            .with_script_hint("private-script-sk-live-secret")
            .with_deduplication_enabled(false)
            .with_chain_expansion(true)
            .with_diversity(0.65);

        let debug = format!("{config:?}");

        for secret in [
            "private-tag@example.test",
            "/tmp/private/search-tag",
            "sk-live-filter-secret",
            "private-unified-tag",
            "https://example.test/path?token=secret",
            "token=secret",
            "private-language@example.test",
            "private-script-sk-live-secret",
        ] {
            assert!(
                !debug.contains(secret),
                "HybridSearchConfig Debug output leaked sensitive value {secret:?}: {debug}"
            );
        }

        for expected in [
            "fts_weight",
            "semantic_weight",
            "embedding_set_id_set",
            "deduplication_deduplicate_chains",
            "deduplication_expand_chains",
            "strict_filter_set",
            "unified_filter_set",
            "lang_hint_len",
            "script_hint_len",
            "fts_flags_websearch_to_tsquery",
            "fts_flags_multilingual_configs",
            "diversity",
        ] {
            assert!(
                debug.contains(expected),
                "HybridSearchConfig Debug output should retain safe metadata field {expected:?}: {debug}"
            );
        }
    }

    #[test]
    fn test_config_with_embedding_set() {
        let set_id = Uuid::new_v4();
        let config = HybridSearchConfig::default().with_embedding_set(set_id);
        assert_eq!(config.embedding_set_id, Some(set_id));
    }

    #[test]
    fn test_search_request_with_embedding_set() {
        let set_id = Uuid::new_v4();
        let request = SearchRequest::new("test query")
            .semantic_only()
            .with_embedding_set(set_id);

        assert_eq!(request.config.embedding_set_id, Some(set_id));
        assert_eq!(request.config.semantic_weight, 1.0);
        assert_eq!(request.config.fts_weight, 0.0);
    }

    #[test]
    fn test_config_with_strict_filter() {
        let filter = StrictTagFilter::new()
            .require_concept(Uuid::new_v4())
            .any_concept(Uuid::new_v4());

        let config = HybridSearchConfig::default().with_strict_filter(filter.clone());
        assert!(config.strict_filter.is_some());
        let stored_filter = config.strict_filter.unwrap();
        assert_eq!(stored_filter.required_concepts.len(), 1);
        assert_eq!(stored_filter.any_concepts.len(), 1);
    }

    #[test]
    fn test_search_request_with_strict_filter() {
        let filter = StrictTagFilter::new()
            .exclude_concept(Uuid::new_v4())
            .with_min_tag_count(3);

        let request = SearchRequest::new("test").with_strict_filter(filter.clone());
        assert!(request.config.strict_filter.is_some());
        let stored_filter = request.config.strict_filter.unwrap();
        assert_eq!(stored_filter.excluded_concepts.len(), 1);
        assert_eq!(stored_filter.min_tag_count, Some(3));
    }

    // ========== DEDUPLICATION TESTS ==========

    #[test]
    fn test_config_with_deduplication() {
        let dedup_config = DeduplicationConfig {
            deduplicate_chains: false,
            expand_chains: true,
        };
        let config = HybridSearchConfig::default().with_deduplication(dedup_config.clone());
        assert_eq!(
            config.deduplication.deduplicate_chains,
            dedup_config.deduplicate_chains
        );
        assert_eq!(
            config.deduplication.expand_chains,
            dedup_config.expand_chains
        );
    }

    #[test]
    fn test_config_with_deduplication_enabled() {
        let config = HybridSearchConfig::default().with_deduplication_enabled(false);
        assert!(!config.deduplication.deduplicate_chains);

        let config2 = HybridSearchConfig::default().with_deduplication_enabled(true);
        assert!(config2.deduplication.deduplicate_chains);
    }

    #[test]
    fn test_config_with_chain_expansion() {
        let config = HybridSearchConfig::default().with_chain_expansion(true);
        assert!(config.deduplication.expand_chains);

        let config2 = HybridSearchConfig::default().with_chain_expansion(false);
        assert!(!config2.deduplication.expand_chains);
    }

    #[test]
    fn test_search_request_with_deduplication() {
        let request = SearchRequest::new("test").with_deduplication(false);
        assert!(!request.config.deduplication.deduplicate_chains);

        let request2 = SearchRequest::new("test").with_deduplication(true);
        assert!(request2.config.deduplication.deduplicate_chains);
    }

    #[test]
    fn test_config_chaining_with_deduplication() {
        let set_id = Uuid::new_v4();
        let config = HybridSearchConfig::default()
            .with_min_score(0.3)
            .with_exclude_archived(false)
            .with_embedding_set(set_id)
            .with_deduplication_enabled(false)
            .with_chain_expansion(true);

        assert_eq!(config.min_score, 0.3);
        assert!(!config.exclude_archived);
        assert_eq!(config.embedding_set_id, Some(set_id));
        assert!(!config.deduplication.deduplicate_chains);
        assert!(config.deduplication.expand_chains);
    }

    #[test]
    fn test_config_chaining_with_strict_filter() {
        let set_id = Uuid::new_v4();
        let filter = StrictTagFilter::new()
            .require_concept(Uuid::new_v4())
            .exclude_concept(Uuid::new_v4());

        let config = HybridSearchConfig::default()
            .with_min_score(0.3)
            .with_exclude_archived(false)
            .with_embedding_set(set_id)
            .with_deduplication_enabled(false)
            .with_chain_expansion(true)
            .with_strict_filter(filter.clone());

        assert_eq!(config.min_score, 0.3);
        assert!(!config.exclude_archived);
        assert_eq!(config.embedding_set_id, Some(set_id));
        assert!(!config.deduplication.deduplicate_chains);
        assert!(config.deduplication.expand_chains);
        assert!(config.strict_filter.is_some());
    }

    // ========== EXISTING COMPREHENSIVE TESTS ==========

    #[test]
    fn test_config_with_weights_custom_values() {
        let config = HybridSearchConfig::with_weights(0.7, 0.3);
        assert_eq!(config.fts_weight, 0.7);
        assert_eq!(config.semantic_weight, 0.3);
        // Ensure other defaults are preserved
        assert!(config.exclude_archived);
        assert_eq!(config.min_score, 0.0);
        assert!(config.embedding_set_id.is_none());
    }

    #[test]
    fn test_config_with_weights_boundary_values() {
        let config1 = HybridSearchConfig::with_weights(0.0, 1.0);
        assert_eq!(config1.fts_weight, 0.0);
        assert_eq!(config1.semantic_weight, 1.0);

        let config2 = HybridSearchConfig::with_weights(1.0, 0.0);
        assert_eq!(config2.fts_weight, 1.0);
        assert_eq!(config2.semantic_weight, 0.0);
    }

    #[test]
    fn test_config_with_min_score() {
        let config = HybridSearchConfig::default().with_min_score(0.5);
        assert_eq!(config.min_score, 0.5);
    }

    #[test]
    fn test_config_with_min_score_boundary_values() {
        let config1 = HybridSearchConfig::default().with_min_score(0.0);
        assert_eq!(config1.min_score, 0.0);

        let config2 = HybridSearchConfig::default().with_min_score(1.0);
        assert_eq!(config2.min_score, 1.0);
    }

    #[test]
    fn test_config_with_exclude_archived_true() {
        let config = HybridSearchConfig::default().with_exclude_archived(true);
        assert!(config.exclude_archived);
    }

    #[test]
    fn test_config_with_exclude_archived_false() {
        let config = HybridSearchConfig::default().with_exclude_archived(false);
        assert!(!config.exclude_archived);
    }

    #[test]
    fn test_config_chaining_multiple_builders() {
        let set_id = Uuid::new_v4();
        let config = HybridSearchConfig::default()
            .with_min_score(0.3)
            .with_exclude_archived(false)
            .with_embedding_set(set_id);

        assert_eq!(config.min_score, 0.3);
        assert!(!config.exclude_archived);
        assert_eq!(config.embedding_set_id, Some(set_id));
    }

    #[test]
    fn test_apply_weights_with_zero_weight() {
        let hits = vec![SearchHit {
            evidence: None,
            note_id: Uuid::new_v4(),
            score: 1.0,
            snippet: None,
            title: None,
            tags: Vec::new(),
            embedding_status: None,
        }];

        let weighted = HybridSearchEngine::apply_weights(hits, 0.0);
        assert_eq!(weighted[0].score, 0.0);
    }

    #[test]
    fn test_apply_weights_with_full_weight() {
        let hits = vec![SearchHit {
            evidence: None,
            note_id: Uuid::new_v4(),
            score: 0.8,
            snippet: None,
            title: None,
            tags: Vec::new(),
            embedding_status: None,
        }];

        let weighted = HybridSearchEngine::apply_weights(hits, 1.0);
        assert_eq!(weighted[0].score, 0.8);
    }

    #[test]
    fn test_apply_weights_empty_list() {
        let hits: Vec<SearchHit> = vec![];
        let weighted = HybridSearchEngine::apply_weights(hits, 0.5);
        assert_eq!(weighted.len(), 0);
    }

    #[test]
    fn test_apply_weights_preserves_metadata() {
        let hits = vec![SearchHit {
            evidence: None,
            note_id: Uuid::new_v4(),
            score: 1.0,
            snippet: Some("test snippet".to_string()),
            title: Some("Test Title".to_string()),
            tags: vec!["tag1".to_string(), "tag2".to_string()],
            embedding_status: None,
        }];

        let weighted = HybridSearchEngine::apply_weights(hits.clone(), 0.5);
        assert_eq!(weighted[0].snippet, hits[0].snippet);
        assert_eq!(weighted[0].title, hits[0].title);
        assert_eq!(weighted[0].tags, hits[0].tags);
        assert_eq!(weighted[0].note_id, hits[0].note_id);
    }

    #[test]
    fn test_search_request_new() {
        let request = SearchRequest::new("test query");
        assert_eq!(request.query, "test query");
        assert_eq!(request.limit, 20);
        assert!(request.embedding.is_none());
        assert!(request.filters.is_none());
        assert!(request.created_after.is_none());
        assert!(request.created_before.is_none());
    }

    #[test]
    fn test_search_request_with_created_after() {
        use chrono::Utc;
        let ts = Utc::now();
        let request = SearchRequest::new("test").with_created_after(ts);
        assert_eq!(request.created_after, Some(ts));
    }

    #[test]
    fn test_search_request_with_created_before() {
        use chrono::Utc;
        let ts = Utc::now();
        let request = SearchRequest::new("test").with_created_before(ts);
        assert_eq!(request.created_before, Some(ts));
    }

    #[test]
    fn test_search_request_with_embedding() {
        let embedding = Vector::from(vec![0.1, 0.2, 0.3]);
        let request = SearchRequest::new("test").with_embedding(embedding.clone());
        assert!(request.embedding.is_some());
    }

    #[test]
    fn test_search_request_with_config() {
        let config = HybridSearchConfig::fts_only();
        let request = SearchRequest::new("test").with_config(config.clone());
        assert_eq!(request.config.fts_weight, config.fts_weight);
        assert_eq!(request.config.semantic_weight, config.semantic_weight);
    }

    #[test]
    fn test_search_request_semantic_only() {
        let request = SearchRequest::new("test").semantic_only();
        assert_eq!(request.config.fts_weight, 0.0);
        assert_eq!(request.config.semantic_weight, 1.0);
    }

    #[test]
    fn test_search_request_chaining_all_options() {
        use chrono::Utc;
        let ts_after = Utc::now();
        let ts_before = Utc::now();
        let set_id = Uuid::new_v4();
        let embedding = Vector::from(vec![0.1, 0.2]);

        let request = SearchRequest::new("complex query")
            .with_limit(50)
            .with_filters("tag:rust collection:test")
            .with_embedding(embedding)
            .with_created_after(ts_after)
            .with_created_before(ts_before)
            .with_embedding_set(set_id);

        assert_eq!(request.query, "complex query");
        assert_eq!(request.limit, 50);
        assert_eq!(
            request.filters,
            Some("tag:rust collection:test".to_string())
        );
        assert!(request.embedding.is_some());
        assert_eq!(request.created_after, Some(ts_after));
        assert_eq!(request.created_before, Some(ts_before));
        assert_eq!(request.config.embedding_set_id, Some(set_id));
    }

    #[test]
    fn test_search_request_with_limit_boundary() {
        let request = SearchRequest::new("test").with_limit(1);
        assert_eq!(request.limit, 1);
    }

    #[test]
    fn test_search_request_with_limit_large() {
        let request = SearchRequest::new("test").with_limit(1000);
        assert_eq!(request.limit, 1000);
    }
}
