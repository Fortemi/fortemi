//! A TCP reset does not prove cancellation. Hold the database write, observe
//! admission, reset the real HTTP connection and check durable settlement.
use super::*;
use axum::{routing::post, Router};
use matric_db::Database;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
    time::timeout,
};

async fn fixture(db: &Database, slug: &str) -> String {
    let contract = json!({"provider":"external-fixture","model":"unit-3","normalization":"l2"});
    let space = matric_core::embedding_space_id(&contract);
    sqlx::query(
        "WITH config AS (
        INSERT INTO embedding_config(name,model,dimension,vector_type,chunk_size,chunk_overlap,
            provider,provider_config,content_types,document_composition,space_contract,space_id)
        VALUES ($1,'unit-3',3,'vector',512,0,'custom','{}','{}','{}',$2,$3) RETURNING id)
        INSERT INTO embedding_set(name,slug,set_type,mode,criteria,embedding_config_id,
            auto_embed_rules,vector_source,defer_index_build,agent_metadata)
        SELECT $1,$1,'full','manual','{}',id,'{}','external',true,'{}' FROM config",
    )
    .bind(slug)
    .bind(contract)
    .bind(&space)
    .execute(&db.pool)
    .await
    .unwrap();
    space
}

async fn wait_for(db: &Database, slug: &str, status: &str) {
    timeout(Duration::from_secs(15), async {
        loop {
            let row: Option<(String, i32)> = sqlx::query_as(
                "SELECT status,inserted_count FROM embedding_import_run WHERE run_id=$1",
            )
            .bind(slug)
            .fetch_optional(&db.pool)
            .await
            .unwrap();
            if let Some((current, count)) = row {
                if current == status {
                    assert_eq!(count, i32::from(status == "applied"));
                    return;
                }
                assert_eq!(current, "applying");
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires a disposable migrated database and a loopback TCP listener"]
async fn reset_after_admission_does_not_cancel_worker() {
    assert_eq!(
        std::env::var("FORTEMI_CI_DISPOSABLE_DATABASE").as_deref(),
        Ok("1")
    );
    let url = std::env::var("DATABASE_URL").unwrap();
    let db = Database::connect(&url).await.unwrap();
    let slug = format!("reset-{}", Uuid::new_v4().simple());
    let space = fixture(&db, &slug).await;
    let state = crate::tests::build_call_api_test_state(db.clone(), &url).await;
    let app = Router::new()
        .route(
            "/api/v1/embedding-sets/{slug}/runs",
            post(import_embedding_run),
        )
        .layer(Extension(ArchiveContext::default()))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut gate = db.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE source_import_batch IN SHARE MODE")
        .execute(&mut *gate)
        .await
        .unwrap();
    let row = json!({"type":"profile","entity_id":"one","source":slug,
        "profile_text":"profile","profile_hash":hex::encode(Sha256::digest(b"v1\nprofile")),
        "template_version":"v1","space_id":space,"dims":3,"embedding":[1.,0.,0.]});
    let manifest = json!({"type":"manifest","run_id":slug,"space_id":space,"created_at":"2026-12-29T00:00:00Z",
        "counts":{"profiles":1,"deletions":0},"template_version":"v1",
        "body_sha256":hex::encode(Sha256::digest(format!("{row}\n")))});
    let body = format!("{manifest}\n{row}\n");
    let mut client = TcpStream::connect(addr).await.unwrap();
    let request=format!("POST /api/v1/embedding-sets/{slug}/runs HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\n\r\n{body}",body.len());
    client.write_all(request.as_bytes()).await.unwrap();
    wait_for(&db, &slug, "applying").await;
    client.set_zero_linger().unwrap();
    drop(client);
    gate.rollback().await.unwrap();
    wait_for(&db, &slug, "applied").await;
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
}
