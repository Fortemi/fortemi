//! Drop PostgreSQL's real CommandComplete for a committed transaction. The
//! single-connection fixture uses a private local socket and no TCP or TLS.
use super::*;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgSslMode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};

async fn withhold_ack(listener: UnixListener, server: std::path::PathBuf, target: usize) {
    let (client, _) = listener.accept().await.unwrap();
    let backend = UnixStream::connect(server).await.unwrap();
    let (mut client_read, mut client_write) = client.into_split();
    let (mut server_read, mut server_write) = backend.into_split();
    let forward = tokio::io::copy(&mut client_read, &mut server_write);
    let response = async {
        let mut count = 0;
        loop {
            let tag = server_read.read_u8().await.unwrap();
            let len = server_read.read_u32().await.unwrap();
            assert!((4..=1_048_576).contains(&len));
            let mut payload = vec![0; (len - 4) as usize];
            server_read.read_exact(&mut payload).await.unwrap();
            if tag == b'C' && payload == b"COMMIT\0" {
                count += 1;
                if count == target {
                    break;
                }
            }
            client_write.write_u8(tag).await.unwrap();
            client_write.write_u32(len).await.unwrap();
            client_write.write_all(&payload).await.unwrap();
        }
    };
    tokio::select! {
        _=forward=>panic!("client exited before commit acknowledgement"),
        _=response=>{}
    }
}

#[tokio::test]
#[ignore = "requires an isolated disposable PostgreSQL Unix socket fixture"]
async fn page_and_settlement_commit_ack_loss() {
    // load_set, claim, page one, page two, settlement
    for (target, expected, terminal) in [(3, 1000, false), (5, 1001, true)] {
        let (db, slug, id, space) = setup().await;
        let bytes = upload(&slug, &space, "second");
        let folder = tempfile::tempdir().unwrap();
        let options = std::env::var("DATABASE_URL")
            .unwrap()
            .parse::<PgConnectOptions>()
            .unwrap();
        let socket = format!(".s.PGSQL.{}", options.get_port());
        let server = options
            .get_socket()
            .cloned()
            .unwrap_or_else(|| options.get_host().into());
        assert!(server.is_absolute());
        let listener = UnixListener::bind(folder.path().join(&socket)).unwrap();
        let relay = tokio::spawn(withhold_ack(listener, server.join(socket), target));
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options.socket(folder.path()).ssl_mode(PgSslMode::Disable))
            .await
            .unwrap();
        let result = send(&PgEmbeddingImportRepository::new(pool), &slug, &bytes).await;
        assert!(
            matches!(result,Err(matric_core::Error::Internal(message)) if message==matric_db::vector_import::IMPORT_ACK_UNKNOWN)
        );
        timeout(BOUND, relay).await.unwrap().unwrap();
        let journal = raw_run(&db, id, &slug).await.unwrap();
        assert_eq!(journal["committed_rows"], expected);
        assert_eq!(
            journal["status"],
            if terminal { "applied" } else { "applying" }
        );
        let before = effects(&db, id, &slug).await;
        let result = send(
            &PgEmbeddingImportRepository::new(db.pool.clone()),
            &slug,
            &bytes,
        )
        .await
        .unwrap();
        assert_eq!(result.inserted, 2);
        assert_eq!(
            result.status,
            if terminal {
                "already_applied"
            } else {
                "applied"
            }
        );
        let after = effects(&db, id, &slug).await;
        assert_eq!(after["batches"].as_array().unwrap().len(), 2);
        assert!(after["vectors"]
            .as_array()
            .unwrap()
            .contains(&before["vectors"][0]));
        if terminal {
            assert_eq!(before, after);
        }
    }
}
