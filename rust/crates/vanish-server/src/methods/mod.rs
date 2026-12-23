//! The method table: which method exists and what answers it.

mod config;

use std::pin::Pin;
use std::sync::Arc;

use vanish_contracts::{Method, methods as m};
use vanish_rpc::{Exit, Request, Sink};

use crate::rpc::{Connection, not_available, stream, unary};

type Answer = Pin<Box<dyn Future<Output = Exit> + Send>>;

pub(crate) fn call(
    connection: Arc<Connection>,
    method: Method,
    request: Request,
    sink: Sink,
) -> Answer {
    let server = Arc::clone(&connection.server);
    // Each answer is boxed on its own, so that a small request does not carry the largest one's
    // state around.
    macro_rules! one {
        ($method:ident, $work:expr) => {
            Box::pin(unary::<m::$method, _, _, _>(request, move |input| $work(server, input)))
        };
    }
    macro_rules! many {
        ($method:ident, $work:expr) => {
            Box::pin(stream::<m::$method, _, _>(request, sink, move |input, out| {
                $work(server, input, out)
            }))
        };
    }
    match method {
        Method::ServerProbe => one!(ServerProbe, config::probe),
        Method::ServerGetConfig => one!(ServerGetConfig, config::get),
        Method::SubscribeServerConfig => many!(SubscribeServerConfig, config::subscribe),
        Method::SubscribeServerLifecycle => many!(SubscribeServerLifecycle, config::lifecycle),
        Method::ServerGetSettings => one!(ServerGetSettings, config::settings),
        Method::ServerUpdateSettings => one!(ServerUpdateSettings, config::update_settings),
        Method::ServerUpsertKeybinding => one!(ServerUpsertKeybinding, config::upsert_keybinding),
        Method::ServerRemoveKeybinding => one!(ServerRemoveKeybinding, config::remove_keybinding),
        _ => Box::pin(std::future::ready(not_available(method))),
    }
}
