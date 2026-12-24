//! The client of the apps, connected to the program under test.

use std::time::{Duration, Instant};

use serde_json::Value;
use vanish_client::contracts::Rpc;
use vanish_client::{Client, CommandError, Options, Phase, ServerKey, ServerTarget};

use crate::common::Program;

pub struct Peer {
    pub client: Client,
    pub key: ServerKey,
}

impl Peer {
    pub fn connect(program: &Program) -> Self {
        let client = Client::start(Options::default()).unwrap();
        let key = ServerKey::new("server");
        let url = format!("ws://127.0.0.1:{}", program.port);
        client.add_server(ServerTarget::new(key.clone(), "Test", url));
        let began = Instant::now();
        while client.connection(&key).map(|status| status.phase) != Some(Phase::Connected) {
            assert!(
                began.elapsed() < Duration::from_secs(90),
                "not connected: {:?}",
                client.connection(&key)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Self { client, key }
    }

    pub fn call<M: Rpc>(&self, input: Value) -> Result<Value, CommandError>
    where
        M::Input: serde::de::DeserializeOwned + serde::Serialize,
        M::Output: serde::de::DeserializeOwned + serde::Serialize + Send + 'static,
    {
        let input: M::Input = serde_json::from_value(input).unwrap();
        let answer = self.client.call::<M>(self.key.clone(), &input).wait()?;
        Ok(serde_json::to_value(answer).unwrap())
    }
}
