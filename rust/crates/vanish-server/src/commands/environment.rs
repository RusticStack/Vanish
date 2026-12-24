//! `vanish environment name`: what this computer is called on every device.

use std::sync::Arc;

use vanish_contracts::ServerSettingsPatch;
use vanish_http::secrets::SecretStore;
use vanish_settings::paths::DataPaths;
use vanish_settings::settings::Settings;

use super::args::{Args, BASE_DIR, Command, maybe, switch};
use super::link::base_dir;
use super::{Failure, Outcome, say};

const LONGEST: usize = 64;

pub(super) const COMMANDS: &[Command] = &[Command {
    name: "environment name",
    about: "Show or change what this computer is called on every device",
    words: &[maybe(
        "name",
        "The new name; without it the present one is shown",
    )],
    options: &[
        switch("reset", "Use the computer's own name again"),
        BASE_DIR,
    ],
    run: |args| Box::pin(name(args)),
}];

/// Written to the settings file, which a running server follows, so it works either way.
async fn name(args: &Args) -> Outcome {
    let paths = DataPaths::new(base_dir(args)?);
    let fail = |error: &dyn std::fmt::Display| Failure::new(error.to_string());
    let name = args.maybe("name").map(str::trim);
    let new = match (name, args.has("reset")) {
        (Some(_), true) => return Err(Failure::new("Give a name or --reset, not both.")),
        (None, true) => Some(""),
        (Some(name), false) if name.is_empty() || name.chars().count() > LONGEST => {
            return Err(Failure::new(format!(
                "A name has 1 to {LONGEST} characters; --reset gives the computer's own back."
            )));
        }
        (name, false) => name,
    };
    if new.is_some() {
        paths.ensure().map_err(|error| fail(&error))?;
    }
    let secrets = SecretStore::open(&paths.secrets_dir).map_err(|error| fail(&error))?;
    let settings = Arc::new(Settings::new(paths.settings_path, secrets));
    let Some(new) = new else {
        let settings = settings.get().map_err(|error| fail(&error))?;
        say(match settings.environment_name.trim() {
            "" => format!(
                "{} (the computer's own name)",
                crate::environment::computer_name()
            ),
            name => name.to_owned(),
        });
        return Ok(());
    };
    let patch = ServerSettingsPatch {
        environment_name: Some(new.to_owned()),
        ..ServerSettingsPatch::default()
    };
    settings.update(&patch).map_err(|error| fail(&error))?;
    say(match new {
        "" => "This computer uses its own name again.".to_owned(),
        name => format!("This computer is called {name} now."),
    });
    Ok(())
}
