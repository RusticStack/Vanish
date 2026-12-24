//! The user's own MCP servers and their sign-ins.

use std::sync::Arc;

use vanish_contracts::{Method, Never, methods as m};
use vanish_rpc::Request;

use super::Answer;
use crate::rpc::{not_available, unary};
use crate::server::Server;

pub(super) fn call(server: &Server, method: Method, request: Request) -> Answer {
    let Some(mcp) = server.mcp.get().map(Arc::clone) else {
        return Box::pin(std::future::ready(not_available(method)));
    };
    macro_rules! one {
        ($method:ident, $work:ident) => {
            Box::pin(unary::<m::$method, _, _, _, _>(
                request,
                async move |input| mcp.$work(input).await,
            ))
        };
    }
    match method {
        Method::ToolsAgentMcpServers => Box::pin(unary::<m::ToolsAgentMcpServers, _, _, _, _>(
            request,
            async move |_| Ok::<_, Never>(mcp.agent_mcp_servers().await),
        )),
        Method::McpServerIcons => Box::pin(unary::<m::McpServerIcons, _, _, _, _>(
            request,
            async move |_| mcp.server_icons().await,
        )),
        Method::McpGatewayServers => one!(McpGatewayServers, gateway_servers),
        Method::McpGatewaySignInStart => one!(McpGatewaySignInStart, gateway_sign_in_start),
        Method::McpGatewaySignInComplete => {
            one!(McpGatewaySignInComplete, gateway_sign_in_complete)
        }
        Method::McpGatewaySignOut => one!(McpGatewaySignOut, gateway_sign_out),
        Method::ProviderMcpSignInStart => one!(ProviderMcpSignInStart, sign_in_start),
        Method::ProviderMcpSignInComplete => one!(ProviderMcpSignInComplete, sign_in_complete),
        _ => Box::pin(std::future::ready(not_available(method))),
    }
}
