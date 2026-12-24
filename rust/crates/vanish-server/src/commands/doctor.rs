//! `vanish doctor`: what the data folder holds, and giving free space back to the disk.

use std::time::Instant;

use vanish_contracts::{Empty, methods as m};
use vanish_core::model::Error;
use vanish_db::{Database, OwnerLock};
use vanish_http::secrets::SecretStore;
use vanish_settings::paths::DataPaths;
use vanish_settings::settings::Settings;

use super::args::{Args, BASE_DIR, Command, switch};
use super::link::{Server, base_dir};
use super::{Failure, Outcome, say};
use crate::database::{shrink, sizes};

pub(super) const COMMANDS: &[Command] = &[Command {
    name: "doctor",
    about: "Check the settings file and the size of the database",
    words: &[],
    options: &[
        switch(
            "fix",
            "Give the database's free space back to the disk; chats go on meanwhile",
        ),
        switch("dry-run", "Only look, as without --fix"),
        BASE_DIR,
    ],
    run: |args| Box::pin(doctor(args)),
}];

/// The database of the data folder: the server has it while one runs.
enum Place {
    Served(super::link::Wire),
    Free { db: Database, _owner: OwnerLock },
}

fn failed(error: impl std::fmt::Display) -> Failure {
    Failure::new(error.to_string())
}

impl Place {
    async fn sizes(&self) -> Result<(f64, f64), Failure> {
        match self {
            Self::Served(wire) => {
                wire.first::<m::ServerGetDatabaseStorage, _>(&Empty {}, |status| {
                    status.map(|status| (status.database_bytes, status.reclaimable_bytes))
                })
                .await
            }
            Self::Free { db, .. } => db.read(sizes).await.map_err(|error: Error| failed(error)),
        }
    }

    async fn shrink(&self) -> Outcome {
        match self {
            Self::Served(wire) => wire.call::<m::ServerReclaimDatabaseSpace>(&Empty {}).await,
            Self::Free { db, .. } => {
                let more = || async {
                    let more = db.write(|tx| shrink(tx)).await;
                    more.map_err(|error: Error| failed(error))
                };
                while more().await? {}
                Ok(())
            }
        }
    }
}

fn size(bytes: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut shown = (bytes, UNITS[0]);
    for unit in &UNITS[1..] {
        if shown.0 < 1024.0 {
            break;
        }
        shown = (shown.0 / 1024.0, unit);
    }
    match shown {
        (bytes, "B") => format!("{bytes:.0} B"),
        (amount, unit) => format!("{amount:.1} {unit}"),
    }
}

/// The server only logs this and goes on with the standard settings.
fn report_settings(paths: &DataPaths) {
    if !paths.settings_path.exists() {
        return;
    }
    let Ok(secrets) = SecretStore::open(&paths.secrets_dir) else {
        return;
    };
    let settings = Settings::new(paths.settings_path.clone(), secrets);
    // The reason is known once they were read.
    if let Err(error) = settings.get() {
        say(format!("The settings cannot be read: {error}\n"));
    }
    if let Some(reason) = settings.file_failure().borrow().as_ref() {
        say(format!(
            "The settings file {} is not in use. Vanish runs with the standard settings and saves no \
             change until it is correct:\n  {}\n",
            paths.settings_path.display(),
            reason.replace('\n', "\n  ")
        ));
    }
}

async fn doctor(args: &Args) -> Outcome {
    let paths = DataPaths::new(base_dir(args)?);
    report_settings(&paths);
    let place = match Server::running(&paths.base_dir) {
        Some(server) => Place::Served(server.rpc().await?),
        None if !paths.db_path.exists() => {
            say(format!(
                "There is no database in {}.",
                paths.base_dir.display()
            ));
            return Ok(());
        }
        // A server that starts meanwhile finds the folder taken, as beside another server.
        None => Place::Free {
            _owner: OwnerLock::claim(&paths.state_dir).map_err(failed)?,
            db: Database::open(&paths.db_path).map_err(failed)?,
        },
    };
    let before = place.sizes().await?;
    say(format!(
        "Database: {}, {} of it free.",
        size(before.0),
        size(before.1)
    ));
    if before.1 == 0.0 {
        say("Nothing to repair.");
    } else if args.has("fix") && !args.has("dry-run") {
        let started = Instant::now();
        place.shrink().await?;
        let after = place.sizes().await?;
        let seconds = started.elapsed().as_secs();
        let (from, to) = (size(before.0), size(after.0));
        say(format!(
            "Done in {}:{:02}: {from} -> {to}",
            seconds / 60,
            seconds % 60
        ));
    } else {
        say("Nothing changed. vanish doctor --fix gives the free space back to the disk.");
    }
    if let Place::Free { db, .. } = &place {
        db.close().await.map_err(failed)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::size;

    #[test]
    fn sizes_read_well() {
        assert_eq!(size(0.0), "0 B");
        assert_eq!(size(4096.0), "4.0 KB");
        assert_eq!(size(1.5 * 1024.0 * 1024.0 * 1024.0), "1.5 GB");
    }
}
