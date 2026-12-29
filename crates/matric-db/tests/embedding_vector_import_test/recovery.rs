//! Faults run only in an explicitly disposable database. The first page has
//! one real effect and 999 deterministic rejections to keep the fixture small.
use super::*;
use matric_db::vector_import::{IMPORT_INPUT_CONFLICT, IMPORT_RUN_IN_PROGRESS};

fn upload(slug: &str, space: &str, last: &str) -> Vec<u8> {
    let mut body = String::new();
    for i in 0..1001 {
        let mut row = profile(
            &format!("entity-{i}"),
            slug,
            if i == 1000 { last } else { "first" },
            [1., 0., 0.],
            space,
        );
        row["type"] = json!("profile");
        if (1..1000).contains(&i) {
            row["dims"] = json!(2);
        }
        body.push_str(&row.to_string());
        body.push('\n');
    }
    let manifest = json!({"type":"manifest","run_id":slug,"space_id":space,
        "created_at":"2026-12-29T00:00:00Z","template_version":"profile-v1",
        "counts":{"profiles":1001,"deletions":0},"body_sha256":hex::encode(Sha256::digest(&body))});
    format!("{manifest}\n{body}").into_bytes()
}

async fn send(
    repo: &PgEmbeddingImportRepository,
    slug: &str,
    bytes: &[u8],
) -> matric_core::Result<EmbeddingImportRunReport> {
    timeout(
        BOUND,
        repo.import_run_ndjson(
            "public",
            slug,
            stream::iter(bytes.chunks(8191).map(Ok::<_, std::io::Error>)),
            LINE_LIMIT,
            None,
            None,
        ),
    )
    .await
    .unwrap()
}

async fn setup() -> (Database, String, Uuid, String) {
    assert_eq!(
        std::env::var("FORTEMI_CI_DISPOSABLE_DATABASE").as_deref(),
        Ok("1")
    );
    let db = live_db().await;
    let slug = format!("fault-{}", Uuid::new_v4().simple());
    let (id, space) = external_set(&db, &slug).await;
    (db, slug, id, space)
}

#[tokio::test]
async fn incomplete_or_invalid_body_never_admits_even_after_one_full_page() {
    let db = live_db().await;
    let slug = format!("short-{}", Uuid::new_v4().simple());
    let (id, space) = external_set(&db, &slug).await;
    let repo = PgEmbeddingImportRepository::new(db.pool.clone());
    let input = upload(&slug, &space, "second");
    let prefix = &input[..input.len() - 20];
    let before = effects(&db, id, &slug).await;
    assert!(send(&repo, &slug, prefix).await.is_err());
    let stream = stream::iter([Ok(prefix), Err(std::io::ErrorKind::ConnectionReset.into())]);
    let result = repo
        .import_run_ndjson::<_, _, std::io::Error>("public", &slug, stream, LINE_LIMIT, None, None)
        .await;
    assert!(result.is_err());
    let broken = String::from_utf8(input.clone())
        .unwrap()
        .replace("second", "tamper");
    assert!(send(&repo, &slug, broken.as_bytes()).await.is_err());
    let wrong = String::from_utf8(input.clone())
        .unwrap()
        .replace("\"profiles\":1001", "\"profiles\":1002");
    assert!(send(&repo, &slug, wrong.as_bytes()).await.is_err());
    let limited = repo
        .clone()
        .for_request(Uuid::nil(), b"fixture", input.len() - 1);
    assert!(send(&limited, &slug, &input).await.is_err());
    let paused = stream::iter([Ok::<_, std::io::Error>(prefix)]).chain(stream::pending());
    assert!(timeout(
        Duration::from_millis(250),
        repo.import_run_ndjson("public", &slug, paused, LINE_LIMIT, None, None)
    )
    .await
    .is_err());
    assert!(raw_run(&db, id, &slug).await.is_none());
    assert_eq!(before, effects(&db, id, &slug).await);
}

async fn install_fault(db: &Database, id: Uuid, table: &str, predicate: &str, action: &str) {
    let name = format!("fault_{}", id.simple());
    let sql = format!(
        "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN {action}; RETURN NEW; END $$;
            CREATE TRIGGER {name} BEFORE INSERT OR UPDATE ON {table}
            FOR EACH ROW WHEN ({predicate}) EXECUTE FUNCTION {name}()"
    );
    sqlx::raw_sql(&sql).execute(&db.pool).await.unwrap();
}

async fn remove_fault(db: &Database, id: Uuid) {
    sqlx::query(&format!("DROP FUNCTION fault_{}() CASCADE", id.simple()))
        .execute(&db.pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires an isolated migrated disposable database and trigger DDL"]
async fn terminal_failure_recovers_without_rewriting_effects() {
    let (db, slug, id, space) = setup().await;
    let repo = PgEmbeddingImportRepository::new(db.pool.clone());
    let bytes = upload(&slug, &space, "second");
    install_fault(
        &db,
        id,
        "embedding_import_run",
        &format!("NEW.set_id='{id}' AND NEW.status='applied'"),
        "RAISE EXCEPTION 'settlement fault'",
    )
    .await;
    assert!(send(&repo, &slug, &bytes).await.is_err());
    remove_fault(&db, id).await;
    let row = raw_run(&db, id, &slug).await.unwrap();
    assert_eq!(row["status"], "applying");
    assert_eq!(row["committed_rows"], 1001);
    assert_eq!(row["inserted_count"], 2);
    assert_eq!(row["rejected_count"], 999);
    assert_eq!(
        row["report"]["rejected"]["rows"].as_array().unwrap().len(),
        100
    );
    let snapshot = effects(&db, id, &slug).await;
    assert_eq!(snapshot["batches"].as_array().unwrap().len(), 2);
    let changed = upload(&slug, &space, "changed");
    for (actor, body) in [
        (&repo, &changed),
        (
            &repo.clone().for_request(Uuid::nil(), b"other", LINE_LIMIT),
            &bytes,
        ),
    ] {
        assert!(
            matches!(send(actor,&slug,body).await,Err(matric_core::Error::InvalidInput(msg)) if msg==IMPORT_INPUT_CONFLICT)
        );
    }
    assert_eq!(row, raw_run(&db, id, &slug).await.unwrap());
    let result = send(&repo, &slug, &bytes).await.unwrap();
    assert_eq!((result.inserted, result.rejected.total), (2, 999));
    let done = raw_run(&db, id, &slug).await.unwrap();
    assert_eq!(done["attempt"], 2);
    assert_ne!(row["owner_id"], done["owner_id"]);
    assert_eq!(
        send(&repo, &slug, &bytes).await.unwrap().status,
        "already_applied"
    );
    assert!(
        matches!(send(&repo,&slug,&changed).await,Err(matric_core::Error::InvalidInput(msg)) if msg==IMPORT_INPUT_CONFLICT)
    );
    assert_eq!(done, raw_run(&db, id, &slug).await.unwrap());
    assert_eq!(snapshot, effects(&db, id, &slug).await);
}

#[tokio::test]
#[ignore = "requires an isolated migrated disposable database and trigger DDL"]
async fn failed_second_page_reports_first_page_and_blocks_forks() {
    let (db, slug, id, space) = setup().await;
    let repo = PgEmbeddingImportRepository::new(db.pool.clone());
    let bytes = upload(&slug, &space, "second");
    install_fault(
        &db,
        id,
        "embedding",
        &format!("NEW.embedding_set_id='{id}' AND NEW.profile_text='second'"),
        "RAISE EXCEPTION 'vector fault'",
    )
    .await;
    assert!(send(&repo, &slug, &bytes).await.is_err());
    remove_fault(&db, id).await;
    let row = raw_run(&db, id, &slug).await.unwrap();
    assert_eq!(row["status"], "failed");
    assert_eq!(row["committed_rows"], 1000);
    assert_eq!(row["report"]["inserted"], 1);
    assert_eq!(row["report"]["rejected"]["total"], 999);
    let snapshot = effects(&db, id, &slug).await;
    for key in ["batches", "identities", "vectors", "notes"] {
        assert_eq!(snapshot[key].as_array().unwrap().len(), 1);
    }
    assert!(send(&repo, &slug, &bytes).await.is_err());
    assert!(send(&repo, &slug, &upload("fork", &space, "second"))
        .await
        .is_err());
    assert_eq!(snapshot, effects(&db, id, &slug).await);
}

#[tokio::test]
#[ignore = "spawned only by the supervised restart test"]
async fn import_child() {
    let slug = std::env::var("IMPORT_CHILD_SLUG").unwrap();
    let space = std::env::var("IMPORT_CHILD_SPACE").unwrap();
    let repo = PgEmbeddingImportRepository::new(live_db().await.pool.clone());
    send(&repo, &slug, &upload(&slug, &space, "second"))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires an isolated migrated disposable database and trigger DDL"]
async fn process_restart_resumes_only_after_owner_exit() {
    let (db, slug, id, space) = setup().await;
    let repo = PgEmbeddingImportRepository::new(db.pool.clone());
    let key = i32::from(id.as_bytes()[0]) + 131400;
    let mut gate = db.pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(i64::from(key))
        .execute(&mut *gate)
        .await
        .unwrap();
    install_fault(
        &db,
        id,
        "embedding",
        &format!("NEW.embedding_set_id='{id}' AND NEW.profile_text='second'"),
        &format!("PERFORM pg_advisory_xact_lock({key}::bigint)"),
    )
    .await;
    let mut child = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "report_lifecycle::recovery::import_child",
        ])
        .env("IMPORT_CHILD_SLUG", &slug)
        .env("IMPORT_CHILD_SPACE", &space)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    timeout(BOUND,async {
        loop {
            let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM pg_locks WHERE locktype='advisory' AND NOT granted AND objid=$1::integer::oid)")
                .bind(key).fetch_one(&db.pool).await.unwrap();
            if blocked {break}
            assert!(child.try_wait().unwrap().is_none());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    let row = raw_run(&db, id, &slug).await.unwrap();
    assert_eq!(row["committed_rows"], 1000);
    let before = effects(&db, id, &slug).await;
    let bytes = upload(&slug, &space, "second");
    assert!(
        matches!(send(&repo,&slug,&bytes).await,Err(matric_core::Error::InvalidInput(msg)) if msg==IMPORT_RUN_IN_PROGRESS)
    );
    assert_eq!(row, raw_run(&db, id, &slug).await.unwrap());
    child.kill().await.unwrap();
    gate.rollback().await.unwrap();
    remove_fault(&db, id).await;
    let result = send(&repo, &slug, &bytes).await.unwrap();
    assert_eq!((result.inserted, result.rejected.total), (2, 999));
    let done = raw_run(&db, id, &slug).await.unwrap();
    assert_eq!(done["attempt"], 2);
    assert_ne!(done["owner_id"], row["owner_id"]);
    let after = effects(&db, id, &slug).await;
    assert_eq!(after["vectors"].as_array().unwrap().len(), 2);
    for key in ["vectors", "batches", "notes", "identities"] {
        assert!(after[key].as_array().unwrap().contains(&before[key][0]));
    }
}

#[cfg(unix)]
#[path = "ack_loss.rs"]
mod ack_loss;

#[tokio::test]
#[ignore = "requires an isolated migrated disposable database and table locks"]
async fn displaced_owner_cannot_commit_and_competing_predecessor_cannot_fork() {
    let (db, slug, id, space) = setup().await;
    let repo = PgEmbeddingImportRepository::new(db.pool.clone());
    let mut gate = db.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE source_import_batch IN SHARE MODE")
        .execute(&mut *gate)
        .await
        .unwrap();
    let bytes = upload(&slug, &space, "second");
    let before = effects(&db, id, &slug).await;
    let mut worker = Box::pin(send(&repo, &slug, &bytes));
    tokio::select! {
        _=&mut worker=>panic!("page completed despite held gate"),
        ready=timeout(BOUND,async {
            while raw_run(&db,id,&slug).await.is_none(){tokio::task::yield_now().await;}
        })=>ready.unwrap()
    }
    let admitted = raw_run(&db, id, &slug).await.unwrap();
    assert_eq!(admitted["attempt"], 1);
    assert!(
        matches!(send(&repo,&slug,&upload("other",&space,"second")).await,
        Err(matric_core::Error::InvalidInput(msg)) if msg==IMPORT_RUN_IN_PROGRESS)
    );
    // Inject a newer token while the old attempt is still executing its page.
    // Only the disposable test harness can do this outside the claim protocol.
    sqlx::query(
        "UPDATE embedding_import_run SET owner_id=uuidv7(),attempt=attempt+1 WHERE set_id=$1",
    )
    .bind(id)
    .execute(&db.pool)
    .await
    .unwrap();
    gate.rollback().await.unwrap();
    assert!(
        matches!(worker.await,Err(matric_core::Error::InvalidInput(msg)) if msg==IMPORT_INPUT_CONFLICT)
    );
    let displaced = raw_run(&db, id, &slug).await.unwrap();
    assert_eq!(displaced["attempt"], 2);
    assert_eq!(displaced["committed_rows"], 0);
    assert_eq!(before, effects(&db, id, &slug).await);
    assert_eq!(send(&repo, &slug, &bytes).await.unwrap().inserted, 2);
    assert_eq!(raw_run(&db, id, &slug).await.unwrap()["attempt"], 3);
}

#[tokio::test]
#[ignore = "requires an isolated disposable database with role creation privileges"]
async fn restricted_worker_rebinds_tenant_and_refuses_foreign_set() {
    let (db, slug, id, space) = setup().await;
    let role = format!("import_{}", id.simple());
    sqlx::raw_sql(&format!(
        "CREATE ROLE {role} NOLOGIN NOSUPERUSER NOBYPASSRLS;
        GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO {role};
        GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO {role}"
    ))
    .execute(&db.pool)
    .await
    .unwrap();
    let other = Uuid::new_v4();
    let settings = format!("SET ROLE {role}; SET app.current_tenant='{other}'");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .after_connect(move |conn, _| {
            let sql = settings.clone();
            Box::pin(async move {
                sqlx::Executor::execute(conn, sql.as_str()).await?;
                Ok(())
            })
        })
        .connect(&std::env::var("DATABASE_URL").unwrap())
        .await
        .unwrap();
    let bytes = upload(&slug, &space, "second");
    let repo = PgEmbeddingImportRepository::new(pool.clone());
    let foreign = repo.clone().for_request(other, b"other", LINE_LIMIT);
    assert!(matches!(
        send(&foreign, &slug, &bytes).await,
        Err(matric_core::Error::NotFound(_))
    ));
    assert!(raw_run(&db, id, &slug).await.is_none());
    let result = send(&repo, &slug, &bytes).await.unwrap();
    assert_eq!(result.inserted, 2);
    let visible: i64 =
        sqlx::query_scalar("SELECT count(*) FROM embedding_import_run WHERE set_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(visible, 0);
    pool.close().await;
    sqlx::raw_sql(&format!("DROP OWNED BY {role}; DROP ROLE {role}"))
        .execute(&db.pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable database and exclusive control of the fixture table"]
async fn worker_deadline_releases_session_and_replay_recovers() {
    let (db, slug, id, space) = setup().await;
    let repo = PgEmbeddingImportRepository::new(db.pool.clone());
    let mut gate = db.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE source_import_batch IN SHARE MODE")
        .execute(&mut *gate)
        .await
        .unwrap();
    let bytes = upload(&slug, &space, "second");
    let input = stream::iter([Ok::<_, std::io::Error>(&bytes)]);
    let mut worker =
        Box::pin(repo.import_run_ndjson("public", &slug, input, LINE_LIMIT, None, None));
    tokio::select! {
        _=&mut worker=>panic!("page completed despite held gate"),
        ready=timeout(BOUND,async {
            while raw_run(&db,id,&slug).await.is_none(){tokio::task::yield_now().await;}
        })=>ready.unwrap()
    }
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(3601)).await;
    tokio::time::resume();
    assert!(matches!(
        timeout(BOUND, worker).await.unwrap(),
        Err(matric_core::Error::DeadlineExceeded)
    ));
    gate.rollback().await.unwrap();
    // Synchronize with rollback of any in-flight statement before retrying.
    let mut drain = db.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE source_import_batch IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *drain)
        .await
        .unwrap();
    drain.rollback().await.unwrap();
    let row = raw_run(&db, id, &slug).await.unwrap();
    assert_eq!(row["status"], "applying");
    assert_eq!(row["committed_rows"], 0);
    assert_eq!(send(&repo, &slug, &bytes).await.unwrap().inserted, 2);
    assert_eq!(raw_run(&db, id, &slug).await.unwrap()["attempt"], 2);
}

#[tokio::test]
#[ignore = "requires a disposable migrated database with archive DDL"]
async fn archive_import_is_scoped_even_with_identical_public_set() {
    use matric_core::ArchiveRepository;
    let (db, slug, id, space) = setup().await;
    let archive = matric_db::PgArchiveRepository::new(db.pool.clone())
        .create_archive_schema(&slug, None)
        .await
        .unwrap();
    let schema = &archive.schema_name;
    sqlx::query(&format!(
        "INSERT INTO {schema}.embedding_set SELECT * FROM public.embedding_set WHERE id=$1"
    ))
    .bind(id)
    .execute(&db.pool)
    .await
    .unwrap();
    let repo = PgEmbeddingImportRepository::new(db.pool.clone());
    let input = stream::iter([Ok::<_, std::io::Error>(upload(&slug, &space, "second"))]);
    let report = repo
        .import_run_ndjson(schema, &slug, input, LINE_LIMIT, None, None)
        .await
        .unwrap();
    assert_eq!(report.inserted, 2);
    let data: (Uuid, i32, i64) = sqlx::query_as(&format!(
        "SELECT archive_id,committed_rows,
        (SELECT count(*) FROM {schema}.embedding WHERE embedding_set_id=$1)
        FROM {schema}.embedding_import_run WHERE set_id=$1"
    ))
    .bind(id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(data, (archive.id, 1001, 2));
    assert!(raw_run(&db, id, &slug).await.is_none());
    let public = effects(&db, id, &slug).await;
    for key in ["vectors", "batches", "notes", "identities"] {
        assert_eq!(public[key], json!([]));
    }
}
