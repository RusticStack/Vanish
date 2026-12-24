//! What today's TypeScript client asks before it connects. It is told that it is signed in and
//! may do everything, which is true of whoever got past the checks. For tests only.

use http::{Method, Response, StatusCode};
use serde_json::{Value, json};

use crate::{Body, json_response};

/// `AuthStandardClientScopes`, and the few of them older clients know.
const ALL: [&str; 14] = [
    "orchestration:read",
    "orchestration:operate",
    "settings:write",
    "providers:manage",
    "environment:maintain",
    "preview:operate",
    "diagnostics:read",
    "terminal:read",
    "terminal:operate",
    "source-control:write",
    "filesystem:read",
    "filesystem:write",
    "access:read",
    "access:write",
];
const OLD: [&str; 5] = [
    "orchestration:read",
    "orchestration:operate",
    "terminal:operate",
    "access:read",
    "access:write",
];
const NEVER: &str = "2999-01-01T00:00:00.000Z";

pub(crate) fn answer(method: &Method, path: &str) -> Option<Response<Body>> {
    let value: Value = match (method, path) {
        (&Method::GET, "/api/auth/session") => json!({
            "authenticated": true,
            "auth": {
                "policy": "loopback-browser",
                "bootstrapMethods": ["one-time-token"],
                "sessionMethods": ["browser-session-cookie", "bearer-access-token"],
                "sessionCookieName": "vanish_session",
            },
            "scopes": OLD,
            "permissions": ALL,
            "sessionMethod": "bearer-access-token",
            "expiresAt": NEVER,
        }),
        (&Method::POST, "/api/auth/browser-session") => json!({
            "authenticated": true,
            "scopes": OLD,
            "permissions": ALL,
            "sessionMethod": "browser-session-cookie",
            "expiresAt": NEVER,
        }),
        (&Method::POST, "/oauth/token") => json!({
            "access_token": "signed-in",
            "issued_token_type": "urn:ietf:params:oauth:token-type:access_token",
            "token_type": "Bearer",
            "expires_in": 2_592_000,
            "scope": ALL.join(" "),
        }),
        (&Method::POST, path) if path.starts_with("/api/auth/websocket-ticket") => {
            json!({ "ticket": "signed-in", "expiresAt": NEVER })
        }
        _ => return None,
    };
    Some(json_response(StatusCode::OK, &value))
}
