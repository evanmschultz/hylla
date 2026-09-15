use std::num::NonZeroU32;

async fn dump(label: &str, path: &str) {
    let db = libsql::Builder::new_local(path).build().await.unwrap();
    let conn = db.connect().unwrap();
    println!("=== {label} {path} : PRAGMA table_list (schema|name|type|ncol|wr|strict)");
    let mut rows = conn.query("PRAGMA table_list", ()).await.unwrap();
    let mut n = 0;
    while let Some(r) = rows.next().await.unwrap() {
        n += 1;
        println!(
            "{}|{}|{}|{}|{}|{}",
            r.get::<String>(0).unwrap(),
            r.get::<String>(1).unwrap(),
            r.get::<String>(2).unwrap(),
            r.get::<i64>(3).unwrap(),
            r.get::<i64>(4).unwrap(),
            r.get::<i64>(5).unwrap()
        );
    }
    println!("--- {label} table_list rows: {n}");
    println!("=== {label} : sqlite_schema (type|name|tbl_name)");
    let mut rows = conn
        .query("SELECT type, name, tbl_name FROM main.sqlite_schema ORDER BY type, name", ())
        .await
        .unwrap();
    let mut m = 0;
    while let Some(r) = rows.next().await.unwrap() {
        m += 1;
        println!(
            "{}|{}|{}",
            r.get::<String>(0).unwrap(),
            r.get::<String>(1).unwrap(),
            r.get::<String>(2).unwrap()
        );
    }
    println!("--- {label} sqlite_schema rows: {m}");
}

#[tokio::main]
async fn main() {
    let base = std::env::args().nth(1).expect("base dir");
    let corpus = format!("{base}/hylla.db");
    let settings = format!("{base}/settings.db");
    let audit = format!("{base}/audit.db");
    {
        let s = hylla_storage_libsql::LibsqlStorage::open_local(&corpus).await.unwrap();
        s.configure_embedding_dim(NonZeroU32::new(8).unwrap()).unwrap();
        s.ensure_schema().await.unwrap();
        s.ensure_search_schema().await.unwrap();
        s.ensure_vector_schema().await.unwrap();
        println!("corpus: open_local + configure_embedding_dim(8) + ensure_schema + ensure_search_schema + ensure_vector_schema OK");
    }
    {
        let _s = hylla_settings::SettingsDb::open(settings.as_str()).await.unwrap();
        println!("settings: SettingsDb::open OK");
    }
    {
        let _a = hylla_audit::AuditDb::open(audit.as_str()).await.unwrap();
        println!("audit: AuditDb::open OK");
    }
    dump("corpus", &corpus).await;
    dump("settings", &settings).await;
    dump("audit", &audit).await;
}
