use sqlx::{PgExecutor, query_scalar};

pub async fn exists(executor: impl PgExecutor<'_>, id: i32) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM users WHERE id = $1) AS "exists!""#,
        id
    )
    .fetch_one(executor)
    .await
}

pub async fn id_by_email(
    executor: impl PgExecutor<'_>,
    email: &str,
) -> Result<Option<i32>, sqlx::Error> {
    query_scalar!("SELECT id FROM users WHERE email = $1", email)
        .fetch_optional(executor)
        .await
}
