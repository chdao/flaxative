//! Message search (`api/search/controllers/SearchController.ts`).

use fluxer_proto::models::{SearchRequest, SearchResponse};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `POST /search/messages`: one page of results, or [`SearchResponse::Indexing`] (HTTP 200
    /// `{indexing: true}`) while the server indexes for the first time; ask again shortly.
    pub async fn search_messages(&self, search: &SearchRequest) -> Result<SearchResponse> {
        let request = self
            .request(Method::POST, self.api_url("/search/messages"))
            .json(search);
        self.execute_json(request, Retry::Never).await
    }
}
