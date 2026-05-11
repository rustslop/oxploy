#![doc = include_str!("../README.md")]
#![warn(missing_docs)]

pub mod error;
pub mod extractors;
pub mod routers;
pub mod state;
pub mod ws;

/// Build the complete Axum application router.
pub fn app(state: state::AppState) -> axum::Router {
    let api = routers::build_api_v1(state.clone());
    let ws = routers::build_ws_router(state.clone());
    axum::Router::new()
        .merge(routers::health::router())
        .nest("/api/v1", api)
        .merge(ws)
        .with_state(state)
}
