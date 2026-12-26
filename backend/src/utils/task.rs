use futures::future::BoxFuture;
use sqlx::{Connection as _, PgPool, Postgres, Transaction};

pub async fn detached<F>(future: F) -> F::Output
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(future)
        .await
        .expect("a detached task panicked")
}

pub async fn detached_transaction<F, R, E>(database: &PgPool, callback: F) -> Result<R, E>
where
    for<'c> F: FnOnce(&'c mut Transaction<'_, Postgres>) -> BoxFuture<'c, Result<R, E>>
        + Send
        + Sync
        + 'static,
    R: Send + 'static,
    E: From<sqlx::Error> + Send + 'static,
{
    let mut conn = database.acquire().await?;
    detached(async move { conn.transaction(callback).await }).await
}
