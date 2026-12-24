//! The HTTP paths besides the socket.

use std::sync::Arc;

use http::{Request, Response, StatusCode};
use hyper::body::Incoming;
use vanish_http::{Body, empty};

use crate::server::Server;

pub(crate) async fn answer(_server: Arc<Server>, _request: Request<Incoming>) -> Response<Body> {
    empty(StatusCode::NOT_FOUND)
}
