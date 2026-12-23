//! The usage screen.

use std::sync::Arc;

use vanish_contracts::{Empty, UsagePricing, UsageReadError, UsageSummary, UsageSummaryInput};

use crate::server::Server;

pub(super) async fn summary(
    server: Arc<Server>,
    input: UsageSummaryInput,
) -> Result<UsageSummary, UsageReadError> {
    server.usage.summary(input).await
}

pub(super) async fn refresh_rates(
    server: Arc<Server>,
    _: Empty,
) -> Result<UsagePricing, UsageReadError> {
    server.usage.refresh_rates().await
}
