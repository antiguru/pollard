//! MCP tool wiring. Each tool is a thin wrapper around a query function.

use crate::registry::SessionRegistry;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CacheScope, Implementation, ListResourcesResult, PaginatedRequestParams, ProtocolVersion,
        ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, ServerCapabilities,
        ServerConfig, ServerResult,
    },
    service::{NotificationContext, RequestContext, Service, ServiceRole},
    tool_handler,
};
use std::borrow::Cow;
use std::sync::Arc;

pub mod budget;
pub mod drill_down;
pub mod guides;
pub mod lifecycle;
pub mod query;
pub mod views;

/// Freshness hint (`ttlMs`) on resource results.
const RESOURCE_TTL_MS: u64 = 0;
/// Cache scope (`cacheScope`) on resource results.
const RESOURCE_CACHE_SCOPE: CacheScope = CacheScope::Public;

/// The MCP server handler for pollard.
#[derive(Clone)]
pub struct PollardServer {
    pub registry: Arc<SessionRegistry>,
}

impl PollardServer {
    pub fn new(capacity: usize) -> Self {
        Self {
            registry: Arc::new(SessionRegistry::new(capacity)),
        }
    }

    /// Combined tool router for all lifecycle, query, drill-down, and view tools.
    pub fn tool_router() -> rmcp::handler::server::router::tool::ToolRouter<Self> {
        Self::lifecycle_router()
            + Self::query_router()
            + Self::drill_down_router()
            + Self::views_router()
    }
}

#[tool_handler]
impl ServerHandler for PollardServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_server_info(Implementation::new(
            env!("CARGO_PKG_NAME"),
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions(guides::INSTRUCTIONS)
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        // Protocol 2026-07-28 requires ttlMs and cacheScope on results, and
        // rmcp leaves them unset. Clients reject results without them.
        Ok(ListResourcesResult::with_all_items(guides::list())
            .with_ttl_ms(RESOURCE_TTL_MS)
            .with_cache_scope(RESOURCE_CACHE_SCOPE))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        match guides::read(&request.uri) {
            Some(contents) => Ok(ReadResourceResult::new(vec![contents])
                .with_ttl_ms(RESOURCE_TTL_MS)
                .with_cache_scope(RESOURCE_CACHE_SCOPE)
                .into()),
            None => Err(ErrorData::resource_not_found(
                format!("unknown resource: {}", request.uri),
                None,
            )),
        }
    }
}

/// The service pollard serves: [`PollardServer`] with the resource cache hints
/// kept for every negotiated protocol version.
///
/// Since 3.12, rmcp's `ServerHandler` dispatch strips `ttlMs` and `cacheScope`
/// from results sent to peers that negotiated a version older than
/// 2026-07-28, even when the handler set them. Claude Code rejects resource
/// results without them regardless of the negotiated version, so this wrapper
/// puts them back on `resources/list` and `resources/read` results.
#[derive(Clone)]
pub struct PollardService(pub PollardServer);

impl Service<RoleServer> for PollardService {
    async fn handle_request(
        &self,
        request: <RoleServer as ServiceRole>::PeerReq,
        context: RequestContext<RoleServer>,
    ) -> Result<<RoleServer as ServiceRole>::Resp, ErrorData> {
        let mut result = self.0.handle_request(request, context).await?;
        match &mut result {
            ServerResult::ListResourcesResult(r) => {
                r.ttl_ms.get_or_insert(RESOURCE_TTL_MS);
                r.cache_scope.get_or_insert(RESOURCE_CACHE_SCOPE);
            }
            ServerResult::ReadResourceResult(r) => {
                r.ttl_ms.get_or_insert(RESOURCE_TTL_MS);
                r.cache_scope.get_or_insert(RESOURCE_CACHE_SCOPE);
            }
            _ => {}
        }
        Ok(result)
    }

    async fn handle_notification(
        &self,
        notification: <RoleServer as ServiceRole>::PeerNot,
        context: NotificationContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        self.0.handle_notification(notification, context).await
    }

    fn get_info(&self) -> <RoleServer as ServiceRole>::Info {
        Service::<RoleServer>::get_info(&self.0)
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Service::<RoleServer>::supported_protocol_versions(&self.0)
    }
}
