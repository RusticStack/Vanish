//! Records of a turn. Their ids also name the provider instance, because two accounts can know
//! the same native session; the native references keep the agent's own ids.

use serde::de::DeserializeOwned;
use serde_json::Value;
use vanish_contracts::{
    DateTimeUtc, NodeId, OrchestrationV2ProviderRef, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as Status, ProviderInstanceId, TurnItemId,
};

use crate::ids;
use crate::model::Update;
use crate::sessions::bridge::{
    ItemBase, Position, TextItem, TurnScope, node_status, strong_ref, weak_ref,
};

/// A record from its JSON. `None` only when this code builds one the contract does not know.
pub(super) fn read<T: DeserializeOwned>(value: Value) -> Option<T> {
    serde_json::from_value(value)
        .inspect_err(|error| tracing::error!(%error, "could not build an ACP record"))
        .ok()
}

#[derive(Debug, Clone)]
pub(super) struct Records {
    pub scope: TurnScope,
    pub instance: ProviderInstanceId,
}

impl Records {
    fn scoped(&self, native_id: &str) -> String {
        ids::instance_scoped(&self.instance, native_id)
    }

    pub(super) fn node_id(&self, native_id: &str) -> NodeId {
        ids::node_from_provider_item(&self.scope.driver, &self.scoped(native_id))
    }

    pub(super) fn item_id(&self, native_id: &str) -> TurnItemId {
        ids::turn_item_from_provider_item(&self.scope.driver, &self.scoped(native_id))
    }

    /// A reference to something only this app gives an id.
    pub(super) fn weak(&self, native_id: &str) -> Option<OrchestrationV2ProviderRef> {
        Some(weak_ref(&self.scope.driver, native_id))
    }

    /// The node and the item base of a tool call. Its work counts for the run.
    pub(super) fn tool(
        &self,
        native_id: &str,
        tool_call_id: &str,
        position: Position,
        status: Status,
        now: DateTimeUtc,
    ) -> (Update, ItemBase) {
        let (mut node, mut base) = self
            .scope
            .tool(&self.scoped(native_id), position, status, now);
        let native = Some(strong_ref(&self.scope.driver, tool_call_id));
        if let Update::NodeUpdated { node, .. } = &mut node {
            node.counts_for_run = true;
            if status == Status::Pending {
                node.status = node_status(Status::Running);
            }
            node.native_item_ref.clone_from(&native);
        }
        base.native_item_ref = native;
        (node, base)
    }

    pub(super) fn text(&self, item: &TextItem<'_>, now: DateTimeUtc) -> Vec<Update> {
        let scoped = self.scoped(item.native_item_id);
        let mut updates = self.scope.text(
            &TextItem {
                native_item_id: &scoped,
                ..item.clone()
            },
            now,
        );
        let native = self.weak(item.native_item_id);
        for update in &mut updates {
            match update {
                Update::NodeUpdated { node, .. } => node.native_item_ref.clone_from(&native),
                Update::TurnItemUpdated { turn_item, .. } => match turn_item.as_mut() {
                    OrchestrationV2TurnItem::AssistantMessage(item) => {
                        item.native_item_ref.clone_from(&native);
                    }
                    OrchestrationV2TurnItem::Reasoning(item) => {
                        item.native_item_ref.clone_from(&native);
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        updates
    }
}
