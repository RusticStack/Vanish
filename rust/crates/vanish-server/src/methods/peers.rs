//! What the app of this computer does for its server: it lends the ways it has to servers over SSH,
//! and passes on what those say needs the user.

use std::sync::Arc;

use vanish_contracts::{
    Empty, Never, PeersOfferInput, PeersPassOnError, PeersPassOnInput, methods as m,
};

use crate::errors::readable;
use crate::host::records::now;
use crate::rpc::{End, Out};
use crate::server::Server;

pub(super) async fn offer(
    server: Arc<Server>,
    input: PeersOfferInput,
    _: Out<m::PeersOffer>,
) -> Result<(), End<Never>> {
    let _offer = server
        .peers
        .directory
        .offer(input.environment_id, input.port);
    // Until the app ends the stream or its connection does.
    std::future::pending().await
}

pub(super) async fn pass_on(
    server: Arc<Server>,
    input: PeersPassOnInput,
) -> Result<Empty, PeersPassOnError> {
    let passed = server.records.store.pass_attention(input, now()).await;
    passed.map(|()| Empty::default()).map_err(|error| {
        tracing::warn!(%error, "what another server says could not be passed on");
        PeersPassOnError {
            tag: Default::default(),
            message: readable(&error),
        }
    })
}
