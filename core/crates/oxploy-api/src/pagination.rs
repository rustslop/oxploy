//! Pagination extractor and response wrapper.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use serde::{Deserialize, Serialize};

/// Default page size.
const DEFAULT_PAGE_SIZE: usize = 50;
/// Maximum page size.
const MAX_PAGE_SIZE: usize = 200;
/// Maximum page number, so that no offset computed from a page overflows the database's.
pub const MAX_PAGE: usize = 1_000_000_000;

/// Query parameters for paginated list endpoints.
#[derive(Debug, Clone, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct PaginationParams {
    /// Page number (1-based).
    #[serde(default = "default_page", deserialize_with = "page_number")]
    pub page: usize,
    /// Items per page.
    #[serde(default = "default_page_size", deserialize_with = "page_size")]
    pub per_page: usize,
}

fn default_page() -> usize {
    1
}

fn page_number<'de, D: serde::Deserializer<'de>>(from: D) -> Result<usize, D::Error> {
    Ok(usize::deserialize(from)?.clamp(1, MAX_PAGE))
}

fn page_size<'de, D: serde::Deserializer<'de>>(from: D) -> Result<usize, D::Error> {
    Ok(usize::deserialize(from)?.clamp(1, MAX_PAGE_SIZE))
}

fn default_page_size() -> usize {
    DEFAULT_PAGE_SIZE
}

impl PaginationParams {
    /// Calculate the SQL OFFSET.
    pub fn offset(&self) -> u64 {
        (self.page.saturating_sub(1) as u64).saturating_mul(self.per_page as u64)
    }

    /// The 0-based page, for a paginator that counts from there.
    pub fn page_index(&self) -> u64 {
        (self.page.clamp(1, MAX_PAGE) - 1) as u64
    }

    /// Get the effective limit (clamped to MAX_PAGE_SIZE).
    pub fn limit(&self) -> u64 {
        self.per_page.clamp(1, MAX_PAGE_SIZE) as u64
    }

    /// Default pagination (page 1, 50 per page).
    pub fn default_params() -> Self {
        Self { page: 1, per_page: DEFAULT_PAGE_SIZE }
    }

    /// Parse from a query string.
    fn from_query_str(s: &str) -> Self {
        let mut page = 1usize;
        let mut per_page = DEFAULT_PAGE_SIZE;
        for pair in s.split('&') {
            if let Some((key, value)) = pair.split_once('=') {
                match key {
                    "page" => {
                        if let Ok(v) = value.parse::<usize>() {
                            page = v.clamp(1, MAX_PAGE);
                        }
                    }
                    "per_page" | "perPage" => {
                        if let Ok(v) = value.parse::<usize>() {
                            per_page = v.clamp(1, MAX_PAGE_SIZE);
                        }
                    }
                    _ => {}
                }
            }
        }
        Self { page, per_page }
    }
}

impl FromRequestParts<()> for PaginationParams {
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &(),
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let query_str = parts.uri.query().unwrap_or("");
        let params = Self::from_query_str(query_str);
        std::future::ready(Ok(params))
    }
}

/// Wrapper for paginated responses.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PaginatedResponse<T> {
    /// The items on this page.
    pub data: Vec<T>,
    /// Current page number.
    pub page: usize,
    /// Items per page.
    pub per_page: usize,
    /// Total item count.
    pub total: usize,
    /// Total number of pages.
    pub total_pages: usize,
}

impl<T> PaginatedResponse<T> {
    /// Create a new paginated response from a full list.
    /// Slices the list according to the pagination params.
    pub fn from_slice(items: Vec<T>, params: &PaginationParams, total: usize) -> Self {
        let per_page = params.per_page.clamp(1, MAX_PAGE_SIZE);
        let total_pages = total.div_ceil(per_page);
        let offset = params.page.saturating_sub(1).saturating_mul(per_page);
        let data: Vec<T> = items.into_iter().skip(offset).take(per_page).collect();
        Self { data, page: params.page, per_page, total, total_pages }
    }

    /// Create a paginated response from already-paginated data.
    pub fn new(data: Vec<T>, params: &PaginationParams, total: usize) -> Self {
        let per_page = params.per_page.clamp(1, MAX_PAGE_SIZE);
        let total_pages = total.div_ceil(per_page);
        Self { data, page: params.page, per_page, total, total_pages }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pagination_offset() {
        let p = PaginationParams { page: 3, per_page: 20 };
        assert_eq!(p.offset(), 40);
    }

    #[test]
    fn pagination_limit_clamped() {
        let p = PaginationParams { page: 1, per_page: 500 };
        assert_eq!(p.limit(), 200);
    }

    #[test]
    fn paginated_response_from_slice() {
        let items: Vec<i32> = (1..=100).collect();
        let params = PaginationParams { page: 2, per_page: 10 };
        let resp = PaginatedResponse::from_slice(items, &params, 100);
        assert_eq!(resp.data, vec![11, 12, 13, 14, 15, 16, 17, 18, 19, 20]);
        assert_eq!(resp.page, 2);
        assert_eq!(resp.total_pages, 10);
    }

    #[test]
    fn paginated_response_last_page() {
        let items: Vec<i32> = (1..=15).collect();
        let params = PaginationParams { page: 2, per_page: 10 };
        let resp = PaginatedResponse::from_slice(items, &params, 15);
        assert_eq!(resp.data.len(), 5);
        assert_eq!(resp.total_pages, 2);
    }

    #[test]
    fn parse_from_query_string() {
        let p = PaginationParams::from_query_str("page=3&per_page=25");
        assert_eq!(p.page, 3);
        assert_eq!(p.per_page, 25);
    }

    #[test]
    fn a_query_extractor_clamps_what_it_reads() {
        let uri: axum::http::Uri = "/x?page=18446744073709551615&per_page=0".parse().expect("uri");
        let axum::extract::Query(params) =
            axum::extract::Query::<PaginationParams>::try_from_uri(&uri).expect("query");
        assert_eq!(params.page, MAX_PAGE);
        assert_eq!(params.per_page, 1);
        assert_eq!(params.limit(), 1);
        let unclamped = PaginationParams { page: usize::MAX, per_page: 0 };
        assert_eq!(unclamped.limit(), 1);
        assert_eq!(PaginatedResponse::from_slice(vec![1], &unclamped, 1).data, Vec::<i32>::new());
    }

    #[test]
    fn parse_from_empty_query() {
        let p = PaginationParams::from_query_str("");
        assert_eq!(p.page, 1);
        assert_eq!(p.per_page, DEFAULT_PAGE_SIZE);
    }
}
