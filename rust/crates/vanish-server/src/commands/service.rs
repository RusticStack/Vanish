//! `vanish service`: the server as a part of this computer.

use serde_json::json;
use vanish_contracts::{Empty, methods as m};
use vanish_launch::Launch;
use vanish_launch::service::State;

use super::args::{Args, BASE_DIR, Command, JSON, switch, value};
use super::link::{Server, base_dir};
use super::{Failure, Outcome, say, say_json};

/// When the computer starts it: Windows needs the desktop of the account for that.
const WHEN: &str = if cfg!(windows) {
    "when you sign in"
} else {
    "with this computer"
};

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "stop",
        about: "End the running server in order, as before its program is replaced",
        words: &[],
        options: &[BASE_DIR],
        run: |args| Box::pin(stop(args)),
    },
    Command {
        name: "service install",
        about: "Start the server with this computer from now on, and again after a crash",
        words: &[],
        options: &[
            value(
                "port",
                "PORT",
                "Its port on 127.0.0.1 and the Tailscale address (default: 8264)",
            ),
            BASE_DIR,
        ],
        run: |args| Box::pin(install(args)),
    },
    Command {
        name: "service status",
        about: "Show whether it does, and whether a server runs now",
        words: &[],
        options: &[JSON, BASE_DIR],
        run: |args| Box::pin(status(args)),
    },
    Command {
        name: "service restart",
        about: "End the server in order and start it again, such as after an update",
        words: &[],
        options: &[
            switch("force", "Also while agents work; what they were doing ends"),
            BASE_DIR,
        ],
        run: |args| Box::pin(restart(args)),
    },
    Command {
        name: "service remove",
        about: "Do not start the server with this computer any more",
        words: &[],
        options: &[
            switch("stop", "Also end the server that runs now, in order"),
            BASE_DIR,
        ],
        run: |args| Box::pin(remove(args)),
    },
];

fn launch(args: &Args) -> Result<Launch, Failure> {
    let program = std::env::current_exe().map_err(|error| Failure::new(error.to_string()))?;
    let port = args.value("port").map(|port| {
        port.parse()
            .map_err(|_| Failure::new(format!("{port} is not a port.")))
    });
    Ok(Launch {
        program,
        base_dir: base_dir(args)?,
        port: port.transpose()?.unwrap_or(vanish_launch::PORT),
    })
}

fn where_it_runs(launch: &Launch) -> String {
    launch.running().map_or_else(
        || "No server runs now.".to_owned(),
        |running| match running.server_version {
            Some(version) => format!("Vanish {version} runs at {}.", running.origin),
            None => format!("Vanish runs at {}.", running.origin),
        },
    )
}

async fn install(args: &Args) -> Outcome {
    let launch = launch(args)?;
    launch.service().install().map_err(Failure::new)?;
    say(format!(
        "Vanish starts {WHEN} from now on. {}",
        where_it_runs(&launch)
    ));
    Ok(())
}

async fn status(args: &Args) -> Outcome {
    let launch = launch(args)?;
    let state = launch.service().state();
    let problem = match &state {
        State::Broken(problem) | State::Unavailable(problem) => Some(problem),
        State::On | State::Off => None,
    };
    if args.json() {
        let running = launch.running().map(|running| {
            json!({
                "origin": running.origin,
                "pid": running.pid,
                "version": running.server_version,
            })
        });
        return say_json(&json!({
            "installed": matches!(state, State::On | State::Broken(_)),
            "problem": problem,
            "server": running,
        }));
    }
    say(match &state {
        State::On => format!("Vanish starts {WHEN}."),
        State::Off => {
            format!("Vanish does not start {WHEN}. `vanish service install` changes that.")
        }
        State::Broken(problem) => format!("Vanish should start {WHEN}. {problem}"),
        State::Unavailable(problem) => problem.clone(),
    });
    say(where_it_runs(&launch));
    Ok(())
}

async fn end(launch: &Launch) -> Outcome {
    if launch.stop() {
        Ok(())
    } else {
        Err(Failure::new("The server did not end in time."))
    }
}

async fn restart(args: &Args) -> Outcome {
    let launch = launch(args)?;
    if !launch.service().is_chosen() {
        return Err(Failure::new(format!(
            "Vanish does not start {WHEN}. `vanish service install` changes that."
        )));
    }
    if let Some(server) = Server::running(&launch.base_dir)
        && !args.has("force")
    {
        let ends = server
            .rpc()
            .await?
            .call::<m::ServerGetQuitEffects>(&Empty {})
            .await?;
        if ends.agents > 0 {
            let chats = if ends.agents == 1 {
                "1 chat".to_owned()
            } else {
                format!("{} chats", ends.agents)
            };
            return Err(Failure::new(format!(
                "Agents work in {chats}. Wait for them, or pass --force to end what they do."
            )));
        }
    }
    end(&launch).await?;
    launch
        .ensure()
        .map_err(|error| Failure::new(error.to_string()))?;
    say(where_it_runs(&launch));
    Ok(())
}

async fn stop(args: &Args) -> Outcome {
    let launch = launch(args)?;
    end(&launch).await?;
    say("No server runs now.");
    Ok(())
}

async fn remove(args: &Args) -> Outcome {
    let launch = launch(args)?;
    launch.service().remove().map_err(Failure::new)?;
    say(format!(
        "Vanish does not start {WHEN} any more. Its data stays."
    ));
    if args.has("stop") {
        end(&launch).await?;
    }
    say(where_it_runs(&launch));
    Ok(())
}
