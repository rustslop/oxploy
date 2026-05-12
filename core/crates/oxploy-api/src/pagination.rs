//! Pagination extractor and response wrapper.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use serde::{Deserialize, Serialize};

/// Default page size.
const DEFAULT_PAGE_SIZE: usize = 50;
/// Maximum page size.
const MAX_PAGE_SIZE: usize = 200;

/// Query parameters for paginated list endpoints.
#[derive(Debug, Clone, Deserialize)]
pub struct PaginationParams {
    /// Page number (1-based).
    #[serde(default = "default_page")]
    pub page: usize,
    /// Items per page.
    #[serde(default = "default_page_size")]
    pub per_page: usize,
}

fn default_page() -> usize {
    1
}

fn default_page_size() -> usize {
    DEFAULT_PAGE_SIZE
}

impl PaginationParams {
    /// Calculate the SQL OFFSET.
    pub fn offset(&self) -> u64 {
        self.page.saturating_sub(1) as u64 * self.per_page as u64
    }

    /// Get the effective limit (clamped to MAX_PAGE_SIZE).
    pub fn limit(&self) -> u64 {
        self.per_page.min(MAX_PAGE_SIZE) as u64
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
                            page = v.max(1);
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

    fn from_request_parts(parts: &mut Parts, _state: &()) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let query_str = parts.uri.query().unwrap_or("");
        let params = Self::from_query_str(query_str);
        std::future::ready(Ok(params))
    }
}

/// Wrapper for paginated responses.
#[derive(Debug, Serialize)]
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
        let offset = params.page.saturating_sub(1) * per_page;
        let data: Vec<T> = items.into_iter().skip(offset).take(per_page).collect();
        Self {
            data,
            page: params.page,
            per_page,
            total,
            total_pages,
        }
    }

    /// Create a paginated response from already-paginated data.
    pub fn new(data: Vec<T>, params: &PaginationParams, total: usize) -> Self {
        let per_page = params.per_page.clamp(1, MAX_PAGE_SIZE);
        let total_pages = total.div_ceil(per_page);
        Self {
            data,
            page: params.page,
            per_page,
            total,
            total_pages,
        }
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
    fn parse_from_empty_query() {
        let p = PaginationParams::from_query_str("");
        assert_eq!(p.page, 1);
        assert_eq!(p.per_page, DEFAULT_PAGE_SIZE);
    }
}
