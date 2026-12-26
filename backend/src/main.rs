pub(crate) mod analysis;
mod config;
mod crypto;
pub(crate) mod db;

mod auth;
mod cluster;
mod http;
pub(crate) mod integrity;
mod logo;
mod openapi;
mod registration;
pub(crate) mod resources;
pub(crate) mod routes;
pub(crate) mod service;
mod shutdown;
pub(crate) mod templates;
mod utils;

use crate::auth::oauth::AuthService;
use crate::config::BackendConfig;
use crate::db::database::BackendDatabaseHost;
use crate::db::node::BackendNode;
use crate::routes::RouteBackends;
use crate::templates::TemplateInner;
use crate::templates::games::arma_reforger::ArmaReforgerTemplate;
use crate::templates::games::enshrouded::EnshroudedTemplate;
use crate::templates::games::hytale::HytaleTemplate;
use crate::templates::games::minecraft_bedrock::MinecraftBedrockTemplate;
use crate::templates::games::satisfactory::SatisfactoryTemplate;
use crate::templates::games::teamspeak::TeamSpeakTemplate;
use crate::templates::generic::go::GoTemplate;
use crate::templates::generic::java::JavaTemplate;
use crate::templates::generic::javascript::JavascriptTemplate;
use crate::templates::generic::python::PythonTemplate;
use crate::templates::generic::rust::RustTemplate;
use crate::templates::generic::web::WebTemplate;
use core::time::Duration;
use ed25519_dalek::SigningKey;
use redis::aio::ConnectionManager as CacheConnectionManager;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use std::collections::HashMap;
use std::env;
use std::path::PathBuf;
use std::sync::Arc;
use templates::games::minecraft::MinecraftTemplate;
use templates::games::minecraft_proxy::MinecraftProxyTemplate;
use tokio::sync::{Mutex, RwLock};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use uuid::Uuid;
use zelus_keys::rcgen::KeyPair;
use zelus_keys::{BackendKey, DaemonRootKey};

pub const CACHE_KEY_PREFIX: &str = "novium:";

#[derive(Clone)]
pub(crate) struct Backend {
    pub(crate) instance: Uuid,
    pub(crate) database: Arc<PgPool>,
    pub(crate) cache: CacheConnectionManager,
    pub(crate) auth: Arc<AuthService>,

    pub(crate) config: Arc<BackendConfig>,
    pub(crate) nodes: Arc<RwLock<HashMap<Uuid, Arc<BackendNode>>>>,
    pub(crate) database_hosts: Arc<RwLock<HashMap<Uuid, Arc<BackendDatabaseHost>>>>,

    pub(crate) http_client: reqwest::Client,
    pub(crate) curseforge_api_key: Option<Arc<str>>,

    pub(crate) route_backends: Arc<RouteBackends>,

    pub(crate) templates: Arc<RwLock<HashMap<String, Arc<dyn TemplateInner + Send + Sync>>>>,

    pub(crate) modpack_jobs:
        Arc<RwLock<HashMap<crate::db::server::ServerId, crate::service::modpack::ModpackJob>>>,

    pub(crate) integrity: Arc<RwLock<crate::integrity::IntegrityRun>>,

    pub(crate) jobs: Arc<Mutex<JoinSet<()>>>,
    pub(crate) shutdown: CancellationToken,

    pub(crate) root_key: Arc<DaemonRootKey>,
    pub(crate) root_privkey: Arc<KeyPair>,
    pub(crate) user_key: SigningKey,
    pub(crate) key: Arc<BackendKey>,
}

pub fn main() {
    let reg = tracing_subscriber::registry()
        .with(tracing_subscriber::filter::LevelFilter::from_level(
            if cfg!(debug_assertions) || env::var("DEBUG").unwrap_or_default().eq("1") {
                tracing::Level::DEBUG
            } else {
                tracing::Level::INFO
            },
        ))
        .with(tracing_subscriber::fmt::layer());

    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("Unable to install default crypto provider");

    #[cfg(not(debug_assertions))]
    let guard = {
        reg.with(sentry::integrations::tracing::layer()).init();
        let sentry = sentry::init((env::var("BACKEND_SENTRY_DSN").ok(), {
            let mut options = sentry::ClientOptions::default();
            options.release = sentry::release_name!();
            options
        }));
        if sentry.is_enabled() {
            info!("Enabled Sentry integration");
        }
        sentry
    };
    #[cfg(debug_assertions)]
    reg.init();

    main0();

    #[cfg(not(debug_assertions))]
    drop(guard);
}

async fn load_templates(backend: &Backend) {
    let mut templates = backend.templates.write().await;
    let skip_cache_update = backend.config.skip_template_cache_update;

    if skip_cache_update {
        info!("Template cache updates are disabled");
    }

    let minecraft = MinecraftTemplate;
    minecraft
        .init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize minecraft template");
    templates.insert(minecraft.id().to_owned(), Arc::new(minecraft));

    let minecraft_proxy = MinecraftProxyTemplate;
    minecraft_proxy
        .init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize minecraft proxy template");
    templates.insert(minecraft_proxy.id().to_owned(), Arc::new(minecraft_proxy));

    let minecraft_bedrock = MinecraftBedrockTemplate;
    minecraft_bedrock
        .init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize minecraft bedrock template");
    templates.insert(
        minecraft_bedrock.id().to_owned(),
        Arc::new(minecraft_bedrock),
    );

    let go = GoTemplate;
    go.init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize go template");
    templates.insert(go.id().to_owned(), Arc::new(go));

    let java = JavaTemplate;
    java.init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize java template");
    templates.insert(java.id().to_owned(), Arc::new(java));

    let javascript = JavascriptTemplate;
    javascript
        .init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize javascript template");
    templates.insert(javascript.id().to_owned(), Arc::new(javascript));

    let python = PythonTemplate;
    python
        .init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize python template");
    templates.insert(python.id().to_owned(), Arc::new(python));

    let rust = RustTemplate;
    rust.init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize rust template");
    templates.insert(rust.id().to_owned(), Arc::new(rust));

    let web = WebTemplate;
    web.init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize web template");
    templates.insert(web.id().to_owned(), Arc::new(web));

    let satisfactory = SatisfactoryTemplate;
    satisfactory
        .init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize satisfactory template");
    templates.insert(satisfactory.id().to_owned(), Arc::new(satisfactory));

    let enshrouded = EnshroudedTemplate;
    enshrouded
        .init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize enshrouded template");
    templates.insert(enshrouded.id().to_owned(), Arc::new(enshrouded));

    let arma_reforger = ArmaReforgerTemplate;
    arma_reforger
        .init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize arma reforger template");
    templates.insert(arma_reforger.id().to_owned(), Arc::new(arma_reforger));

    let hytale = HytaleTemplate;
    hytale
        .init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize hytale template");
    templates.insert(hytale.id().to_owned(), Arc::new(hytale));

    let teamspeak = TeamSpeakTemplate;
    teamspeak
        .init(backend.cache.clone(), skip_cache_update)
        .await
        .expect("Unable to initialize teamspeak template");
    templates.insert(teamspeak.id().to_owned(), Arc::new(teamspeak));
}

#[tokio::main]
async fn main0() {
    info!("Starting Backend on version {}", env!("GIT_HASH"));

    let data_dir =
        env::var_os("BACKEND_DATA_DIR").map_or_else(|| PathBuf::from("."), PathBuf::from);

    info!("Using data directory {}", data_dir.display());

    let config = BackendConfig::from_env().expect("Unable to load configuration");

    let database = Arc::new(loop {
        match PgPoolOptions::new()
            .max_connections(5)
            .connect(&config.database_url)
            .await
        {
            Ok(conn) => break conn,
            Err(err) => {
                warn!("Postgres connection attempt failed: {err:?}");
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    });

    sqlx::migrate!("./migrations")
        .run(&*database)
        .await
        .expect("Unable to run migrations");

    let (root_key, root_privkey, user_key, backend_key) =
        crypto::load_keys(&database, &data_dir).await;

    let cache = loop {
        let client = redis::Client::open(&*config.cache_url).expect("Invalid cache url");
        match CacheConnectionManager::new(client).await {
            Ok(conn) => {
                break conn;
            }
            Err(err) => {
                warn!("Cache connection attempt failed: {err:?}");
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    };

    let curseforge_api_key = config.resources.curseforge_api_key.clone();
    if curseforge_api_key.is_none() {
        info!("No CurseForge API key configured; the CurseForge provider stays disabled");
    }

    let http_client = reqwest::Client::builder()
        .user_agent(concat!("novium-backend/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .build()
        .expect("Unable to build HTTP client");

    let route_backends = RouteBackends::new(&config.routes, &http_client);

    let backend = Backend {
        instance: Uuid::new_v4(),
        database,
        cache,
        auth: Arc::new(AuthService::new(&config.auth).expect("Unable to build AuthService")),

        config: Arc::new(config),
        nodes: Arc::default(),
        database_hosts: Arc::default(),

        http_client,
        curseforge_api_key: curseforge_api_key.map(Arc::from),

        route_backends: Arc::new(route_backends),

        templates: Arc::default(),
        modpack_jobs: Arc::default(),
        integrity: Arc::default(),

        jobs: Arc::default(),
        shutdown: CancellationToken::new(),

        root_key,
        root_privkey: Arc::new(root_privkey),
        key: Arc::new(backend_key),
        user_key,
    };

    backend
        .reload(None)
        .await
        .expect("Unable to load the nodes and database hosts");

    backend.spawn_cluster_sync();

    info!("Initializing Templates...");

    load_templates(&backend).await;

    backend.spawn_session_cleanup();
    backend.spawn_route_domain_verification();
    backend.spawn_route_domain_certificates();
    backend.spawn_database_backup_jobs();
    backend.spawn_server_analysis_watch();

    info!("Starting Webserver...");

    backend.hook_signals();

    backend
        .serve_http()
        .await
        .expect("Unable to serve http server");

    info!("Shutting backend down...");
    backend.jobs.lock().await.shutdown().await;
    info!("Backend shutdown complete");
}

#[cfg(all(not(debug_assertions), feature = "auth_dev"))]
compile_error!("Dev auth cannot be enabled in production builds!");
