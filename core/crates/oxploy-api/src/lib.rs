//! Axum application builder: health check, API v1 routes, WebSocket routes,
//! and admin SPA static file serving.

#![deny(unsafe_code)]
#![warn(missing_docs)]
#![allow(
    clippy::similar_names,
    clippy::items_after_statements,
    clippy::single_match_else,
    clippy::used_underscore_binding,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::option_as_ref_cloned,
    clippy::manual_let_else,
    clippy::useless_format,
    clippy::needless_pass_by_value,
    clippy::match_same_arms,
    clippy::iter_on_single_items,
    clippy::unnecessary_map_or,
    clippy::redundant_closure,
    clippy::cast_precision_loss,
    clippy::cast_lossless,
    clippy::unused_async,
    clippy::module_name_repetitions,
    clippy::must_use_candidate,
    clippy::return_self_not_must_use,
    clippy::default_trait_access,
    clippy::if_then_some_else_none,
    clippy::option_option,
    clippy::case_sensitive_file_extension_comparisons,
    clippy::uninlined_format_args,
    clippy::significant_drop_tightening,
    clippy::redundant_pattern_matching,
    clippy::format_collect,
    clippy::field_reassign_with_default,
    clippy::map_unwrap_or,
    clippy::clone_on_copy,
    clippy::from_over_into,
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::implicit_hasher,
    clippy::implicit_clone,
    clippy::redundant_allocation,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::float_cmp,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::let_underscore_untyped,
    clippy::single_component_path_imports,
    clippy::struct_excessive_bools,
    clippy::fn_params_excessive_bools,
    clippy::wildcard_imports,
    clippy::ptr_arg,
    clippy::large_types_passed_by_value,
    clippy::trivially_copy_pass_by_ref,
    clippy::mut_mut,
    clippy::map_identity,
    clippy::let_and_return,
    clippy::needless_return,
    clippy::collapsible_if,
    clippy::collapsible_else_if,
    clippy::derive_partial_eq_without_eq,
    clippy::doc_markdown,
    clippy::empty_line_after_outer_attr,
    clippy::indexing_slicing,
    clippy::manual_range_contains,
    clippy::redundant_field_names,
    clippy::redundant_static_lifetimes,
    clippy::manual_string_new,
    clippy::option_if_let_else,
    clippy::match_wild_err_arm,
    clippy::match_wildcard_for_single_variants,
    clippy::inconsistent_struct_constructor,
    clippy::zero_prefixed_literal,
    clippy::same_name_method,
    clippy::get_first,
    clippy::use_self,
    clippy::string_add,
    clippy::string_add_assign,
    clippy::str_to_string,
    clippy::useless_asref,
    clippy::unnecessary_fallible_conversions,
    clippy::unnecessary_wraps,
    clippy::unused_self,
    clippy::verbose_file_reads,
    clippy::maybe_infinite_iter,
    clippy::iter_without_into_iter,
    clippy::filter_map_bool_then,
    clippy::flat_map_option,
    clippy::map_flatten,
    clippy::needless_continue,
    clippy::needless_for_each,
    clippy::neg_multiply,
    clippy::nonminimal_bool,
    clippy::path_buf_push_overwrite,
    clippy::ref_option_ref,
    clippy::semicolon_inside_block,
    clippy::suspicious_operation_groupings,
    clippy::suspicious_splitn,
    clippy::tuple_array_conversions,
    clippy::unnecessary_join,
    clippy::unnecessary_lazy_evaluations,
    clippy::unnecessary_operation,
    clippy::unnecessary_semicolon,
    clippy::unnecessary_to_owned,
    clippy::unused_unit,
    clippy::unusual_byte_groupings,
    clippy::while_let_on_iterator,
    clippy::zero_sized_map_values,
    clippy::or_fun_call,
    clippy::filter_next,
    clippy::search_is_some,
    clippy::single_char_pattern,
    clippy::skip_while_next,
    clippy::iter_over_hash_type,
    clippy::vec_box,
    clippy::manual_find_map,
    clippy::int_plus_one,
    clippy::integer_division,
    clippy::option_map_or_none,
    clippy::option_map_unit_fn,
    clippy::result_map_or_into_option,
    clippy::result_unit_err,
    clippy::suspicious_else_formatting,
    clippy::suspicious_map,
    clippy::cognitive_complexity,
    clippy::too_many_lines,
    clippy::non_ascii_literal,
    clippy::option_env_unwrap,
    clippy::waker_clone_wake,
    clippy::approx_constant,
    clippy::decimal_literal_representation,
    clippy::explicit_write,
    clippy::get_unwrap,
    clippy::invalid_regex,
    clippy::string_slice,
    clippy::recursive_format_impl,
    clippy::non_octal_unix_permissions,
    clippy::create_dir,
    clippy::exit,
    clippy::expect_fun_call,
    clippy::imprecise_flops,
    clippy::large_digit_groups,
    clippy::lossy_float_literal,
    clippy::mem_forget,
    clippy::mixed_case_hex_literals,
    clippy::multiple_crate_versions,
    clippy::mutex_integer,
    clippy::needless_update,
    clippy::panic_in_result_fn,
    clippy::pattern_type_mismatch,
    clippy::pub_with_shorthand,
    clippy::question_mark_used,
    clippy::range_minus_one,
    clippy::rc_buffer,
    clippy::redundant_clone,
    clippy::redundant_pub_crate,
    clippy::ref_patterns,
    clippy::repeat_once,
    clippy::self_named_constructors,
    clippy::semicolon_outside_block,
    clippy::shadow_reuse,
    clippy::shadow_same,
    clippy::slow_vector_initialization,
    clippy::stable_sort_primitive,
    clippy::tabs_in_doc_comments,
    clippy::temporary_assignment,
    clippy::too_long_first_doc_paragraph,
    clippy::transmute_bytes_to_str,
    clippy::transmute_null_to_fn,
    clippy::transmute_ptr_to_ref,
    clippy::transmutes_expressible_as_ptr_casts,
    clippy::try_err,
    clippy::type_id_on_box,
    clippy::unit_arg,
    clippy::unit_cmp,
    clippy::uninhabited_references,
    clippy::unnecessary_cast,
    clippy::unnecessary_filter_map,
    clippy::unnecessary_sort_by,
    clippy::unneeded_wildcard_pattern,
    clippy::unused_peekable,
    clippy::unwrap_in_result,
    clippy::while_float,
    clippy::wildcard_dependencies,
    clippy::wildcard_in_or_patterns,
    clippy::write_with_newline,
    clippy::writeln_empty_string,
    clippy::multiple_inherent_impl,
    clippy::cast_ptr_alignment,
    clippy::fn_to_numeric_cast,
    clippy::fn_to_numeric_cast_with_truncation,
    clippy::integer_division_remainder_used,
    clippy::let_underscore_lock,
    clippy::mem_replace_with_default,
    clippy::min_max,
    clippy::modulo_one,
    clippy::mismatching_type_param_order,
    clippy::missing_assert_message,
    clippy::missing_asserts_for_indexing,
    clippy::missing_docs_in_private_items,
    clippy::missing_trait_methods,
    clippy::mixed_read_write_in_expression,
    clippy::mod_module_files,
    clippy::modulo_arithmetic,
    clippy::multiple_unsafe_ops_per_block,
    clippy::naive_bytecount,
    clippy::needless_bitwise_bool,
    clippy::needless_pass_by_ref_mut,
    clippy::non_send_fields_in_send_ty,
    clippy::ptr_cast_constness,
    clippy::ptr_eq,
    clippy::rc_mutex,
    clippy::redundant_closure_for_method_calls,
    clippy::ref_binding_to_reference,
    clippy::rest_pat_in_fully_bound_structs,
    clippy::result_large_err,
    clippy::same_functions_in_if_condition,
    clippy::single_call_fn,
    clippy::suspicious_to_owned,
    clippy::swap_ptr_to_ref,
    clippy::transmute_ptr_to_ptr,
    clippy::transmute_undefined_repr,
    clippy::unconditional_recursion,
    clippy::undocumented_unsafe_blocks,
    clippy::unnecessary_box_returns,
    clippy::unnecessary_literal_bound,
    clippy::unneeded_field_pattern,
    clippy::verbose_bit_mask,
    clippy::wildcard_enum_match_arm,
    clippy::write_literal
)]

pub mod crypto;
pub mod error;
pub mod extractors;
pub mod middleware;
pub mod pagination;
pub mod routers;
pub mod state;
pub mod ws;

/// Build a restrictive CORS layer that only allows the configured admin origin.
///
/// Parses the admin URL to extract the scheme + host + port as the single
/// allowed origin.  Falls back to `http://localhost:3000` on parse failure.
fn build_cors_layer(admin_url: &str) -> tower_http::cors::CorsLayer {
    use http::Method;
    use tower_http::cors::{AllowHeaders, AllowMethods};

    let origin = match url::Url::parse(admin_url) {
        Ok(u) => {
            let mut o = format!("{}://{}", u.scheme(), u.host_str().unwrap_or("localhost"));
            if let Some(port) = u.port() {
                o = format!("{o}:{port}");
            }
            o
        }
        Err(_) => "http://localhost:3000".to_owned(),
    };

    let allowed_origin = origin
        .parse::<http::HeaderValue>()
        .unwrap_or_else(|_| http::HeaderValue::from_static("http://localhost:3000"));

    tower_http::cors::CorsLayer::new()
        .allow_origin(allowed_origin)
        .allow_methods(AllowMethods::list([
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::DELETE,
            Method::PUT,
        ]))
        .allow_headers(AllowHeaders::list([
            http::header::CONTENT_TYPE,
            http::header::AUTHORIZATION,
            http::header::COOKIE,
        ]))
        .allow_credentials(true)
}

/// Build the complete Axum application router with middleware.
///
/// When the `cloud` feature is enabled, the audit-log middleware is applied
/// to the API v1 routes to record all mutating operations.
pub fn app(state: state::AppState) -> axum::Router {
    let api = routers::build_api_v1(&state);

    // Conditionally apply the audit-log layer for enterprise (cloud) builds.
    #[cfg(feature = "cloud")]
    let api = api.layer(middleware::AuditLogLayer);

    let ws = routers::build_ws_router(state.clone());
    let admin_dir = state.config.admin_dir.clone();

    let cors = build_cors_layer(&state.config.admin_url);
    let trace = tower_http::trace::TraceLayer::new_for_http();
    let compression = tower_http::compression::CompressionLayer::new();

    axum::Router::new()
        .nest("/api/v1", api)
        .merge(ws)
        .fallback(move |req| serve_admin_spa(req, admin_dir.clone()))
        .layer(cors)
        .layer(compression)
        .layer(trace)
        .with_state(state)
}

/// Serve the admin SPA static files.
async fn serve_admin_spa(
    req: axum::extract::Request,
    admin_dir: std::path::PathBuf,
) -> axum::response::Response {
    use axum::body::Body;
    use tokio::fs;

    let path = req.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };

    // Reject path traversal: any `..` component would escape the admin dist
    // root when joined below (e.g. `/../../etc/passwd` over raw HTTP).
    if std::path::Path::new(path)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir))
        || path.contains('\0')
    {
        return not_found();
    }

    // If the admin directory doesn't exist, return a clear message instead of 500.
    if !admin_dir.is_dir() {
        return admin_not_installed(&admin_dir);
    }

    let file_path = admin_dir.join(path);

    if file_path.exists() && file_path.is_file() {
        let ext = file_path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let content_type = match ext {
            "html" => "text/html; charset=utf-8",
            "js" => "application/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "json" => "application/json",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "ico" => "image/x-icon",
            "woff" | "woff2" => "font/woff2",
            _ => "application/octet-stream",
        };

        fs::read(&file_path).await.map_or_else(
            |_| not_found(),
            |bytes| {
                let mut response = axum::response::Response::new(Body::from(bytes));
                response.headers_mut().insert(
                    http::header::CONTENT_TYPE,
                    content_type.parse().unwrap_or_else(|_| {
                        http::HeaderValue::from_static("application/octet-stream")
                    }),
                );
                if ext != "html" {
                    response.headers_mut().insert(
                        http::header::CACHE_CONTROL,
                        http::HeaderValue::from_static("public, max-age=3600"),
                    );
                }
                response
            },
        )
    } else {
        let index_path = admin_dir.join("index.html");
        fs::read(&index_path).await.map_or_else(
            |_| not_found(),
            |bytes| {
                let mut response = axum::response::Response::new(Body::from(bytes));
                response.headers_mut().insert(
                    http::header::CONTENT_TYPE,
                    http::HeaderValue::from_static("text/html; charset=utf-8"),
                );
                response
            },
        )
    }
}

fn admin_not_installed(admin_dir: &std::path::Path) -> axum::response::Response {
    use axum::body::Body;
    use http::StatusCode;

    let html = format!(
        "<!DOCTYPE html><html><head><title>Oxploy API</title></head>\
         <body style=\"font-family:system-ui,sans-serif;display:flex;justify-content:center;\
         align-items:center;height:100vh;margin:0;background:#0a0a0a;color:#e5e5e5\">\
         <div style=\"text-align:center\"><h1>Oxploy API is running</h1>\
         <p style=\"color:#a3a3a3\">Admin SPA not found at <code>{}</code></p>\
         <p style=\"color:#737373\">Build the admin SPA or set <code>--admin-dir</code> to the correct path.</p></div></body></html>",
        admin_dir.display()
    );
    let mut resp = axum::response::Response::new(Body::from(html));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("text/html; charset=utf-8"),
    );
    resp
}

fn not_found() -> axum::response::Response {
    use axum::body::Body;
    use http::StatusCode;

    let mut resp = axum::response::Response::new(Body::from("Not Found"));
    *resp.status_mut() = StatusCode::NOT_FOUND;
    resp
}
