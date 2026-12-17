use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{postgres::PgPoolOptions, PgPool, Postgres, Row, Transaction};
use std::{
    collections::HashSet,
    env,
    net::SocketAddr,
    time::{Duration, Instant},
};
use tower_http::limit::RequestBodyLimitLayer;

const SCHEMA: &str = include_str!("../internal/store/schema.sql");

#[derive(Clone)]
struct AppState {
    pool: PgPool,
}

#[derive(Debug)]
struct ApiError(StatusCode, String);

impl ApiError {
    fn bad(message: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, message.into())
    }
    fn not_found() -> Self {
        Self(StatusCode::NOT_FOUND, "not found".into())
    }
    fn conflict(message: impl Into<String>) -> Self {
        Self(StatusCode::CONFLICT, message.into())
    }
    fn internal() -> Self {
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal server error".into(),
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if self.0 == StatusCode::INTERNAL_SERVER_ERROR {
            eprintln!("internal API error: {}", self.1);
        }
        (self.0, Json(serde_json::json!({"error": self.1}))).into_response()
    }
}

#[derive(Debug, Serialize)]
struct Item {
    id: i64,
    sku: String,
    name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    description: String,
    location: String,
    quantity: i32,
    reorder_level: i32,
    low_stock: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn item(row: &sqlx::postgres::PgRow) -> Result<Item, sqlx::Error> {
    let quantity: i32 = row.try_get("quantity")?;
    let reorder_level: i32 = row.try_get("reorder_level")?;
    Ok(Item {
        id: row.try_get("id")?,
        sku: row.try_get("sku")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        location: row.try_get("location")?,
        quantity,
        reorder_level,
        low_stock: reorder_level > 0 && quantity <= reorder_level,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

#[derive(Debug, Serialize)]
struct Movement {
    id: i64,
    item_id: i64,
    #[serde(rename = "type")]
    movement_type: String,
    delta: i32,
    balance: i32,
    #[serde(skip_serializing_if = "String::is_empty")]
    note: String,
    created_at: DateTime<Utc>,
}

fn movement(row: &sqlx::postgres::PgRow) -> Result<Movement, sqlx::Error> {
    Ok(Movement {
        id: row.try_get("id")?,
        item_id: row.try_get("item_id")?,
        movement_type: row.try_get("type")?,
        delta: row.try_get("delta")?,
        balance: row.try_get("balance")?,
        note: row.try_get("note")?,
        created_at: row.try_get("created_at")?,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemInput {
    #[serde(default)]
    sku: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    location: String,
    #[serde(default)]
    quantity: i32,
    #[serde(default)]
    reorder_level: i32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemUpdate {
    #[serde(default)]
    sku: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    location: String,
    #[serde(default)]
    reorder_level: i32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MovementInput {
    #[serde(rename = "type", default)]
    movement_type: String,
    #[serde(default)]
    quantity: i32,
    #[serde(default)]
    note: String,
}

#[derive(Serialize)]
struct Summary {
    total_items: i64,
    total_units: i64,
    low_stock_items: i64,
    total_movements: i64,
}

#[derive(Deserialize)]
struct ItemFilters {
    q: Option<String>,
    low_stock: Option<String>,
}

async fn health(State(s): State<AppState>) -> Result<Json<serde_json::Value>, ApiError> {
    sqlx::query("SELECT 1")
        .execute(&s.pool)
        .await
        .map_err(|_| ApiError::internal())?;
    Ok(Json(serde_json::json!({"status":"ok"})))
}

async fn summary(State(s): State<AppState>) -> Result<Json<Summary>, ApiError> {
    let r = sqlx::query("SELECT COUNT(*) AS n, COALESCE(SUM(quantity),0)::BIGINT AS units, COUNT(*) FILTER (WHERE reorder_level > 0 AND quantity <= reorder_level) AS low FROM items")
        .fetch_one(&s.pool).await.map_err(|_| ApiError::internal())?;
    let total_movements: i64 = sqlx::query("SELECT COUNT(*) AS n FROM movements")
        .fetch_one(&s.pool)
        .await
        .map_err(|_| ApiError::internal())?
        .try_get("n")
        .map_err(|_| ApiError::internal())?;
    Ok(Json(Summary {
        total_items: r.try_get("n").map_err(|_| ApiError::internal())?,
        total_units: r.try_get("units").map_err(|_| ApiError::internal())?,
        low_stock_items: r.try_get("low").map_err(|_| ApiError::internal())?,
        total_movements,
    }))
}

async fn list_items(
    State(s): State<AppState>,
    Query(f): Query<ItemFilters>,
) -> Result<Json<Vec<Item>>, ApiError> {
    let q = f.q.unwrap_or_default().trim().to_lowercase();
    let low = f.low_stock.as_deref() == Some("true");
    let rows = sqlx::query("SELECT id,sku,name,description,location,quantity,reorder_level,created_at,updated_at FROM items WHERE ($1 = '' OR strpos(lower(sku),$1)>0 OR strpos(lower(name),$1)>0 OR strpos(lower(location),$1)>0) AND (NOT $2 OR (reorder_level>0 AND quantity<=reorder_level)) ORDER BY id")
        .bind(q).bind(low).fetch_all(&s.pool).await.map_err(|_| ApiError::internal())?;
    rows.iter()
        .map(item)
        .collect::<Result<Vec<_>, _>>()
        .map(Json)
        .map_err(|_| ApiError::internal())
}

fn normalized(s: String) -> String {
    s.trim().to_uppercase()
}
fn positive_id(id: i64) -> Result<i64, ApiError> {
    if id <= 0 {
        Err(ApiError::bad("id must be a positive integer"))
    } else {
        Ok(id)
    }
}
fn validate_item(
    sku: &str,
    name: &str,
    quantity: Option<i32>,
    reorder: i32,
) -> Result<(), ApiError> {
    if sku.trim().is_empty() {
        return Err(ApiError::bad("sku is required"));
    }
    if name.trim().is_empty() {
        return Err(ApiError::bad("name is required"));
    }
    if quantity.is_some_and(|n| n < 0) {
        return Err(ApiError::bad("quantity cannot be negative"));
    }
    if reorder < 0 {
        return Err(ApiError::bad("reorder_level cannot be negative"));
    }
    Ok(())
}
fn db_write_error(e: sqlx::Error) -> ApiError {
    if let sqlx::Error::Database(d) = &e {
        if d.code().as_deref() == Some("23505") {
            return ApiError::conflict("sku already exists");
        }
    }
    ApiError::internal()
}

async fn create_item(
    State(s): State<AppState>,
    Json(input): Json<ItemInput>,
) -> Result<
    (
        StatusCode,
        [(header::HeaderName, HeaderValue); 1],
        Json<Item>,
    ),
    ApiError,
> {
    validate_item(
        &input.sku,
        &input.name,
        Some(input.quantity),
        input.reorder_level,
    )?;
    let mut tx = s.pool.begin().await.map_err(|_| ApiError::internal())?;
    let row = sqlx::query("INSERT INTO items(sku,name,description,location,quantity,reorder_level) VALUES($1,$2,$3,$4,$5,$6) RETURNING id,sku,name,description,location,quantity,reorder_level,created_at,updated_at")
        .bind(normalized(input.sku)).bind(input.name.trim()).bind(input.description.trim()).bind(input.location.trim()).bind(input.quantity).bind(input.reorder_level).fetch_one(&mut *tx).await.map_err(db_write_error)?;
    let it = item(&row).map_err(|_| ApiError::internal())?;
    if it.quantity > 0 {
        sqlx::query("INSERT INTO movements(item_id,type,delta,balance,note) VALUES($1,'in',$2,$2,'initial stock')").bind(it.id).bind(it.quantity).execute(&mut *tx).await.map_err(|_| ApiError::internal())?;
    }
    tx.commit().await.map_err(|_| ApiError::internal())?;
    let location = HeaderValue::from_str(&format!("/api/items/{}", it.id))
        .map_err(|_| ApiError::internal())?;
    Ok((
        StatusCode::CREATED,
        [(header::LOCATION, location)],
        Json(it),
    ))
}

async fn get_item(State(s): State<AppState>, Path(id): Path<i64>) -> Result<Json<Item>, ApiError> {
    let id = positive_id(id)?;
    let row = sqlx::query("SELECT id,sku,name,description,location,quantity,reorder_level,created_at,updated_at FROM items WHERE id=$1").bind(id).fetch_optional(&s.pool).await.map_err(|_| ApiError::internal())?.ok_or_else(ApiError::not_found)?;
    item(&row).map(Json).map_err(|_| ApiError::internal())
}

async fn update_item(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<ItemUpdate>,
) -> Result<Json<Item>, ApiError> {
    let id = positive_id(id)?;
    validate_item(&input.sku, &input.name, None, input.reorder_level)?;
    let row = sqlx::query("UPDATE items SET sku=$2,name=$3,description=$4,location=$5,reorder_level=$6,updated_at=now() WHERE id=$1 RETURNING id,sku,name,description,location,quantity,reorder_level,created_at,updated_at")
        .bind(id).bind(normalized(input.sku)).bind(input.name.trim()).bind(input.description.trim()).bind(input.location.trim()).bind(input.reorder_level).fetch_optional(&s.pool).await.map_err(db_write_error)?.ok_or_else(ApiError::not_found)?;
    item(&row).map(Json).map_err(|_| ApiError::internal())
}

async fn delete_item(
    State(s): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = positive_id(id)?;
    let r = sqlx::query("DELETE FROM items WHERE id=$1")
        .bind(id)
        .execute(&s.pool)
        .await
        .map_err(|_| ApiError::internal())?;
    if r.rows_affected() == 0 {
        Err(ApiError::not_found())
    } else {
        Ok(StatusCode::NO_CONTENT)
    }
}

async fn item_movements(
    State(s): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<Movement>>, ApiError> {
    let id = positive_id(id)?;
    if sqlx::query("SELECT 1 FROM items WHERE id=$1")
        .bind(id)
        .fetch_optional(&s.pool)
        .await
        .map_err(|_| ApiError::internal())?
        .is_none()
    {
        return Err(ApiError::not_found());
    }
    movements_for(&s.pool, id).await.map(Json)
}
async fn list_movements(State(s): State<AppState>) -> Result<Json<Vec<Movement>>, ApiError> {
    movements_for(&s.pool, 0).await.map(Json)
}
async fn movements_for(pool: &PgPool, id: i64) -> Result<Vec<Movement>, ApiError> {
    let rows = sqlx::query("SELECT id,item_id,type,delta,balance,note,created_at FROM movements WHERE ($1=0 OR item_id=$1) ORDER BY id DESC LIMIT 1000").bind(id).fetch_all(pool).await.map_err(|_| ApiError::internal())?;
    rows.iter()
        .map(movement)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ApiError::internal())
}

async fn record_movement(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<MovementInput>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let id = positive_id(id)?;
    let mut tx: Transaction<'_, Postgres> =
        s.pool.begin().await.map_err(|_| ApiError::internal())?;
    let row = sqlx::query("SELECT quantity FROM items WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::not_found)?;
    let current: i32 = row.try_get("quantity").map_err(|_| ApiError::internal())?;
    let delta = match input.movement_type.as_str() {
        "in" if input.quantity > 0 => input.quantity,
        "out" if input.quantity > 0 && input.quantity <= current => -input.quantity,
        "out" if input.quantity > current => return Err(ApiError::conflict("insufficient stock")),
        "adjust" if input.quantity >= 0 => input
            .quantity
            .checked_sub(current)
            .ok_or_else(ApiError::internal)?,
        "in" | "out" => return Err(ApiError::bad("quantity must be greater than 0")),
        "adjust" => return Err(ApiError::bad("quantity cannot be negative")),
        _ => return Err(ApiError::bad("type must be one of: in, out, adjust")),
    };
    let balance = current
        .checked_add(delta)
        .ok_or_else(|| ApiError::bad("quantity is too large"))?;
    let row = sqlx::query("UPDATE items SET quantity=$2,updated_at=now() WHERE id=$1 RETURNING id,sku,name,description,location,quantity,reorder_level,created_at,updated_at").bind(id).bind(balance).fetch_one(&mut *tx).await.map_err(|_| ApiError::internal())?;
    let it = item(&row).map_err(|_| ApiError::internal())?;
    let mrow = sqlx::query("INSERT INTO movements(item_id,type,delta,balance,note) VALUES($1,$2,$3,$4,$5) RETURNING id,item_id,type,delta,balance,note,created_at")
        .bind(id).bind(input.movement_type).bind(delta).bind(balance).bind(input.note.trim()).fetch_one(&mut *tx).await.map_err(|_| ApiError::internal())?;
    let m = movement(&mrow).map_err(|_| ApiError::internal())?;
    tx.commit().await.map_err(|_| ApiError::internal())?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({"movement":m,"item":it})),
    ))
}

async fn cors(req: axum::http::Request<axum::body::Body>, next: Next) -> Response {
    let allow: HashSet<String> = env::var("CORS_ORIGIN")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let preflight = req.method() == Method::OPTIONS;
    let mut response = if preflight {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(req).await
    };
    let headers = response.headers_mut();
    if allow.is_empty() {
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
    } else if allow.contains(origin.trim_end_matches('/')) {
        if let Ok(value) = HeaderValue::from_str(&origin) {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        }
        headers.append(header::VARY, HeaderValue::from_static("Origin"));
    }
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, PUT, DELETE, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type, Authorization"),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("600"),
    );
    response
}

async fn request_logger(req: axum::http::Request<axum::body::Body>, next: Next) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let started = Instant::now();
    let response = next.run(req).await;
    eprintln!(
        "{method} {path} -> {} ({:?})",
        response.status().as_u16(),
        started.elapsed()
    );
    response
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let database_url = env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://warehouse@127.0.0.1:5433/warehouse?sslmode=disable".to_owned()
    });
    let port: u16 = env::var("PORT").unwrap_or_else(|_| "8080".into()).parse()?;
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .idle_timeout(Duration::from_secs(300))
        .connect(&database_url)
        .await?;
    sqlx::raw_sql(SCHEMA).execute(&pool).await?;
    let state = AppState { pool };
    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/summary", get(summary))
        .route("/api/items", get(list_items).post(create_item))
        .route(
            "/api/items/:id",
            get(get_item).put(update_item).delete(delete_item),
        )
        .route(
            "/api/items/:id/movements",
            get(item_movements).post(record_movement),
        )
        .route("/api/movements", get(list_movements))
        .with_state(state)
        .layer(RequestBodyLimitLayer::new(1 << 20))
        .layer(middleware::from_fn(request_logger))
        .layer(middleware::from_fn(cors));
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("warehouse tracker API listening on {addr}");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("failed to register SIGTERM handler");
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = terminate.recv() => {} }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
