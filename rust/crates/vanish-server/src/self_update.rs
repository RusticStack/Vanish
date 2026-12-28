//! A newer Vanish on this computer, put in place by its own server when somebody presses Update on
//! another computer. Where only the server runs, no app would ever do it. It takes what the app
//! would take, tries it beside the version that runs, and ends once no agent works: the service
//! starts the new one.

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use http::StatusCode;
use nsh_updater::install::{Installation, Staged};
use nsh_updater::{Download, Manifest, version_at_least};
use tokio::sync::{Mutex, oneshot};
use vanish_contracts::{Empty, ServerUpdate, ServerUpdateError};
use vanish_db::rusqlite::{Connection, OpenFlags};
use vanish_terminal::process::{RunInput, run};

use crate::VERSION;
use crate::rpc::blocking;
use crate::server::{self, Options, Server, StartError};
use crate::updates::{self, Refusal};

/// `id` and `updater.publicKey` of `app/nsh.json`.
const APP: &str = "dev.rusticstack.vanish";
const RELEASE_KEY: &str = "sXSVg8397pzGCvGFpWUeGMFhJaoZsUK/3ZshMnZgWLk=";
/// A development build trusts only what the tests sign.
const KEY: &str = if cfg!(debug_assertions) {
    "6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw="
} else {
    RELEASE_KEY
};
/// The server in the folder of Vanish.
const PROGRAM: &str = if cfg!(windows) {
    "server/vanish.exe"
} else if cfg!(target_arch = "aarch64") {
    "server/linux-arm64/vanish"
} else {
    "server/linux-x64/vanish"
};
/// The app and what it needs. `setup/linux.sh` leaves both out where there is no desktop.
const OF_THE_APP: [&str; 2] = [
    if cfg!(windows) {
        "Vanish.exe"
    } else {
        "Vanish"
    },
    "nsh",
];
const DATABASE: &str = "state.sqlite";
/// A large database takes its time to get new tables.
const TRIAL_ENDS_WITHIN: Duration = Duration::from_secs(10 * 60);

/// The folder of Vanish this server runs from.
pub(crate) struct Installed {
    root: PathBuf,
    place: Installation,
    one_at_a_time: Mutex<()>,
}

fn place(root: &Path) -> Option<Installation> {
    Installation::directory(root, &root.join(PROGRAM))
}

impl Installed {
    /// None if `program` does not stand where a release has it, or this account may not replace it.
    pub(crate) fn of(program: &Path) -> Option<Self> {
        let root = program.ancestors().nth(Path::new(PROGRAM).iter().count())?;
        let place =
            place(root).filter(|place| root.join(PROGRAM) == program && place.can_install())?;
        // Windows removes no program that runs: the last update left the one before.
        place.remove_leftovers();
        Some(Self {
            root: root.to_owned(),
            place,
            one_at_a_time: Mutex::default(),
        })
    }
}

pub(crate) async fn update(
    server: Arc<Server>,
    input: ServerUpdate,
) -> Result<Empty, ServerUpdateError> {
    let (tell, told) = oneshot::channel();
    let work = Arc::clone(&server);
    // It goes on when the app that asked is gone.
    server.spawn(async move {
        let done = replace(&work, input.version).await;
        if let Err(error) = &done {
            tracing::warn!(error, "no new version");
        }
        let _ = tell.send(done);
    });
    match told.await {
        Ok(Err(message)) => Err(ServerUpdateError {
            tag: Default::default(),
            message,
        }),
        // Nobody tells any more once the server ends.
        Ok(Ok(())) | Err(_) => Ok(Empty {}),
    }
}

async fn replace(server: &Server, version: String) -> Result<(), String> {
    let installed = server.installed.as_ref();
    let installed = installed.ok_or("Vanish cannot replace itself on this computer.")?;
    let _alone = installed.one_at_a_time.lock().await;
    if runs(&installed.root.join(OF_THE_APP[0])) {
        return Err(
            "Vanish is open there. Update it in its own window, or close it first.".to_owned(),
        );
    }
    let folder = server.paths.state_dir.join("update");
    let staged = prepare(server, installed, &folder, version).await;
    blocking(move || drop(fs::remove_dir_all(folder))).await;
    let staged = staged?;
    crate::awake::at_rest(&server.records).await;
    let next = Next {
        staged,
        root: installed.root.clone(),
    };
    *server.next.lock().unwrap_or_else(PoisonError::into_inner) = Some(next);
    server.asked_to_end.notify_one();
    Ok(())
}

/// A version that waits for the end of this one.
pub(crate) struct Next {
    staged: Staged,
    root: PathBuf,
}

impl Next {
    /// Puts it in the place of this one, or changes nothing. Call it once the server has ended:
    /// Windows moves no folder in which a program runs, such as the one of an idle Claude, nor for
    /// a moment after its end.
    pub(crate) fn take_over(self) -> Result<(), nsh_updater::Error> {
        let claude = self.root.join(PROGRAM).with_file_name("claude");
        let is_used = || {
            let files = fs::read_dir(&claude).into_iter().flatten().flatten();
            files.map(|file| file.path()).any(|file| runs(&file))
        };
        let given_up = Instant::now() + Duration::from_secs(10);
        while cfg!(windows) && is_used() && Instant::now() < given_up {
            std::thread::sleep(Duration::from_millis(40));
        }
        let [app, its_files] = OF_THE_APP.map(|name| self.root.join(name));
        let has_app = app.exists();
        self.staged.finish()?;
        if !has_app {
            let _ = fs::remove_file(app);
            let _ = fs::remove_dir_all(its_files);
        }
        Ok(())
    }
}

/// Whether this is a program that runs. No system lets anybody write to one.
fn runs(program: &Path) -> bool {
    program.is_file() && fs::OpenOptions::new().write(true).open(program).is_err()
}

/// The new version, unpacked beside the old one, after it has shown that it works here.
async fn prepare(
    server: &Server,
    installed: &Installed,
    folder: &Path,
    version: String,
) -> Result<Staged, String> {
    let trial = folder.join("Vanish");
    let program = trial.join(PROGRAM);
    let computer = server.environment.label();
    if !updates::is_plain(&version)
        || !version_at_least(&version, VERSION)
        || version_at_least(VERSION, &version)
    {
        return Err(format!(
            "{computer} has version {VERSION}, and {version} is not newer."
        ));
    }
    let package = Package::installed(&installed.root);
    let get = {
        let (folder, version, computer) = (folder.to_owned(), version.clone(), computer.clone());
        let database = server.paths.db_path.clone();
        move || {
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&trial).map_err(|error| error.to_string())?;
            let archive = fetch(&folder, &version, &computer, package)?;
            let place = place(&trial).ok_or("no place for a trial")?;
            place.install(&archive).map_err(|error| error.to_string())?;
            copy(&database, &folder.join(DATABASE)).map_err(|error| error.to_string())?;
            Ok::<_, String>(archive)
        }
    };
    let archive = blocking(get).await?;
    let output = run(RunInput {
        command: program.to_string_lossy().into_owned(),
        args: vec!["try-out".to_owned(), folder.to_string_lossy().into_owned()],
        env: vec![("VANISH_REPLAY".to_owned(), Some("1".to_owned()))],
        timeout: TRIAL_ENDS_WITHIN,
        ..RunInput::default()
    });
    let why = match output.await {
        Ok(output) if output.code == Some(0) => {
            let place = installed.place.clone();
            let staged = blocking(move || place.stage(&archive)).await;
            return staged.map_err(|error| error.to_string());
        }
        Ok(output) => output.stderr,
        Err(error) => error.to_string(),
    };
    Err(format!(
        "Version {version} does not work on {computer}, so version {VERSION} stays there. {why}"
    ))
}

/// The offline manifest remains the one old apps and ARM64 services know.
#[derive(Clone, Copy)]
enum Package {
    Offline,
    Compact,
    Server(&'static str),
}

impl Package {
    fn installed(root: &Path) -> Self {
        if cfg!(target_os = "linux") && !root.join(OF_THE_APP[0]).exists() {
            Self::Server(std::env::consts::ARCH)
        } else if root.join("server/deployment").is_file() {
            Self::Compact
        } else {
            Self::Offline
        }
    }

    fn manifest(self) -> &'static str {
        match self {
            Self::Offline => nsh_updater::MANIFEST,
            Self::Compact => "desktop.json",
            Self::Server(_) => "servers.json",
        }
    }

    fn system(self) -> String {
        match self {
            Self::Server(arch) => format!("linux-{arch}"),
            _ => format!("{}-x86_64", std::env::consts::OS),
        }
    }

    fn archive(self, version: &str) -> String {
        let name = match self {
            Self::Offline => "Vanish",
            Self::Compact => "VanishDesktop",
            Self::Server(_) => "VanishServer",
        };
        let system = self.system();
        let extension = if system.starts_with("linux-") {
            "tar.gz"
        } else {
            "zip"
        };
        format!("{name}-{version}-{system}.{extension}")
    }
}

/// One version of one package. The signed URL must name this file of this release.
fn fetch(
    folder: &Path,
    version: &str,
    computer: &str,
    package: Package,
) -> Result<PathBuf, String> {
    let nothing = || format!("The release of version {version} has nothing for {computer}.");
    let releases = updates::releases().ok_or_else(nothing)?;
    let open = |name: &str| {
        let path = format!("download/vanish-{version}/{name}");
        updates::open(&releases, &path, name, 0, computer).map_err(|Refusal(status, why)| {
            if status == StatusCode::NOT_FOUND {
                format!("GitHub has no version {version} of Vanish.")
            } else {
                why
            }
        })
    };
    let read = |name: &str| {
        let mut bytes = Vec::new();
        let limited = open(name)?
            .1
            .take(updates::MAX_MANIFEST)
            .read_to_end(&mut bytes);
        limited.map(|_| bytes).map_err(|error| error.to_string())
    };
    let manifest = read(package.manifest())?;
    nsh_updater::verify(
        KEY,
        &manifest,
        &read(&format!("{}.sig", package.manifest()))?,
    )
    .map_err(|error| error.to_string())?;
    let manifest: Manifest =
        serde_json::from_slice(&manifest).map_err(|error| error.to_string())?;
    let id = match package {
        Package::Server(_) => format!("{APP}.server"),
        _ => APP.to_owned(),
    };
    if manifest.id != id || manifest.version != version {
        return Err(format!(
            "What GitHub has as version {version} is something else."
        ));
    }
    let asset = manifest
        .platforms
        .get(&package.system())
        .ok_or_else(nothing)?;
    let sha256 = asset.sha256.as_deref().ok_or_else(nothing)?;
    let name = package.archive(version);
    if asset.url != format!("{}download/vanish-{version}/{name}", updates::RELEASES)
        || asset.size.is_none()
    {
        return Err(nothing());
    }
    let mut bytes = open(&name)?.1;
    let archive = folder.join("archive");
    let mut file = fs::File::create_new(&archive).map_err(|error| error.to_string())?;
    let mut download = Download::new(sha256, asset.size);
    let mut piece = vec![0; 256 * 1024];
    loop {
        let length = match bytes.read(&mut piece) {
            Ok(0) => break,
            Ok(length) => length,
            Err(error) => return Err(format!("The download broke off: {error}")),
        };
        download
            .update(&piece[..length])
            .map_err(|error| error.to_string())?;
        file.write_all(&piece[..length])
            .map_err(|error| error.to_string())?;
    }
    download.finish().map_err(|error| error.to_string())?;
    Ok(archive)
}

/// The desktop uses its own bundled server to fetch an SSH payload. It checks both extracted
/// files against the hashes in its package before sending them.
pub(crate) fn deployment(cache: &Path, version: &str, platform: &str) -> Result<(), String> {
    if version != VERSION {
        return Err(format!(
            "This server has version {VERSION}. Vanish needs {version}."
        ));
    }
    let arch = match platform {
        "linux-x64" => "x86_64",
        "linux-arm64" => "aarch64",
        _ => return Err(format!("No Vanish server for {platform}.")),
    };
    let folder = cache.join(version).join(platform);
    let _locked = vanish_db::OwnerLock::claim(&folder).map_err(|error| error.to_string())?;
    let root = folder.join("Vanish");
    let program = root.join("server").join(platform).join("vanish");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let place = Installation::directory(&root, &program).ok_or("No folder for this server.")?;
    place.remove_leftovers();
    let archive = folder.join("archive");
    let _ = fs::remove_file(&archive);
    let installed = fetch(&folder, version, "this computer", Package::Server(arch))
        .and_then(|file| place.install(&file).map_err(|error| error.to_string()));
    let _ = fs::remove_file(archive);
    installed.map(drop)
}

fn copy(database: &Path, to: &Path) -> vanish_db::rusqlite::Result<()> {
    Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)?
        .execute("VACUUM INTO ?1", [to.to_string_lossy()])
        .map(drop)
}

/// Whether this version works here, asked by the one it would replace: with a copy of its
/// database, and as a server. That one gets a folder of its own, or what is due would happen twice.
pub(crate) async fn try_out(folder: &Path) -> Result<(), StartError> {
    let (db, _) = server::open_store(folder.join(DATABASE)).await?;
    db.close().await?;
    let options = Options {
        base_dir: Some(folder.join("data")),
        ..Options::new(0)
    };
    server::start(options).await?.shutdown().await;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_same_key_and_id_as_the_apps() {
        let app = include_str!("../../../../app/nsh.json");
        let app: serde_json::Value = serde_json::from_str(app).unwrap();
        assert_eq!(app["updater"]["publicKey"], RELEASE_KEY);
        assert_eq!(app["id"], APP);
    }
}
