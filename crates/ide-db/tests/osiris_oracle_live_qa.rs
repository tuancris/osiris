use ide_core::CancellationToken;
use ide_db::{DataSource, DbDriver, DbSslMode, Held, Pool};

#[tokio::test]
async fn oracle_real_server_round_trip() {
    let password = std::env::var("OSIRIS_ORACLE_QA_PASSWORD").unwrap();
    let pool = Pool::connect(&DataSource {
        driver: DbDriver::Oracle,
        host: "127.0.0.1".into(),
        port: Some(11521),
        database: "FREEPDB1".into(),
        user: "osirisqa".into(),
        ssl: DbSslMode::Disable,
        ..Default::default()
    }, Some(&password), None).await.unwrap();
    let mut held = Held::acquire(&pool).await.unwrap();
    let token = CancellationToken::new();
    held.command("CREATE TABLE OSIRIS_QA_METRICS (ID NUMBER PRIMARY KEY, NAME VARCHAR2(30))").await.unwrap();
    held.command("INSERT INTO OSIRIS_QA_METRICS VALUES (42, 'Osiris')").await.unwrap();
    let result = held.execute(&pool, "SELECT ID, NAME FROM OSIRIS_QA_METRICS", 10, &token).await.unwrap();
    assert_eq!(result.rows[0], [Some("42".into()), Some("Osiris".into())]);
    let metadata = held.execute(&pool, "SELECT COLUMN_NAME FROM USER_TAB_COLUMNS WHERE TABLE_NAME = 'OSIRIS_QA_METRICS' ORDER BY COLUMN_ID", 10, &token).await.unwrap();
    assert_eq!(metadata.rows, [[Some("ID".into())], [Some("NAME".into())]]);
    held.command("DROP TABLE OSIRIS_QA_METRICS PURGE").await.unwrap();
}
